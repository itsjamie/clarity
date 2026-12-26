//! One receive-only peer transport feeds the call's existing mixer, speakers
//! and echo reference. Its media-line names come from the signaling grant.
use super::*;
use clarity_protocol::PeerSource;

pub(crate) struct Listener {
    pipeline: gst::Pipeline,
    peer: gst::Element,
    mix: Arc<Mutex<Mix>>,
    screens: Screens,
    participant: String,
    teardown: Arc<Mutex<()>>,
}

impl VoiceReceiver {
    pub(crate) fn listen_to_peer(
        &self,
        peer: &gst::Element,
        participant: &str,
        source: &PeerSource,
        test: bool,
        events: UnboundedSender<VoiceRxEvent>,
    ) -> Result<Listener, String> {
        let screens = Screens::default();
        let mut mix = Mix {
            mode: OutputMode::Deafened,
            ..Default::default()
        };
        let mut microphones = Vec::new();
        let mut sound = Vec::new();
        match source {
            PeerSource::Microphone => {
                let key = (participant.to_owned(), "microphone".to_owned());
                mix.lines.insert(0, key.clone());
                microphones.push(key);
            }
            PeerSource::Screen { id, sound: audible } => {
                screens.direct(participant, id);
                if *audible {
                    let track = format!("{id}/sound");
                    mix.lines.insert(1, (participant.to_owned(), track.clone()));
                    sound.push((participant.to_owned(), track, 100));
                }
            }
        }
        mix.routing = Routing::Group {
            microphones,
            screens: sound,
        };
        let mix = Arc::new(Mutex::new(mix));
        let output = if test {
            VoiceOutput::Test
        } else {
            VoiceOutput::Speakers(None)
        };
        receive_tracks(
            peer,
            &self.pipeline,
            output,
            events,
            mix.clone(),
            screens.clone(),
        );
        let sources = screens.clone();
        crate::repair::ask_media_server(peer, move |source| sources.sends(source));
        self.pipeline
            .add(peer)
            .map_err(|_| "Cannot add peer receiver")?;
        let listener = Listener {
            pipeline: self.pipeline.clone(),
            peer: peer.clone(),
            mix,
            screens,
            participant: participant.into(),
            teardown: self.echo.teardown.clone(),
        };
        peer.sync_state_with_parent()
            .map_err(|_| "Cannot start peer receiver")?;
        Ok(listener)
    }
}

impl Listener {
    pub(crate) fn offer(&self, message: &SDPMessage) {
        self.mix.lock().expect("peer mix").sources = screens::sources(message, "audio");
        self.screens.direct_sources(message);
    }

    pub(crate) fn playback(
        &self,
        deafened: bool,
        level: f64,
        display: Option<(&str, crate::FrameSink, u16)>,
    ) {
        let mut mix = self.mix.lock().expect("peer mix");
        mix.update(|mix| {
            mix.set_deafened(deafened);
            mix.set_volume(&self.participant, level);
            if let Routing::Group { screens, .. } = &mut mix.routing {
                for (_, _, volume) in screens {
                    *volume = display.as_ref().map_or(0, |(_, _, v)| *v);
                }
            }
        });
        drop(mix);
        update_gains(&self.peer, &self.pipeline, &self.mix);
        self.screens.select(
            display
                .into_iter()
                .map(|(id, sink, _)| (self.participant.clone(), id.to_owned(), sink))
                .collect(),
        );
    }

    pub(crate) fn stats(&self) -> (bool, Vec<(String, ScreenStats)>) {
        (
            self.mix.lock().expect("peer mix").sample_speech_loss(),
            self.screens.stats(),
        )
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.playback(true, 0.0, None);
        let (pipeline, peer, lock) = (
            self.pipeline.clone(),
            self.peer.clone(),
            self.teardown.clone(),
        );
        peer.set_locked_state(true);
        spawn_teardown("group-peer-receiver", move || {
            let _guard = lock.lock().expect("peer teardown");
            let _ = peer.set_state(gst::State::Null);
            let _ = pipeline.remove(&peer);
        });
    }
}
