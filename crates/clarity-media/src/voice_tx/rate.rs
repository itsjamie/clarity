//! Voice has a single upstream Opus SSRC. Use its remote RTCP report
//! block, not local send counters or the quality of other participants.
//! Screen video and application audio share the transport, so their reports
//! must never be mistaken for it.
use super::*;

const FULL: i32 = 32_000;
const FLOOR: i32 = 16_000;
const STEP: i32 = 8_000;

#[derive(Clone, Copy)]
pub(crate) struct Report {
    ssrc: u32,
    pub(crate) highest: u32,
    pub(crate) loss: u8,
}

impl Report {
    pub(crate) fn parse(stats: &gst::StructureRef, voice: u32) -> Option<Self> {
        stats.iter().find_map(|(name, value)| {
            // GStreamer can attach the same report block to either entry.
            if !name.starts_with("rtp-remote-inbound-stream-stats")
                && !name.starts_with("rtp-outbound-stream-stats")
            {
                return None;
            }
            let stream = value.get::<gst::Structure>().ok()?;
            let block = stream.get::<gst::Structure>("gst-rtpsource-stats").ok()?;
            let ssrc = stream.get::<u32>("ssrc").ok()?;
            if ssrc != voice
                || !block.get::<bool>("have-rb").ok()?
                || block.get::<u32>("rb-ssrc").ok()? != ssrc
            {
                return None;
            }
            Some(Self {
                ssrc,
                highest: block.get("rb-exthighestseq").ok()?,
                loss: block.get::<u32>("rb-fractionlost").ok()?.try_into().ok()?,
            })
        })
    }
}

/// Initial and Full target 32 kbps. A fresh report with at least 13/256
/// loss cuts one step to Limited (24 or 16 kbps). Three consecutive
/// reports with at most 2/256 loss restore one step. Intermediate loss
/// interrupts recovery. Duplicate, stale and foreign reports do nothing.
/// The publication owns this history until teardown. No terminal state.
#[derive(Default, Clone, Copy)]
enum Rate {
    #[default]
    Initial,
    Full(Report),
    Limited {
        last: Report,
        bps: i32,
        clean: u8,
    },
}

impl Rate {
    fn bps(self) -> i32 {
        match self {
            Self::Initial | Self::Full(_) => FULL,
            Self::Limited { bps, .. } => bps,
        }
    }

    fn observe(&mut self, report: Report) -> Option<i32> {
        if let Self::Full(last) | Self::Limited { last, .. } = *self {
            let delta = report.highest.wrapping_sub(last.highest);
            if report.ssrc != last.ssrc || delta == 0 || delta >= 1 << 31 {
                return None;
            }
        }
        let old = self.bps();
        let (bps, clean) = match (*self, report.loss) {
            (_, 13..) => ((old - STEP).max(FLOOR), 0),
            (Self::Limited { clean: 2, .. }, 0..=2) => (old + STEP, 0),
            (Self::Limited { clean, .. }, 0..=2) => (old, clean + 1),
            _ => (old, 0),
        };
        *self = if bps == FULL {
            Self::Full(report)
        } else {
            Self::Limited {
                last: report,
                bps,
                clean,
            }
        };
        (bps != old).then_some(bps)
    }
}

pub(super) struct Controller {
    encoder: gst::Element,
    rate: Arc<tokio::sync::Mutex<Rate>>,
}

impl Controller {
    pub(super) fn new(encoder: gst::Element) -> Self {
        encoder.set_property("bitrate", FULL);
        Self {
            encoder,
            rate: Arc::default(),
        }
    }

    pub(super) fn sample(&self, peer: &gst::Element) {
        let Some(voice) = ssrc(peer) else {
            return;
        };
        // At most one pending promise. No stats reply can retain a pipeline
        // or change a new publisher after reconnect.
        let Ok(mut rate) = self.rate.clone().try_lock_owned() else {
            return;
        };
        let encoder = self.encoder.downgrade();
        let promise = gst::Promise::with_change_func(move |reply| {
            if let Ok(Some(stats)) = reply
                && let Some(report) = Report::parse(stats, voice)
                && let Some(bps) = rate.observe(report)
                && let Some(encoder) = encoder.upgrade()
            {
                encoder.set_property("bitrate", bps);
            }
        });
        peer.emit_by_name::<()>("get-stats", &[&None::<gst::Pad>, &promise]);
    }
}

/// The microphone's own stream, once its payloader has announced it.
fn ssrc(peer: &gst::Element) -> Option<u32> {
    let caps = peer.static_pad("sink_0")?.current_caps()?;
    caps.structure(0)?.get("ssrc").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(highest: u32, loss: u8) -> Report {
        Report {
            ssrc: 1,
            highest,
            loss,
        }
    }

    #[test]
    fn voice_feedback_requires_a_matching_complete_report_block() {
        gst::init().unwrap();
        let stats = |valid: bool, source: u32, loss: u32| {
            let block = gst::Structure::builder("application/x-rtp-source-stats")
                .field("have-rb", valid)
                .field("rb-ssrc", source)
                .field("rb-exthighestseq", 55u32)
                .field("rb-fractionlost", loss)
                .build();
            let stream = gst::Structure::builder("outbound-rtp")
                .field("ssrc", 91u32)
                .field("gst-rtpsource-stats", block)
                .build();
            // A screen on the same transport reports first.
            let screen = gst::Structure::builder("outbound-rtp")
                .field("ssrc", 7u32)
                .field(
                    "gst-rtpsource-stats",
                    gst::Structure::builder("application/x-rtp-source-stats")
                        .field("have-rb", true)
                        .field("rb-ssrc", 7u32)
                        .field("rb-exthighestseq", 9u32)
                        .field("rb-fractionlost", 200u32)
                        .build(),
                )
                .build();
            gst::Structure::builder("application/x-webrtc-stats")
                .field("rtp-outbound-stream-stats_7", screen)
                .field("rtp-outbound-stream-stats_91", stream)
                .build()
        };
        assert!(Report::parse(&gst::Structure::new_empty("empty"), 91).is_none());
        assert!(Report::parse(&stats(false, 91, 0), 91).is_none());
        assert!(Report::parse(&stats(true, 92, 255), 91).is_none());
        assert!(Report::parse(&stats(true, 91, 256), 91).is_none());
        let r = Report::parse(&stats(true, 91, 12), 91).unwrap();
        assert_eq!((r.ssrc, r.highest, r.loss), (91, 55, 12));
    }

    #[test]
    fn voice_loss_cuts_to_floor_and_clean_reports_restore_one_step_at_a_time() {
        let mut rate = Rate::default();
        assert_eq!(rate.bps(), FULL);
        assert_eq!(rate.observe(sample(1, 12)), None);
        assert_eq!(rate.observe(sample(2, 13)), Some(24_000));
        assert_eq!(rate.observe(sample(3, 255)), Some(FLOOR));
        assert_eq!(rate.observe(sample(4, 15)), None);
        for (seq, loss) in [(5, 0), (6, 2), (7, 3), (8, 1), (9, 0)] {
            assert_eq!(rate.observe(sample(seq, loss)), None);
        }
        assert_eq!(rate.observe(sample(10, 2)), Some(24_000));
        assert_eq!(rate.observe(sample(11, 0)), None);
        assert_eq!(rate.observe(sample(12, 0)), None);
        assert_eq!(rate.observe(sample(13, 0)), Some(FULL));
        assert_eq!(rate.observe(sample(14, 0)), None);
    }

    #[test]
    fn voice_feedback_requires_fresh_sequence_and_current_source_even_at_wrap() {
        let mut rate = Rate::default();
        assert_eq!(rate.observe(sample(u32::MAX, 20)), Some(24_000));
        assert_eq!(rate.observe(sample(0, 0)), None);
        for report in [
            sample(0, 255),
            sample(0, 0),
            sample(u32::MAX, 0),
            Report {
                ssrc: 2,
                ..sample(1, 255)
            },
        ] {
            assert_eq!(rate.observe(report), None);
        }
        assert_eq!(rate.observe(sample(1, 0)), None);
        assert_eq!(rate.observe(sample(2, 0)), Some(FULL));
    }
}
