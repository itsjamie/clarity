use super::{Instant, gst};
use gst::prelude::*;

/// Interval rates at the decoder. Bitrate includes RTP headers and loss
/// counts gaps still present downstream of the WebRTC jitter buffer.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct ScreenStats {
    pub width: u32,
    pub height: u32,
    /// Use the actual count for recovery. A slow screen can advance
    /// even when its displayed frame rate rounds to zero.
    pub decoded_frames: u32,
    /// Nobody looks, so frames are left undecoded.
    pub unseen: bool,
    pub fps: u32,
    pub kbps: u32,
    pub loss: Option<PacketLoss>,
    pub quiet: Quiet,
}

/// Why an interval has no loss rate. A still picture may send only a few
/// packets (Clean if none were lost) or none at all (Idle).
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Quiet {
    #[default]
    No,
    Clean,
    Idle,
}

/// Keep counts exact until the UI formats a percentage. An interval
/// needs at least ten expected packets to guide layer selection.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PacketLoss {
    lost: u64,
    expected: u64,
}

impl PacketLoss {
    pub fn new(lost: u64, expected: u64) -> Option<Self> {
        (expected >= 10 && lost <= expected).then_some(Self { lost, expected })
    }

    pub fn fraction(self) -> f64 {
        self.lost as f64 / self.expected as f64
    }
}

pub(super) struct Packet {
    pub(super) ssrc: u32,
    seq: u16,
    bytes: u64,
}

pub(super) fn probe(pad: &gst::Pad, submit: impl Fn(Packet) + Send + Sync + 'static) {
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        if let Some(buffer) = info.buffer()
            && let Ok(map) = buffer.map_readable()
            && let [first, _, a, b, _, _, _, _, c, d, e, f, ..] = *map.as_slice()
            && first >> 6 == 2
        {
            submit(Packet {
                ssrc: u32::from_be_bytes([c, d, e, f]),
                seq: u16::from_be_bytes([a, b]),
                bytes: buffer.size() as u64,
            });
        }
        gst::PadProbeReturn::Ok
    });
}

/// Empty starts tracking on the first RTP packet. A new SSRC restarts
/// immediately. A discontinuity needs the next sequential packet to
/// confirm a restart. Normal traffic cancels the candidate, another
/// outlier replaces it. A 64-bit gap mask accepts late
/// arrivals once. Sampling drains counters, retaining the high sequence
/// number for the next interval. Dropping a track discards its window.
#[derive(Default)]
enum Sequence {
    #[default]
    Empty,
    Tracking(Window),
    Confirming {
        prior: Window,
        next: u16,
    },
}

#[derive(Clone, Copy)]
struct Window {
    ssrc: u32,
    high: u16,
    gaps: u64,
}

pub(super) struct Interval {
    since: Instant,
    sequence: Sequence,
    expected: u64,
    lost: u64,
    bytes: u64,
    frames: u32,
    width: u32,
    height: u32,
}
impl Default for Interval {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            sequence: Sequence::Empty,
            expected: 0,
            lost: 0,
            bytes: 0,
            frames: 0,
            width: 0,
            height: 0,
        }
    }
}

impl Interval {
    pub(super) fn frame(&mut self, width: u32, height: u32) {
        self.frames += 1;
        self.width = width;
        self.height = height;
    }

    pub(super) fn packet(&mut self, p: Packet) {
        if let Sequence::Tracking(prior) | Sequence::Confirming { prior, .. } = &self.sequence
            && prior.ssrc == p.ssrc
        {
            let delta = p.seq.wrapping_sub(prior.high) as i16;
            let mut window = *prior;
            match delta {
                0 => {}
                -64..=-1 => {
                    let bit = 1u64 << (-delta - 1);
                    if window.gaps & bit != 0 {
                        window.gaps &= !bit;
                        self.lost -= 1;
                        self.bytes += p.bytes;
                    }
                }
                1..=3000 => {
                    let step = delta as u32;
                    window.gaps = window.gaps.checked_shl(step).unwrap_or(0)
                        | 1u64.checked_shl(step - 1).unwrap_or(0).wrapping_sub(1);
                    window.high = p.seq;
                    self.expected += u64::from(step);
                    self.lost += u64::from(step - 1);
                    self.bytes += p.bytes;
                }
                _ => {
                    if matches!(self.sequence, Sequence::Confirming { next, .. } if next == p.seq) {
                        self.restart(p);
                    } else {
                        self.sequence = Sequence::Confirming {
                            prior: window,
                            next: p.seq.wrapping_add(1),
                        };
                    }
                    return;
                }
            }
            self.sequence = Sequence::Tracking(window);
            return;
        }
        self.restart(p);
    }

    fn restart(&mut self, p: Packet) {
        self.sequence = Sequence::Tracking(Window {
            ssrc: p.ssrc,
            high: p.seq,
            gaps: 0,
        });
        self.expected = 1;
        self.lost = 0;
        self.bytes += p.bytes;
    }

    pub(super) fn sample(&mut self) -> ScreenStats {
        self.sample_at(Instant::now())
    }

    fn sample_at(&mut self, now: Instant) -> ScreenStats {
        let seconds = now.duration_since(self.since).as_secs_f64().max(0.001);
        let stats = ScreenStats {
            width: self.width,
            height: self.height,
            decoded_frames: self.frames,
            unseen: false,
            fps: (self.frames as f64 / seconds).round() as u32,
            kbps: (self.bytes as f64 * 0.008 / seconds).round() as u32,
            loss: PacketLoss::new(self.lost, self.expected),
            quiet: match (self.lost, self.expected) {
                (0, 0) => Quiet::Idle,
                (0, 1..10) => Quiet::Clean,
                _ => Quiet::No,
            },
        };
        if let Sequence::Tracking(window) | Sequence::Confirming { prior: window, .. } =
            &mut self.sequence
        {
            window.gaps = 0;
        }
        self.bytes = 0;
        self.frames = 0;
        self.expected = 0;
        self.lost = 0;
        self.since = now;
        stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn packet(seq: u16) -> Packet {
        Packet {
            ssrc: 1,
            seq,
            bytes: 1000,
        }
    }

    #[test]
    fn slow_text_progress_is_distinct_from_an_interval_without_frames() {
        let mut window = Interval::default();
        window.frame(960, 540);
        let slow = window.sample_at(window.since + Duration::from_secs(3));
        assert_eq!((slow.fps, slow.decoded_frames), (0, 1));
        let stalled = window.sample_at(window.since + Duration::from_secs(3));
        assert_eq!((stalled.fps, stalled.decoded_frames), (0, 0));
    }

    #[test]
    fn wrap_reordering_and_duplicates_are_not_loss() {
        let mut window = Interval::default();
        for seq in [65533, 65535, 65534, 65534, 0, 1, 1, 2, 3, 4, 5, 6] {
            window.packet(packet(seq));
        }
        for _ in 0..48 {
            window.frame(640, 360);
        }
        let end = window.since + Duration::from_secs(2);
        assert_eq!(
            window.sample_at(end),
            ScreenStats {
                width: 640,
                height: 360,
                decoded_frames: 48,
                unseen: false,
                fps: 24,
                kbps: 40,
                loss: PacketLoss::new(0, 10),
                quiet: Quiet::No,
            }
        );
        assert_eq!(
            window.sample_at(end + Duration::from_secs(2)),
            ScreenStats {
                width: 640,
                height: 360,
                quiet: Quiet::Idle,
                ..Default::default()
            }
        );
        window.packet(packet(7));
        assert_eq!(window.sample().quiet, Quiet::Clean);
        window.packet(packet(9));
        assert_eq!(window.sample().quiet, Quiet::No);
    }

    #[test]
    fn resumed_microphone_ignores_loss_and_sequence_gaps_while_inaudible() {
        use super::super::{Binding, Mix, Routing};
        use std::sync::{Arc, Mutex};
        let routes = || Routing::Group {
            microphones: vec![("peer".into(), "track".into())],
            screens: vec![],
        };
        let mut mix = Mix {
            routing: routes(),
            ..Default::default()
        };
        mix.lines.insert(0, ("peer".into(), "track".into()));
        mix.bindings.insert(
            "pad".into(),
            Binding::Microphone(0, "peer".into(), "track".into()),
        );
        let counter = Arc::new(Mutex::new(Interval::default()));
        mix.microphones.insert("pad".into(), counter.clone());
        let receive = |seq| counter.lock().unwrap().packet(packet(seq));
        for (index, base) in [0, 100, 200].into_iter().enumerate() {
            receive(base);
            match index {
                0 => mix.update(|m| m.set_volume("peer", 0.0)),
                1 => mix.update(|m| m.set_deafened(true)),
                _ => mix.update(|m| {
                    m.routing = Routing::Group {
                        microphones: vec![],
                        screens: vec![],
                    }
                }),
            }
            receive(base + 20);
            if index == 1 {
                assert!(!mix.sample_speech_loss());
            }
            mix.update(|m| {
                m.set_volume("peer", 1.0);
                m.set_deafened(false);
                m.routing = routes();
            });
            for seq in base + 40..base + 50 {
                receive(seq);
            }
            assert!(
                !mix.sample_speech_loss(),
                "stale loss after resuming case {index}"
            );
            receive(base + 59);
            mix.update(|m| m.set_volume("peer", 0.5));
            assert!(mix.sample_speech_loss(), "audible gain change erased loss");
        }
    }

    #[test]
    fn an_old_duplicate_cannot_manufacture_a_burst_of_loss() {
        let mut window = Interval::default();
        for seq in 0..=100 {
            window.packet(packet(seq));
        }
        window.packet(packet(35));
        window.packet(packet(101));
        assert_eq!(window.sample().loss, PacketLoss::new(0, 102));
    }

    #[test]
    fn an_outlier_does_not_reopen_a_previous_intervals_gaps() {
        let mut window = Interval::default();
        for seq in [10, 20, 4000] {
            window.packet(packet(seq));
        }
        assert_eq!(window.sample().loss, PacketLoss::new(9, 11));
        window.packet(packet(19));
        for seq in 21..=30 {
            window.packet(packet(seq));
        }
        assert_eq!(window.sample().loss, PacketLoss::new(0, 10));
    }

    #[test]
    fn only_the_latest_restart_candidate_can_confirm_across_wrap() {
        let mut window = Interval::default();
        for seq in [5000, 5010, 20000, 30000, 20001, 65535] {
            window.packet(packet(seq));
        }
        assert_eq!(window.sample().loss, PacketLoss::new(9, 11));
        for seq in 0..10 {
            window.packet(packet(seq));
        }
        assert_eq!(window.sample().loss, PacketLoss::new(0, 10));
        window.packet(packet(5000));
        window.packet(Packet {
            ssrc: 2,
            ..packet(100)
        });
        for seq in 101..110 {
            window.packet(Packet {
                ssrc: 2,
                ..packet(seq)
            });
        }
        assert_eq!(window.sample().loss, PacketLoss::new(0, 10));
    }

    #[test]
    fn one_lost_packet_in_99_is_above_the_recovery_threshold() {
        let mut window = Interval::default();
        for seq in (0..99).filter(|n| *n != 1) {
            window.packet(packet(seq));
        }
        assert!(window.sample().loss.unwrap().fraction() > 0.01);
    }

    #[test]
    fn interval_boundary_keeps_sequence_but_not_old_gaps() {
        let mut window = Interval::default();
        window.packet(packet(10));
        for seq in 12..30 {
            window.packet(packet(seq));
        }
        assert_eq!(window.sample().loss, PacketLoss::new(1, 20));
        window.packet(packet(11));
        for seq in 31..40 {
            window.packet(packet(seq));
        }
        assert_eq!(window.sample().loss, PacketLoss::new(1, 10));
        for seq in 40..49 {
            window.packet(packet(seq));
        }
        assert_eq!(window.sample().loss, None);
    }

    #[test]
    fn ssrc_changes_and_sequence_resets_drop_old_loss() {
        let mut window = Interval::default();
        window.packet(packet(1));
        window.packet(packet(100));
        window.packet(packet(36));
        assert_eq!(window.lost, 97);
        window.packet(packet(4000));
        assert_eq!(window.lost, 97);
        window.packet(packet(4001));
        assert_eq!(window.lost, 0);
        window.packet(packet(4020));
        window.packet(Packet {
            ssrc: 2,
            ..packet(4030)
        });
        assert_eq!(window.sample().loss, None);
    }
}
