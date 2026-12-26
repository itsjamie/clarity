//! A direct viewer joins an encoder that may already be mid-frame. The
//! appsrc boundary carries RTP in one direction only. Pass picture requests
//! back to that encoder, including a first one when the transport connects.
use super::*;
use std::time::Instant;

/// One encoder supplies all recipients. Ready accepts the first request.
/// Sent coalesces requests from the same burst for 300 ms, then accepts
/// another. The capture owns this history and drops it on retirement.
#[derive(Default)]
pub(super) enum Requests {
    #[default]
    Ready,
    Sent(Instant),
}

impl Requests {
    fn accept(&mut self, now: Instant) -> bool {
        if matches!(self, Self::Sent(last) if now.saturating_duration_since(*last) < Duration::from_millis(300))
        {
            return false;
        }
        *self = Self::Sent(now);
        true
    }
}

pub(super) fn bridge(
    peer: &gst::Element,
    feed: &Arc<Feed>,
    source: &gst::Pad,
    targets: &Arc<Mutex<Targets>>,
) -> Result<(), String> {
    let input = source.downgrade();
    let targets = Arc::downgrade(targets);
    let live = Arc::downgrade(feed);
    let request = move || {
        let (Some(feed), Some(targets)) = (live.upgrade(), targets.upgrade()) else {
            return;
        };
        if !targets
            .lock()
            .expect("media plan")
            .pictures
            .accept(Instant::now())
        {
            return;
        }
        // Leave the receiving transport's locks before entering the capture
        // pipeline. Never address a new encoder by a reused webrtcbin pad.
        let live = live.clone();
        let input = input.clone();
        feed.app.call_async(move |_| {
            let (Some(_feed), Some(input)) = (live.upgrade(), input.upgrade()) else {
                return;
            };
            if !input.is_linked() {
                return;
            }
            let event = gst::Structure::builder("GstForceKeyUnit")
                .field("running-time", gst::ClockTime::NONE)
                .field("all-headers", false)
                .field("count", 0u32)
                .build();
            let _ = input.send_event(gst::event::CustomUpstream::new(event));
        });
    };
    let connected = request.clone();
    peer.connect_notify(Some("connection-state"), move |peer, _| {
        if peer.property::<rtc::WebRTCPeerConnectionState>("connection-state")
            == rtc::WebRTCPeerConnectionState::Connected
        {
            connected();
        }
    });
    feed.app
        .static_pad("src")
        .ok_or(FAILED)?
        .add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
            if info
                .event()
                .and_then(|e| e.structure())
                .is_some_and(|s| s.name() == "GstForceKeyUnit")
            {
                request();
                return gst::PadProbeReturn::Handled;
            }
            gst::PadProbeReturn::Ok
        })
        .ok_or(FAILED)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simultaneous_viewers_request_one_picture_and_do_not_extend_the_cooldown() {
        let mut requests = Requests::default();
        let now = Instant::now();
        assert!(requests.accept(now));
        assert!(!requests.accept(now));
        assert!(!requests.accept(now + Duration::from_millis(299)));
        assert!(requests.accept(now + Duration::from_millis(300)));
    }
}
