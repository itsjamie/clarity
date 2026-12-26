//! Media engine for the native Clarity Share client.
//!
//! [`Playback`] receives one presenter's WebRTC stream, decodes it, and
//! renders it into a dedicated video window with accompanying audio.
//! [`Broadcast`] sends one video source to any number of viewers, each on an
//! independent connection with its own encoder. Callers exchange only Clarity
//! domain values: SDP text, ICE candidates, and
//! [`clarity_protocol::IceConfiguration`]. The underlying media stack is not
//! part of the interface and may change without affecting callers.
//!
//! [`Recorder`] makes a file of a voice message or of the screen.
//!
//! Screen capture is platform-specific. On Linux the desktop portal's picker
//! chooses the source and PipeWire streams it. Windows has no system picker
//! for desktop applications, so callers list sources with
//! `capture_sources` and pass the chosen `CaptureTarget` in the
//! [`CaptureRequest`]; capture runs on Windows Graphics Capture.

// `deny` rather than `forbid`: the native video overlay must speak to
// libwayland and the GstVideoOverlay C API directly, and Windows source and
// audio-session enumeration, the runtime loader and the timers call Win32 and
// COM, so those modules opt back in with a module-level allow. Everything else
// stays safe code.
#![deny(unsafe_code)]

#[cfg(windows)]
#[path = "audio_sessions_windows.rs"]
mod audio_sessions;
mod broadcast;
#[cfg(not(windows))]
mod capture;
#[cfg(windows)]
#[path = "capture_windows.rs"]
mod capture;
mod clip;
mod colors;
pub use clip::{
    ChosenFile, Clip, FileFacts, FileKind, NoFacts, PictureKind, Player, PlayerProblem,
    PlayerState, Speed, Unplayable, look_at,
};
pub(crate) mod gcc;
mod ice;
#[cfg(not(windows))]
mod overlay;
#[cfg(windows)]
#[path = "overlay_windows.rs"]
mod overlay;
mod playback;
mod plugins;
mod preview;
mod rate;
mod record;
pub use record::{Ended, Recorded, Recorder, Recording, RecordingProblem};

mod repair;
#[cfg(not(windows))]
mod runtime;
#[cfg(windows)]
#[path = "runtime_windows.rs"]
mod runtime;
mod runtime_problem;
mod speaker_test;
mod stats;
mod teardown;
#[cfg(not(windows))]
mod timers;
#[cfg(windows)]
#[path = "timers_windows.rs"]
mod timers;
mod voice_devices;
mod voice_link;
pub use voice_devices::{AudioDevice, VoiceDevices};
pub use voice_link::{PeerOutputs, PeerTransport};
mod voice_processing;
pub use voice_processing::VoiceProcessing;
mod voice_runtime;
mod voice_rx;
pub use voice_runtime::check_voice_runtime;
mod voice_sdp;
mod voice_speech;
mod voice_test;
mod voice_tx;
pub use speaker_test::{SpeakerTest, TestSound};
pub use voice_rx::{
    PacketLoss, Quiet, ScreenStats, SpeakersId, VoiceOutput, VoiceReceiver, VoiceRxEvent,
};
pub use voice_test::MicTest;
pub use voice_tx::{
    Resumed, ScreenEncoder, ScreenEncoding, ScreenSender, ScreenSource, ScreenTracks, SoundChange,
    VoiceInput, VoicePublisher, VoiceTxEvent,
};

#[cfg(windows)]
pub use audio_sessions::{
    AudioSession, ProcessInfo, audio_sessions, running_processes, supports_process_loopback,
};
pub use broadcast::{
    AudioCapture, Broadcast, BroadcastConfig, BroadcastError, BroadcastEvent, EncoderSettings,
    REDUCED_VIDEO_KBPS, SharingGap, SharingPart, SourceConfig, SyntheticSource,
    VideoCodecCapability, VideoCodecId, call_sharing_gap, room_sharing_gap, video_codec_inventory,
};
pub use broadcast::{OutgoingAudio, check_audio_inputs};
pub use capture::{CaptureError, CaptureRequest, CaptureStream};
#[cfg(windows)]
pub use capture::{CaptureSource, CaptureTarget, capture_sources};
pub use overlay::{NativeHandle, NativeVideoSurface};
pub use playback::{
    AudioSampleSink, ConnectionState, FrameSink, FrameSlot, IceState, Pixels, Playback,
    PlaybackConfig, PlaybackError, PlaybackEvent, VideoFrame,
};
pub use stats::{AudioStats, SenderStats, StreamStats};
pub use teardown::drain_teardowns;

pub use playback::ensure_gstreamer;
pub use plugins::look_for_plugins;
#[cfg(windows)]
pub use runtime::check_desktop_runtime;
pub use runtime::use_runtime;
pub use runtime_problem::RuntimeProblem;
