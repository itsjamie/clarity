use super::{Mix, OutputMode, SDPMessage, screens};

/// Standalone loopback starts Direct. Installing the group roster permanently
/// replaces that fallback with the exact allowed publications. Each new
/// roster replaces both lists, including when empty.
#[derive(Default)]
pub(super) enum Routing {
    #[default]
    Direct,
    Group {
        microphones: Vec<(String, String)>,
        screens: Vec<(String, String, u16)>,
    },
}

/// A pad binds once at attachment. Missing, replaced and removed identities
/// are silent. A changed offer cannot relabel buffered speech as screen
/// audio or vice versa. Pad removal retires the binding.
#[derive(PartialEq, Eq)]
pub(super) enum Binding {
    Direct(String),
    Microphone(u32, String, String),
    Screen(u32, String, String),
    Unknown,
}

impl Binding {
    pub(super) fn monitor(&self) -> Option<(&str, bool)> {
        match self {
            Self::Direct(peer) | Self::Microphone(_, peer, _) => Some((peer, true)),
            Self::Screen(_, _, track) => Some((track, false)),
            Self::Unknown => None,
        }
    }
}

impl Mix {
    pub(super) fn retire_participant(&mut self, sid: &str) {
        if let Routing::Group {
            microphones,
            screens,
        } = &mut self.routing
        {
            microphones.retain(|(peer, _)| peer != sid);
            screens.retain(|(peer, _, _)| peer != sid);
            self.levels.remove(sid);
        }
    }

    pub(super) fn offer(&mut self, message: &SDPMessage) {
        self.lines = message
            .medias()
            .enumerate()
            .filter_map(|(line, media)| {
                if media.media() != Some("audio") {
                    return None;
                }
                Some((line as u32, screens::publication(media)?))
            })
            .collect();
    }

    pub(super) fn binding(&self, line: u32, owner: String) -> Binding {
        let Routing::Group {
            microphones,
            screens,
        } = &self.routing
        else {
            return Binding::Direct(owner);
        };
        let Some(key @ (peer, track)) = self.lines.get(&line) else {
            return Binding::Unknown;
        };
        if microphones.contains(key) {
            Binding::Microphone(line, peer.clone(), track.clone())
        } else if screens.iter().any(|(p, t, _)| p == peer && t == track) {
            Binding::Screen(line, peer.clone(), track.clone())
        } else {
            Binding::Unknown
        }
    }

    pub(super) fn branch_gain(&self, pad: &str) -> f64 {
        if self.mode == OutputMode::Deafened {
            return 0.0;
        }
        match (&self.routing, self.bindings.get(pad)) {
            (Routing::Direct, Some(Binding::Direct(peer))) => self.gain(peer),
            (Routing::Group { microphones, .. }, Some(Binding::Microphone(line, peer, track)))
                if self.lines.get(line).is_some_and(|key| {
                    &key.0 == peer && &key.1 == track && microphones.contains(key)
                }) =>
            {
                self.gain(peer)
            }
            (Routing::Group { screens, .. }, Some(Binding::Screen(line, peer, track)))
                if self
                    .lines
                    .get(line)
                    .is_some_and(|(p, t)| p == peer && t == track) =>
            {
                screens
                    .iter()
                    .find(|(p, t, _)| p == peer && t == track)
                    .map_or(0.0, |(_, _, volume)| f64::from((*volume).min(100)) / 100.0)
            }
            _ => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(mix: &mut Mix, display: &str) {
        crate::ensure_gstreamer().unwrap();
        let message = format!(
            "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
             m=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=msid:PA_one|camera TR_mic\r\n\
             m=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=ssrc:99 msid:PA_one|{display} opaque\r\n"
        );
        mix.offer(&SDPMessage::parse_buffer(message.as_bytes()).unwrap());
    }

    #[test]
    fn display_audio_and_voice_have_separate_gains_and_only_voice_reports_speech() {
        let mut mix = Mix::default();
        offer(&mut mix, "TR_display");
        let routes = |volume| Routing::Group {
            microphones: vec![("PA_one".into(), "TR_mic".into())],
            screens: vec![("PA_one".into(), "TR_display".into(), volume)],
        };
        mix.routing = routes(30);
        for (line, pad) in [(0, "mic"), (1, "screen"), (2, "missing")] {
            mix.bindings
                .insert(pad.into(), mix.binding(line, "PA_one".into()));
        }
        assert_eq!(
            mix.bindings["screen"].monitor(),
            Some(("TR_display", false))
        );
        assert_eq!(mix.bindings["mic"].monitor(), Some(("PA_one", true)));
        assert_eq!(mix.bindings["missing"].monitor(), None);
        assert_eq!(mix.branch_gain("missing"), 0.0);
        mix.set_volume("PA_one", 0.0);
        assert_eq!(mix.branch_gain("screen"), 0.3);
        assert_eq!(mix.branch_gain("mic"), 0.0);
        mix.set_deafened(true);
        mix.set_volume("PA_one", 0.75);
        mix.routing = routes(200);
        assert_eq!(mix.branch_gain("screen"), 0.0);
        assert_eq!(mix.branch_gain("mic"), 0.0);
        mix.set_deafened(false);
        assert_eq!(mix.branch_gain("screen"), 1.0);
        mix.routing = routes(0);
        assert_eq!(mix.branch_gain("screen"), 0.0);
        assert_eq!(mix.branch_gain("mic"), 0.75);
    }

    #[test]
    fn departure_cannot_unmute_a_buffered_microphone_before_pad_removal() {
        let mut mix = Mix::default();
        offer(&mut mix, "TR_display");
        mix.routing = Routing::Group {
            microphones: vec![
                ("PA_one".into(), "TR_mic".into()),
                ("PA_two".into(), "TR_other".into()),
            ],
            screens: vec![("PA_one".into(), "TR_display".into(), 80)],
        };
        mix.lines.insert(2, ("PA_two".into(), "TR_other".into()));
        for (line, name) in [(0, "mic"), (1, "screen"), (2, "other")] {
            mix.bindings
                .insert(name.into(), mix.binding(line, String::new()));
        }
        mix.set_volume("PA_one", 0.0);
        mix.set_volume("PA_two", 0.5);
        assert_eq!(mix.branch_gain("mic"), 0.0);
        assert_eq!(mix.branch_gain("screen"), 0.8);
        mix.update(|m| m.retire_participant("PA_one"));
        assert!(!mix.levels.contains_key("PA_one"));
        assert_eq!(mix.branch_gain("mic"), 0.0);
        assert_eq!(mix.branch_gain("screen"), 0.0);
        assert_eq!(mix.branch_gain("other"), 0.5);
    }

    #[test]
    fn removed_or_reassigned_lines_cannot_relabel_decoded_audio() {
        let mut mix = Mix::default();
        offer(&mut mix, "TR_old");
        let routes = |peer: &str| Routing::Group {
            microphones: vec![],
            screens: vec![(peer.into(), "TR_old".into(), 90)],
        };
        mix.bindings
            .insert("direct".into(), mix.binding(1, "PA_one".into()));
        assert_eq!(mix.branch_gain("direct"), 1.0);
        mix.routing = routes("PA_one");
        assert_eq!(mix.branch_gain("direct"), 0.0);
        mix.bindings
            .insert("screen".into(), mix.binding(1, "PA_one".into()));
        assert_eq!(mix.branch_gain("screen"), 0.9);
        mix.routing = routes("PA_two");
        assert_eq!(mix.branch_gain("screen"), 0.0);
        mix.routing = routes("PA_one");
        offer(&mut mix, "TR_new");
        assert_eq!(mix.branch_gain("screen"), 0.0);
        assert_eq!(mix.binding(1, "PA_one".into()).monitor(), None);
    }
}
