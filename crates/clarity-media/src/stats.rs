use std::collections::HashMap;
use std::time::Instant;

use gstreamer::{self as gst, prelude::*};

/// Measured receive-side statistics, reported periodically while media flows.
/// Every field is best-effort: absent values mean the stack has not produced
/// that measurement yet, not that the stream is unhealthy.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StreamStats {
    pub audio: AudioStats,
    pub bitrate_kbps: Option<u32>,
    /// Cumulative packets that didn't come in time, not even when they were
    /// sent again. So nobody sees or hears any other loss.
    pub packets_lost: Option<i64>,
    /// Cumulative packets that came in time, so loss can be shown as a fraction
    /// of `packets_received + packets_lost`.
    pub packets_received: Option<u64>,
    pub round_trip_ms: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frames_per_second: Option<f64>,
    pub codec: Option<String>,
}

/// Byte counter from the previous stats report, kept to derive bitrate from
/// counter deltas the same way the web client does.
pub(crate) struct StatsBaseline {
    pub at: Instant,
    pub bytes_received: u64,
}

/// Measured send-side statistics for one viewer connection. Loss and round
/// trip come from the viewer's RTCP receiver reports, so they reflect what the
/// viewer experienced, not what was transmitted.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SenderStats {
    pub bitrate_kbps: Option<u32>,
    /// Cumulative packets that got lost and weren't sent again.
    pub packets_lost: Option<i64>,
    /// Cumulative packets sent, so the viewer's reported loss can be shown as
    /// a fraction of what was transmitted.
    pub packets_sent: Option<u64>,
    pub round_trip_ms: Option<f64>,
    /// The encoder rate currently targeted for this viewer — the adaptation
    /// controller's decision when adaptive, the configured ceiling otherwise.
    pub target_kbps: u32,
    pub audio_target_kbps: Option<u32>,
    /// The video codec encoding this viewer's stream ("AV1", "VP8").
    pub codec: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AudioStats {
    pub packets_lost: Option<i64>,
    pub jitter_ms: Option<f64>,
    pub concealed_samples: Option<u64>,
    pub decoded_buffers: Option<u64>,
    /// Decoded buffer gaps over 200 ms, including intentional pauses.
    pub gaps: Option<u64>,
}

pub(crate) struct ParsedReport {
    pub audio: AudioStats,
    pub bytes_received: Option<u64>,
    pub packets_lost: Option<i64>,
    pub packets_received: Option<u64>,
    pub round_trip_ms: Option<f64>,
}

pub(crate) struct ParsedSenderReport {
    pub bytes_sent: Option<u64>,
    pub packets_lost: Option<i64>,
    pub packets_sent: Option<u64>,
    pub round_trip_ms: Option<f64>,
}

pub(crate) fn parse_sender_report(report: &gst::StructureRef) -> ParsedSenderReport {
    let mut bytes_sent = None;
    let mut packets_lost = None;
    let mut packets_sent = None;
    let mut round_trip_ms = None;
    for (field, value) in report.iter() {
        let Ok(entry) = value.get::<gst::Structure>() else {
            continue;
        };
        let field = field.as_str();
        if field.starts_with("rtp-outbound-stream-stats") {
            if let Some(bytes) = get_u64(&entry, "bytes-sent") {
                bytes_sent = Some(bytes_sent.unwrap_or(0) + bytes);
            }
            if let Some(packets) = get_u64(&entry, "packets-sent") {
                packets_sent = Some(packets_sent.unwrap_or(0) + packets);
            }
        } else if field.starts_with("rtp-remote-inbound-stream-stats") {
            if let Some(lost) = get_i64(&entry, "packets-lost") {
                packets_lost = Some(packets_lost.unwrap_or(0) + lost);
            }
            if let Some(seconds) = get_f64(&entry, "round-trip-time") {
                round_trip_ms = Some(seconds * 1000.0);
            }
        }
    }
    ParsedSenderReport {
        bytes_sent,
        packets_lost,
        packets_sent,
        round_trip_ms,
    }
}

/// What the queue of each RTP source of a peer counted, by source.
pub(crate) fn queues(peer: &gst::Element) -> HashMap<u32, gst::Structure> {
    let elements = peer.downcast_ref::<gst::Bin>().map(|p| p.iterate_recurse());
    let queues = elements.into_iter().flatten().flatten().filter(|element| {
        element
            .factory()
            .is_some_and(|factory| factory.name() == "rtpjitterbuffer")
    });
    queues
        .filter_map(|queue| {
            let caps = queue.static_pad("sink")?.current_caps()?;
            let source = caps.structure(0)?.get::<u32>("ssrc").ok()?;
            Some((source, queue.property::<gst::Structure>("stats")))
        })
        .collect()
}

/// Extracts the receive-side aggregates from a raw `webrtcbin` stats report.
/// Field types in the report vary across GStreamer versions, so every numeric
/// read tolerates signed, unsigned, and floating representations. The report
/// gives every source the losses of the newest queue, so those come from
/// [`queues`].
pub(crate) fn parse_report(
    report: &gst::StructureRef,
    queues: &HashMap<u32, gst::Structure>,
) -> ParsedReport {
    let mut audio = AudioStats::default();
    let mut bytes_received = None;
    let mut packets_lost = None;
    let mut packets_received = None;
    let mut round_trip_ms = None;
    for (field, value) in report.iter() {
        let Ok(entry) = value.get::<gst::Structure>() else {
            continue;
        };
        let field = field.as_str();
        if field.starts_with("rtp-inbound-stream-stats") {
            let source = get_u64(&entry, "ssrc").and_then(|source| u32::try_from(source).ok());
            let queue = source.and_then(|source| queues.get(&source));
            let lost = queue.and_then(|queue| get_i64(queue, "num-lost"));
            if entry.get::<String>("kind").as_deref() == Ok("audio") {
                audio.packets_lost = lost;
                audio.jitter_ms = get_f64(&entry, "jitter").map(|s| s * 1000.);
            }
            if let Some(bytes) = get_u64(&entry, "bytes-received") {
                bytes_received = Some(bytes_received.unwrap_or(0) + bytes);
            }
            if let Some(lost) = lost {
                packets_lost = Some(packets_lost.unwrap_or(0) + lost);
            }
            if let Some(packets) = queue.and_then(|queue| get_u64(queue, "num-pushed")) {
                packets_received = Some(packets_received.unwrap_or(0) + packets);
            }
        } else if field.starts_with("rtp-remote-inbound-stream-stats")
            && let Some(seconds) = get_f64(&entry, "round-trip-time")
        {
            round_trip_ms = Some(seconds * 1000.0);
        }
    }
    ParsedReport {
        audio,
        bytes_received,
        packets_lost,
        packets_received,
        round_trip_ms,
    }
}

pub(crate) fn bitrate_kbps(previous: Option<&StatsBaseline>, bytes_received: u64) -> Option<u32> {
    let previous = previous?;
    let elapsed = previous.at.elapsed().as_secs_f64();
    if elapsed <= 0.0 {
        return None;
    }
    let delta_bytes = bytes_received.saturating_sub(previous.bytes_received);
    Some(((delta_bytes as f64 * 8.0) / elapsed / 1000.0).round() as u32)
}

pub(crate) fn get_u64(structure: &gst::Structure, name: &str) -> Option<u64> {
    structure
        .get::<u64>(name)
        .ok()
        .or_else(|| {
            structure
                .get::<i64>(name)
                .ok()
                .and_then(|v| u64::try_from(v).ok())
        })
        .or_else(|| structure.get::<u32>(name).ok().map(u64::from))
        .or_else(|| {
            structure
                .get::<i32>(name)
                .ok()
                .and_then(|v| u64::try_from(v).ok())
        })
}

fn get_i64(structure: &gst::Structure, name: &str) -> Option<i64> {
    structure
        .get::<i64>(name)
        .ok()
        .or_else(|| structure.get::<i32>(name).ok().map(i64::from))
        .or_else(|| {
            structure
                .get::<u64>(name)
                .ok()
                .and_then(|v| i64::try_from(v).ok())
        })
        .or_else(|| structure.get::<u32>(name).ok().map(i64::from))
}

fn get_f64(structure: &gst::Structure, name: &str) -> Option<f64> {
    structure.get::<f64>(name).ok()
}

#[test]
fn each_source_has_the_losses_of_its_own_queue() {
    crate::ensure_gstreamer().unwrap();
    let source = |kind: &str, ssrc: u32| {
        gst::Structure::builder("rtp-inbound-stream-stats")
            .field("kind", kind)
            .field("ssrc", ssrc)
            .field("packets-lost", 7i64)
            .build()
    };
    let report = gst::Structure::builder("stats")
        .field("rtp-inbound-stream-stats_1", source("audio", 1))
        .field("rtp-inbound-stream-stats_2", source("video", 2))
        .field("rtp-inbound-stream-stats_3", source("video", 3))
        .build();
    let queue = |lost: u64, pushed: u64| {
        gst::Structure::builder("application/x-rtp-jitterbuffer-stats")
            .field("num-lost", lost)
            .field("num-pushed", pushed)
            .build()
    };
    let queues = HashMap::from([(1, queue(2, 100)), (2, queue(7, 900))]);
    let parsed = parse_report(&report, &queues);
    assert_eq!(parsed.audio.packets_lost, Some(2));
    assert_eq!(parsed.packets_lost, Some(9));
    assert_eq!(parsed.packets_received, Some(1000));
}
