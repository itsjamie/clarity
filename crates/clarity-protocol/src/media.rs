//! Voice messages and videos in conversations. What an app may send, and the
//! words that stand for them in apps that cannot show them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Six hours.
pub const MAX_MEDIA_MILLISECONDS: u32 = 6 * 3600 * 1000;
pub const MAX_MEDIA_SIDE: u16 = 8192;
/// The most bytes of a still as it is sent. The server keeps a smaller one.
pub const MAX_STILL_BYTES: u32 = 256 * 1024;
pub const MAX_WAVEFORM_BARS: usize = 64;
pub const MAX_WAVEFORM_LEVEL: u8 = 31;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub enum MediaKind {
    Voice,
    Video,
}

/// A voice message or a video. Its bytes travel like those of a file.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Media {
    Available {
        kind: MediaKind,
        name: String,
        size: u32,
        // What the sender said. Good enough to lay out a page, never to rely on.
        milliseconds: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        width: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        height: Option<u16>,
        // How loud a voice message is over its length, at most 64 numbers from 0 to 31.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        waveform: Option<Vec<u8>>,
        // There is a still to ask for.
        poster: bool,
        #[ts(type = "number")]
        expires_at: u64,
    },
    Expired,
}

/// The largest voice message or video that this server takes, in bytes. The
/// still does not count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct MediaLimits {
    pub size: u32,
}

/// The text of a message whose sender wrote nothing, such as "Voice message
/// (0:12)". Older apps show it, because they do not know the media. Newer
/// ones leave the text out when it is exactly this.
#[must_use]
pub fn media_words(kind: MediaKind, milliseconds: u32) -> String {
    let what = match kind {
        MediaKind::Voice => "Voice message",
        MediaKind::Video => "Video",
    };
    let seconds = (milliseconds.saturating_add(500) / 1000).max(1);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{what} ({hours}:{minutes:02}:{seconds:02})")
    } else {
        format!("{what} ({minutes}:{seconds:02})")
    }
}

/// Lengths around every edge, for the tests of an app with its own version.
#[must_use]
pub fn media_words_examples() -> Vec<(MediaKind, u32, String)> {
    let lengths = [
        1,
        499,
        1_499,
        1_500,
        12_000,
        59_499,
        59_500,
        65_000,
        600_000,
        3_599_499,
        3_599_500,
        3_725_000,
        MAX_MEDIA_MILLISECONDS,
    ];
    [MediaKind::Voice, MediaKind::Video]
        .into_iter()
        .flat_map(|kind| lengths.map(|ms| (kind, ms, media_words(kind, ms))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChannelMessage, FileAction, FileRequest, FileResponse};
    use serde_json::json;

    #[test]
    fn the_words_say_what_it_is_and_how_long() {
        let voice = |ms| media_words(MediaKind::Voice, ms);
        assert_eq!(voice(12_000), "Voice message (0:12)");
        assert_eq!(media_words(MediaKind::Video, 65_000), "Video (1:05)");
        for (ms, time) in [
            (0, "0:01"),
            (1, "0:01"),
            (1_499, "0:01"),
            (1_500, "0:02"),
            (59_499, "0:59"),
            (59_500, "1:00"),
            (600_000, "10:00"),
            (3_599_500, "1:00:00"),
            (3_725_000, "1:02:05"),
            (MAX_MEDIA_MILLISECONDS, "6:00:00"),
            (u32::MAX, "1193:02:47"),
        ] {
            assert_eq!(voice(ms), format!("Voice message ({time})"));
        }
    }

    fn message() -> serde_json::Value {
        json!({"id":"m", "author":"clr-AAAA-AAAA", "body":"Voice message (0:12)", "sentAt":1, "media":{
            "type":"available", "kind":"voice", "name":"Voice.webm", "size":48000, "milliseconds":12000,
            "waveform":[0,31], "poster":false, "expiresAt":604801
        }})
    }

    #[test]
    fn media_travels_in_camel_case_and_leaves_out_what_it_lacks() {
        for media in [
            message()["media"].clone(),
            json!({"type":"available", "kind":"video", "name":"a.mp4", "size":1, "milliseconds":1,
                "width":1920, "height":1080, "poster":true, "expiresAt":2}),
            json!({"type":"expired"}),
        ] {
            let parsed: Media = serde_json::from_value(media.clone()).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap(), media);
        }
    }

    #[test]
    fn an_upload_names_everything_and_takes_no_other_fields() {
        let mut request = json!({"groupId":"g", "channelId":"c", "action":{
            "type":"uploadMedia", "nonce":"n", "body":"Video (1:05)", "replyTo":{"id":"m", "revision":2},
            "kind":"video", "name":"a.mp4", "size":5, "milliseconds":65000, "width":640, "height":360, "poster":9
        }});
        let parsed: FileRequest = serde_json::from_value(request.clone()).unwrap();
        assert_eq!(serde_json::to_value(&parsed).unwrap(), request);
        assert!(matches!(
            parsed.action,
            FileAction::UploadMedia {
                poster: 9,
                waveform: None,
                ..
            }
        ));
        request["action"]["place"] = json!("52.1,4.3");
        assert!(serde_json::from_value::<FileRequest>(request).is_err());
    }

    #[test]
    fn the_answer_for_a_video_names_its_kind_and_size() {
        let head = json!({"type":"media", "kind":"video", "name":"a.mp4", "size":7});
        let parsed: FileResponse = serde_json::from_value(head.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), head);
    }

    /// The message as the apps installed before this change declare it, copied
    /// from 1f23a92. They ignore the media and show the words.
    #[test]
    fn an_app_that_does_not_know_media_still_reads_the_words() {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Before {
            #[serde(default)]
            attachment: Option<crate::Attachment>,
            id: String,
            author: String,
            body: String,
            sent_at: u64,
        }
        let page = message();
        let new: ChannelMessage = serde_json::from_value(page.clone()).unwrap();
        assert!(matches!(new.media, Some(Media::Available { .. })));
        let old: Before = serde_json::from_value(page).unwrap();
        assert_eq!(old.body, media_words(MediaKind::Voice, 12_000));
        assert_eq!((old.id, old.author, old.sent_at), (new.id, new.author, 1));
        assert!(old.attachment.is_none());
    }
}
