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
//! Screen capture is platform-specific. On Linux the desktop portal's picker
//! chooses the source and PipeWire streams it. Windows has no system picker
//! for desktop applications, so callers list sources with
//! `capture_sources` and pass the chosen `CaptureTarget` in the
//! [`CaptureRequest`]; capture runs on Windows Graphics Capture.

// `deny` rather than `forbid`: the native video overlay must speak to
// libwayland and the GstVideoOverlay C API directly, and Windows source and
// audio-session enumeration call Win32 and COM, so those modules opt back in
// with a module-level allow. Everything else stays safe code.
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
pub(crate) mod gcc;
mod ice;
#[cfg(not(windows))]
mod overlay;
#[cfg(windows)]
#[path = "overlay_windows.rs"]
mod overlay;
mod playback;
mod rate;
mod stats;
mod teardown;
mod voice_devices;
pub use voice_devices::{AudioDevice, VoiceDevices};
mod voice_processing;
pub use voice_processing::VoiceProcessing;
mod voice_runtime;
mod voice_rx;
pub use voice_runtime::check_voice_runtime;
mod voice_sdp;
mod voice_speech;
mod voice_test;
mod voice_tx;
pub use voice_rx::{PacketLoss, Quiet, ScreenStats, VoiceOutput, VoiceReceiver, VoiceRxEvent};
pub use voice_test::MicTest;
pub use voice_tx::{
    Resumed, ScreenEncoder, ScreenEncoding, ScreenSender, VoiceInput, VoicePublisher, VoiceTxEvent,
};

#[cfg(windows)]
pub use audio_sessions::{
    AudioSession, ProcessInfo, audio_sessions, running_processes, supports_process_loopback,
};
pub use broadcast::{
    AudioCapture, Broadcast, BroadcastConfig, BroadcastError, BroadcastEvent, EncoderSettings,
    SourceConfig, SyntheticSource, VideoCodecCapability, VideoCodecId, video_codec_inventory,
};
pub use broadcast::{OutgoingAudio, check_audio_inputs};
pub use capture::{CaptureError, CaptureRequest, CaptureStream};
#[cfg(windows)]
pub use capture::{CaptureSource, CaptureTarget, capture_sources};
pub use overlay::{NativeHandle, NativeVideoSurface};
pub use playback::{
    AudioSampleSink, ConnectionState, FrameSink, IceState, Playback, PlaybackConfig, PlaybackError,
    PlaybackEvent, VideoFrame,
};
pub use stats::{AudioStats, SenderStats, StreamStats};
pub use teardown::drain_teardowns;

pub use playback::ensure_gstreamer;

/// Check the Windows shared runtime before the desktop process starts.
#[cfg(windows)]
pub fn check_desktop_runtime() -> Result<(), String> {
    let (major, minor, ..) = gstreamer::version();
    if major != 1 || minor < 28 {
        return Err(format!(
            "Expected GStreamer 1.28 or newer, found {major}.{minor}"
        ));
    }
    ensure_gstreamer().map_err(|e| e.to_string())?;
    for name in [
        "webrtcbin",
        "nicesrc",
        "opusenc",
        "opusdec",
        "rtpav1pay",
        "rtpav1depay",
        "vp8enc",
        "vp9enc",
    ] {
        if gstreamer::ElementFactory::find(name).is_none() {
            return Err(format!("Missing or blocked GStreamer element {name}"));
        }
    }
    Ok(())
}
