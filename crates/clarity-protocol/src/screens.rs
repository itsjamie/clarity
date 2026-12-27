//! Screen availability and explicit Watch choices for admitted voice members.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Maximum screens one listener can watch, including paused screens and pop-outs.
pub const SCREEN_WATCH_LIMIT: usize = 4;

/// A screen ID survives a pause and an in-place source change. Stopping
/// retires the ID and all its viewers. Only live screens carry media.
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CallScreen {
    #[default]
    Off,
    Live {
        id: String,
        sound: bool,
    },
    Paused {
        id: String,
        sound: bool,
    },
}

impl CallScreen {
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Off => None,
            Self::Live { id, .. } | Self::Paused { id, .. } => Some(id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct ScreenOffer {
    pub publisher: String,
    pub screen: CallScreen,
}

/// Sending requires a live share and at least one viewer. Announced keeps a
/// discoverable, detached video sender for viewers using LiveKit only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScreenUpload {
    Off,
    Announced { id: String, paused: bool },
    Sending { id: String },
}

#[derive(Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScreenRequest {
    Hello { ticket: String },
    Publish { screen: CallScreen },
    Select { ids: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScreenEvent {
    Welcome {
        identity: String,
    },
    Update {
        screens: Vec<ScreenOffer>,
        upload: ScreenUpload,
    },
}
