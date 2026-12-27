//! Group media signaling. The server assigns both endpoints and the lifetime
//! of each link. Descriptions and candidates never go to the whole channel.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub enum MediaPreference {
    #[default]
    Automatic,
    Server,
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct PeerMedia {
    pub microphone: bool,
    pub screen: crate::CallScreen,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct PeerMember {
    pub identity: String,
    pub media: PeerMedia,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PeerSource {
    Microphone,
    Screen { id: String, sound: bool },
}

impl PeerSource {
    /// SDP media lines in transport order. A screen can only carry sound
    /// when the sender announced that sound as part of the same share.
    pub fn media_lines(&self) -> &'static [&'static str] {
        match self {
            Self::Microphone => &["audio"],
            Self::Screen { sound: false, .. } => &["video"],
            Self::Screen { sound: true, .. } => &["video", "audio"],
        }
    }
}

/// Peer owns one unidirectional connection. Requested and capacity use
/// the same SFU publication for all recipients of that source. Legacy
/// identifies a server route explicitly requested for an older client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MediaRoute {
    Peer { id: String },
    Requested,
    Capacity,
    Legacy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct PeerLink {
    pub publisher: String,
    pub subscriber: String,
    pub source: PeerSource,
    pub route: MediaRoute,
    pub saving: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum PeerSignal {
    Offer { sdp: String },
    Answer { sdp: String },
    Candidate { line: u32, value: String },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum PeerRequest {
    Hello {
        ticket: String,
        preference: MediaPreference,
    },
    Prefer {
        preference: MediaPreference,
    },
    Publish {
        media: PeerMedia,
    },
    Watch {
        id: String,
        saving: bool,
    },
    Stop {
        id: String,
    },
    Signal {
        link: String,
        signal: PeerSignal,
    },
    /// Fresh outbound feedback only. One slow viewer cannot establish
    /// that a publisher is running out of upload.
    Feedback {
        link: String,
        limited: bool,
    },
    Retry {
        link: String,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PeerEvent {
    Welcome {
        identity: String,
    },
    Layout {
        preference: MediaPreference,
        members: Vec<PeerMember>,
        // Older clients cannot negotiate. Their presence never opts anyone in.
        legacy: Vec<String>,
        links: Vec<PeerLink>,
    },
    Signal {
        link: String,
        signal: PeerSignal,
    },
}
