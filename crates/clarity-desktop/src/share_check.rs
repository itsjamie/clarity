//! Whether this computer can share its screen, and in one set of words why not. A room finds out
//! before anyone tries, so that it can say so instead of failing after a click.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use clarity_client::{SharingGap, SharingPart, VideoCodecId};
use clarity_identity::Settings;

/// What people are told first. [`Gap::words`] says why.
pub const UNAVAILABLE: &str = "Screen sharing isn't available on this computer";

/// Why this computer can't share anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gap {
    /// Something that it takes is not installed or can't be used.
    Part(SharingGap),
    /// The desktop gives its screens to no app.
    Desktop,
}

impl Gap {
    /// What is wrong, and what helps. The Stats tab names the element.
    pub fn words(&self) -> [&'static str; 2] {
        use SharingGap::{Blocked, Missing, Runtime};
        use SharingPart::{Capture, Encoder};
        let part = match self {
            Self::Part(part) => part,
            Self::Desktop => {
                return [
                    "Your desktop doesn't let apps show its screens.",
                    "Install its desktop portal with support for screen sharing, then try again.",
                ];
            }
        };
        match part {
            Runtime(_) => [
                "GStreamer doesn't start.",
                "Install it again, then restart Clarity Share.",
            ],
            Blocked(part, _) => [
                match part {
                    Capture => "Windows stops Clarity Share from capturing screens.",
                    Encoder => "Windows stops Clarity Share from sending video.",
                },
                "Smart App Control is probably on. You can still share from your browser.",
            ],
            Missing(Capture, _) if cfg!(windows) => [
                "The part of GStreamer that captures screens is missing or damaged.",
                "Install GStreamer again, then restart Clarity Share.",
            ],
            Missing(Capture, _) => [
                "GStreamer's plugin for PipeWire is missing.",
                "Install it, then restart Clarity Share.",
            ],
            Missing(Encoder, _) if cfg!(windows) => [
                "The part of GStreamer that sends video is missing or damaged.",
                "Install GStreamer again, then restart Clarity Share.",
            ],
            Missing(Encoder, _) => [
                "The part of GStreamer that sends video is missing.",
                "Install its good and bad plugins, then restart Clarity Share.",
            ],
        }
    }
}

/// ```text
/// Unknown     --poll-->          Checking
/// Checking    --nothing wrong--> Ready
/// Checking    --a gap-->         Unavailable
/// Checking    --the check died--> Ready         sharing itself then says what is wrong
/// Unavailable --check again-->   Unknown
/// ```
///
/// Only `Unavailable` stops anyone from sharing. The check takes a moment, and most computers pass.
#[derive(Default)]
pub enum ShareCheck {
    #[default]
    Unknown,
    Checking(Receiver<Option<SharingGap>>),
    Ready,
    Unavailable(Gap),
}

impl ShareCheck {
    /// Starts the check the first time, and then looks for its answer. It loads parts of the media
    /// engine from disk, so it runs on a thread of its own.
    pub fn poll(&mut self, ctx: &egui::Context, settings: &Settings) {
        match self {
            Self::Unknown => {
                let (answer, answers) = channel();
                let codecs: Vec<_> = settings
                    .codec_ranking
                    .iter()
                    .filter_map(|id| VideoCodecId::parse(id))
                    .collect();
                let tone_map = cfg!(windows) && settings.hdr_tone_mapping;
                let ctx = ctx.clone();
                *self = Self::Checking(answers);
                std::thread::spawn(move || {
                    let _ = answer.send(clarity_client::room_sharing_gap(&codecs, tone_map));
                    ctx.request_repaint();
                });
            }
            Self::Checking(answers) => {
                *self = match answers.try_recv() {
                    Ok(None) | Err(TryRecvError::Disconnected) => Self::Ready,
                    Ok(Some(gap)) => Self::Unavailable(Gap::Part(gap)),
                    Err(TryRecvError::Empty) => return,
                };
            }
            Self::Ready | Self::Unavailable(_) => {}
        }
    }

    pub fn gap(&self) -> Option<&Gap> {
        match self {
            Self::Unavailable(gap) => Some(gap),
            _ => None,
        }
    }

    pub fn check_again(&mut self) {
        *self = Self::Unknown;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEE: SharingGap = SharingGap::Missing(SharingPart::Encoder, "tee");

    fn settled(mut check: ShareCheck) -> ShareCheck {
        check.poll(&egui::Context::default(), &Settings::default());
        check
    }

    #[test]
    fn a_check_ends_ready_or_with_what_is_missing() {
        let answer = |answer: Option<Option<SharingGap>>| {
            let (sender, answers) = channel();
            if let Some(answer) = answer {
                sender.send(answer).unwrap();
            }
            drop(sender);
            settled(ShareCheck::Checking(answers))
        };
        assert!(matches!(answer(Some(None)), ShareCheck::Ready));
        let check = answer(Some(Some(TEE)));
        assert_eq!(check.gap(), Some(&Gap::Part(TEE)));
        assert!(
            matches!(answer(None), ShareCheck::Ready),
            "a check that died says nothing about sharing"
        );
    }

    #[test]
    fn nobody_is_stopped_before_the_answer_is_in() {
        let (_sender, answers) = channel();
        let check = settled(ShareCheck::Checking(answers));
        assert!(matches!(check, ShareCheck::Checking(_)));
        assert_eq!(check.gap(), None);
    }

    #[test]
    fn checking_again_forgets_the_last_answer() {
        let mut check = ShareCheck::Unavailable(Gap::Part(TEE));
        check.check_again();
        assert!(matches!(check, ShareCheck::Unknown));
    }

    #[test]
    fn every_reason_says_what_helps() {
        let parts = [SharingPart::Capture, SharingPart::Encoder];
        let missing = parts.map(|part| SharingGap::Missing(part, "tee"));
        let blocked = parts.map(|part| SharingGap::Blocked(part, "tee"));
        let broken = SharingGap::Runtime("no registry".to_owned());
        let mut reasons = vec![];
        let install = missing.into_iter().chain([broken]).map(Gap::Part);
        for gap in install.chain([Gap::Desktop]) {
            let [why, help] = gap.words();
            assert!(help.starts_with("Install"), "{help}");
            reasons.push(why);
        }
        for gap in blocked.map(Gap::Part) {
            let [why, help] = gap.words();
            assert!(help.contains("Smart App Control"), "nothing to install");
            reasons.push(why);
        }
        reasons.sort_unstable();
        reasons.dedup();
        assert_eq!(reasons.len(), 6, "{reasons:?}");
    }
}
