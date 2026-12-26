//! GStreamer 1.22 can retire a transceiver but cannot reactivate it.
//! Keep the direction stable inside webrtcbin only. The publisher has
//! already unlinked the source, and the receiver routes the wire offer.
use gstreamer_sdp::{SDPAttribute, SDPMediaRef, SDPMessage, SDPMessageRef};

const PARKED: &str = "x-clarity-parked";

/// The codecs of a shared screen, each with the number of its format and with
/// the one of what is sent again of it.
pub const SCREENS: [(&str, &str, &str); 2] = [("VP8", "96", "97"), ("AV1", "102", "103")];

/// webrtcbin looks for a free number for what is sent again in every offer,
/// and draws a new source for it. But a server keeps the numbers of the first
/// video line, and the packets keep the first source. So the numbers are
/// fixed, and the source stays the one that the offer `before` named.
pub fn keep_repairs(
    offer: &mut SDPMessage,
    before: Option<&SDPMessageRef>,
) -> Result<(), &'static str> {
    for (index, media) in offer.medias_mut().enumerate() {
        let number = media.attributes().find_map(|attribute| {
            let (again, format) = attribute.value()?.split_once(" apt=")?;
            let (.., fixed) = SCREENS.iter().find(|(_, number, _)| *number == format)?;
            Some((again.to_owned(), (*fixed).to_owned()))
        });
        let source = repair(media).and_then(|(source, again)| {
            let (known, first) = repair(before?.media(index as u32)?)?;
            (known == source).then_some((again, first))
        });
        for (from, to) in number.into_iter().chain(source) {
            rename(media, &from, &to).map_err(|_| "Invalid repair format")?;
        }
    }
    Ok(())
}

/// The source of a line, and the one that sends its lost packets again.
fn repair(media: &SDPMediaRef) -> Option<(String, String)> {
    let group = media.attribute_val("ssrc-group")?.strip_prefix("FID ")?;
    let (source, again) = group.split_once(' ')?;
    Some((source.to_owned(), again.to_owned()))
}

fn rename(media: &mut SDPMediaRef, from: &str, to: &str) -> Result<(), gstreamer::glib::BoolError> {
    if let Some(i) = media.formats().position(|format| format == from) {
        media.replace_format(i as u32, to)?;
    }
    for i in 0..media.attributes_len() {
        let renamed = media.attribute(i).and_then(|attribute| {
            let words = attribute.value()?.split(' ');
            let words: Vec<_> = words
                .map(|word| if word == from { to } else { word })
                .collect();
            Some(SDPAttribute::new(attribute.key(), Some(&words.join(" "))))
        });
        if let Some(renamed) = renamed {
            media.replace_attribute(i, renamed)?;
        }
    }
    Ok(())
}

pub fn legacy() -> bool {
    gstreamer::version() < (1, 24, 0, 0)
}

#[derive(Clone, Copy)]
pub enum Endpoint {
    Publisher,
    Subscriber,
}

// Only the publisher needs to remember the mapping across calls. Mark its
// pending local description after serializing the wire copy. Never trust a
// marker from a remote offer or use the answer to decide which lines stopped.
pub fn transport_offer(
    offer: &mut SDPMessage,
    endpoint: Endpoint,
) -> Result<Vec<usize>, &'static str> {
    let mut parked = Vec::new();
    for (index, media) in offer.medias_mut().enumerate() {
        if !matches!(media.media(), Some("audio" | "video"))
            || (media.port() == 0 && !media.attributes().any(|a| a.key() == "bundle-only"))
            || media
                .attributes()
                .any(|a| matches!(a.key(), "msid" | "ssrc"))
        {
            continue;
        }
        let direction = media
            .attributes()
            .position(|a| matches!(a.key(), "recvonly" | "inactive"));
        if let Some(i) = direction {
            // GStreamer 1.22 validates attribute values as UTF-8 when
            // constructing caps. Use an empty string rather than a null pointer.
            media
                .replace_attribute(i as u32, SDPAttribute::new("sendonly", Some("")))
                .map_err(|_| "Invalid media direction")?;
            parked.push(index);
            if matches!(endpoint, Endpoint::Publisher) {
                media.add_attribute(PARKED, Some("1"));
            }
        }
    }
    Ok(parked)
}

pub fn publisher_lines(offer: &SDPMessageRef) -> Vec<usize> {
    offer
        .medias()
        .enumerate()
        .filter_map(|(i, m)| (m.attribute_val(PARKED) == Some("1")).then_some(i))
        .collect()
}

pub fn answer(
    parked: &[usize],
    answer: &mut SDPMessage,
    endpoint: Endpoint,
) -> Result<(), &'static str> {
    let direction = match endpoint {
        Endpoint::Publisher => "recvonly",
        Endpoint::Subscriber => "inactive",
    };
    for &line in parked {
        let media = answer.media_mut(line as u32).ok_or("Missing media line")?;
        let index = media
            .attributes()
            .position(|a| matches!(a.key(), "recvonly" | "inactive"));
        if let Some(i) = index {
            media
                .replace_attribute(i as u32, SDPAttribute::new(direction, Some("")))
                .map_err(|_| "Invalid media direction")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(lines: &str) -> SDPMessage {
        crate::ensure_gstreamer().unwrap();
        SDPMessage::parse_buffer(
            format!("v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n{lines}").as_bytes(),
        )
        .unwrap()
    }

    #[test]
    fn what_is_sent_again_keeps_its_number_and_its_source_in_every_offer() {
        let screen = |number, source, again| {
            message(&format!(
                "m=video 9 UDP/TLS/RTP/SAVPF 102 {number}\r\na=rtpmap:102 AV1/90000\r\n\
                 a=rtcp-fb:102 nack\r\na=rtpmap:{number} rtx/90000\r\na=fmtp:{number} apt=102\r\n\
                 a=ssrc-group:FID {source} {again}\r\na=ssrc:{source} cname:me\r\n\
                 a=ssrc:{again} cname:me\r\n"
            ))
        };
        let kept = |mut offer: SDPMessage, before| {
            keep_repairs(&mut offer, before).unwrap();
            offer
        };
        let text = |offer: &SDPMessage| offer.as_text().unwrap();
        let first = kept(screen(96, 1, 7), None);
        assert_eq!(text(&first), text(&screen(103, 1, 7)));
        let second = kept(screen(98, 1, 8), Some(&first));
        assert_eq!(text(&second), text(&first));
        // The next share on this line has sources of its own.
        let next = kept(screen(98, 2, 9), Some(&second));
        assert_eq!(text(&next), text(&screen(103, 2, 9)));
    }

    #[test]
    fn stopped_share_stays_inactive_on_wire_but_can_restart_in_legacy_transport() {
        let mut offer = message(
            "m=audio 9 RTP/AVP 111\r\na=sendonly\r\nm=video 0 RTP/AVP 96\r\na=bundle-only\r\na=recvonly\r\n",
        );
        let mut remote = offer.clone();
        transport_offer(&mut offer, Endpoint::Publisher).unwrap();
        assert_eq!(publisher_lines(&offer), [1]);
        let lines = transport_offer(&mut remote, Endpoint::Subscriber).unwrap();
        assert_eq!(lines, [1]);
        assert!(!remote.as_text().unwrap().contains(PARKED));
        assert_eq!(remote.as_text().unwrap().matches("a=sendonly").count(), 2);
        let mut reply = message(
            "m=audio 9 RTP/AVP 111\r\na=recvonly\r\nm=video 9 RTP/AVP 96\r\na=recvonly\r\n",
        );
        answer(&lines, &mut reply, Endpoint::Subscriber).unwrap();
        assert!(reply.as_text().unwrap().ends_with("a=inactive\r\n"));
        answer(&publisher_lines(&offer), &mut reply, Endpoint::Publisher).unwrap();
        assert_eq!(reply.as_text().unwrap().matches("a=recvonly").count(), 2);
    }

    #[test]
    fn remote_marker_cannot_park_a_source_or_reactivate_a_rejected_line() {
        let mut offer = message(
            "m=audio 9 RTP/AVP 111\r\na=sendonly\r\na=x-clarity-parked:1\r\nm=video 0 RTP/AVP 96\r\na=inactive\r\nm=audio 9 RTP/AVP 111\r\na=recvonly\r\na=ssrc:42 cname:source\r\n",
        );
        let before = offer.as_text().unwrap();
        assert!(
            transport_offer(&mut offer, Endpoint::Subscriber)
                .unwrap()
                .is_empty()
        );
        assert_eq!(offer.as_text().unwrap(), before);
    }
}
