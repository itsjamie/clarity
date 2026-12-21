use super::{Instant, gst};
use gst::prelude::*;

/// Interval rates at the decoder. Bitrate includes RTP headers and loss
/// counts gaps still present downstream of the WebRTC jitter buffer.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct ScreenStats {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub kbps: u32,
    pub loss_permille: Option<u16>,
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

/// Empty starts tracking on the first RTP packet. A new SSRC or a large
/// discontinuity restarts the window. A 64-bit gap mask accepts late
/// arrivals once. Sampling drains counters, retaining the high sequence
/// number for the next interval. Dropping a track discards its window.
#[derive(Default)]
enum Sequence {
    #[default]
    Empty,
    Tracking {
        ssrc: u32,
        high: u16,
        gaps: u64,
    },
}

pub(super) struct Interval {
    since: Instant,
    sequence: Sequence,
    expected: u64,
    lost: u64,
    bytes: u64,
    frames: u64,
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
        if let Sequence::Tracking { ssrc, high, gaps } = &mut self.sequence
            && *ssrc == p.ssrc
        {
            let delta = p.seq.wrapping_sub(*high) as i16;
            match delta {
                0 => return,
                -64..=-1 => {
                    let bit = 1u64 << (-delta - 1);
                    if *gaps & bit == 0 {
                        return;
                    }
                    *gaps &= !bit;
                    self.lost -= 1;
                    self.bytes += p.bytes;
                    return;
                }
                1..=3000 => {
                    let step = delta as u32;
                    *gaps = gaps.checked_shl(step).unwrap_or(0)
                        | 1u64.checked_shl(step - 1).unwrap_or(0).wrapping_sub(1);
                    *high = p.seq;
                    self.expected += u64::from(step);
                    self.lost += u64::from(step - 1);
                    self.bytes += p.bytes;
                    return;
                }
                _ => {}
            }
        }
        self.sequence = Sequence::Tracking {
            ssrc: p.ssrc,
            high: p.seq,
            gaps: 0,
        };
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
            fps: (self.frames as f64 / seconds).round() as u32,
            kbps: (self.bytes as f64 * 0.008 / seconds).round() as u32,
            loss_permille: (self.expected >= 10).then(|| (self.lost * 1000 / self.expected) as u16),
        };
        if let Sequence::Tracking { gaps, .. } = &mut self.sequence {
            *gaps = 0;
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
                fps: 24,
                kbps: 40,
                loss_permille: Some(0)
            }
        );
        assert_eq!(
            window.sample_at(end + Duration::from_secs(2)),
            ScreenStats {
                width: 640,
                height: 360,
                ..Default::default()
            }
        );
    }

    #[test]
    fn interval_boundary_keeps_sequence_but_not_old_gaps() {
        let mut window = Interval::default();
        window.packet(packet(10));
        for seq in 12..30 {
            window.packet(packet(seq));
        }
        assert_eq!(window.sample().loss_permille, Some(50));
        window.packet(packet(11));
        for seq in 31..40 {
            window.packet(packet(seq));
        }
        assert_eq!(window.sample().loss_permille, Some(100));
        for seq in 40..49 {
            window.packet(packet(seq));
        }
        assert_eq!(window.sample().loss_permille, None);
    }

    #[test]
    fn ssrc_changes_and_sequence_resets_drop_old_loss() {
        let mut window = Interval::default();
        window.packet(packet(1));
        window.packet(packet(100));
        window.packet(packet(36));
        assert_eq!(window.lost, 97);
        window.packet(packet(4000));
        assert_eq!(window.lost, 0);
        window.packet(packet(4020));
        window.packet(Packet {
            ssrc: 2,
            ..packet(4030)
        });
        assert_eq!(window.sample().loss_permille, None);
    }
}
