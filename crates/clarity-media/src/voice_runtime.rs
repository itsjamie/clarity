//! Offline runtime diagnostic for unpacked installers and local troubleshooting.
use gstreamer::{self as gst, prelude::*};
use std::sync::{Arc, Mutex};

/// Load the native call dependencies without opening a device or joining a
/// room. Exercise a second of generated audio through the voice codec and RTP.
pub fn check_voice_runtime() -> Result<(), String> {
    crate::ensure_gstreamer().map_err(|e| e.to_string())?;
    for factory in [
        crate::voice_devices::SOURCE,
        crate::voice_devices::SINK,
        "autoaudiosink",
        "audiomixer",
        "audiotestsrc",
        "webrtcbin",
        "rtpbin",
        "nicesrc",
        "nicesink",
        "dtlssrtpenc",
        "dtlssrtpdec",
        "srtpenc",
        "srtpdec",
    ] {
        gst::ElementFactory::find(factory)
            .and_then(|feature| feature.load().ok())
            .ok_or_else(|| format!("Cannot load voice element {factory}"))?;
    }
    round_trip(440)
}

fn round_trip(frequency: u16) -> Result<(), String> {
    let pipeline = gst::parse::launch(&format!(
        "audiotestsrc wave=sine freq={frequency} samplesperbuffer=480 num-buffers=100 ! {} \
         ! volume ! opusenc audio-type=voice inband-fec=true packet-loss-percentage=10 dtx=true \
         ! rtpopuspay pt=111 ! rtpopusdepay ! opusdec use-inband-fec=true plc=true \
         ! audioconvert ! audio/x-raw,format=S16LE,rate=48000,channels=1 ! fakesink name=out sync=false",
        crate::VoiceProcessing::OFF.chain()
    ))
    .map_err(|e| e.to_string())?
    .downcast::<gst::Pipeline>()
    .map_err(|_| "Expected a voice pipeline")?;
    let bus = pipeline.bus().ok_or("Missing voice bus")?;
    let pcm = Arc::new(Mutex::new(Vec::with_capacity(48_000)));
    let samples = pcm.clone();
    pipeline
        .by_name("out")
        .and_then(|sink| sink.static_pad("sink"))
        .ok_or("Missing voice output")?
        .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            if let Some(buffer) = info.buffer()
                && let Ok(map) = buffer.map_readable()
            {
                samples.lock().expect("tone samples").extend(
                    map.as_slice()
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .map(i16::from_le_bytes),
                );
            }
            gst::PadProbeReturn::Ok
        })
        .ok_or("Cannot monitor voice output")?;
    let result = pipeline.set_state(gst::State::Playing).map(|_| {
        bus.timed_pop_filtered(
            gst::ClockTime::from_seconds(10),
            &[gst::MessageType::Error, gst::MessageType::Eos],
        )
    });
    pipeline
        .set_state(gst::State::Null)
        .map_err(|e| e.to_string())?;
    let message = result
        .map_err(|e| e.to_string())?
        .ok_or("Voice check timed out")?;
    if let gst::MessageView::Error(error) = message.view() {
        return Err(error.error().to_string());
    }
    // Ignore codec startup and count rising crossings in the central half second.
    let pcm = pcm.lock().expect("tone samples");
    let middle = pcm
        .get(12_000..36_000)
        .ok_or("Too little decoded voice audio")?;
    let cycles = middle
        .windows(2)
        .filter(|pair| pair[0] < 4096 && pair[1] >= 4096)
        .count();
    if !(215..=225).contains(&cycles) {
        return Err("Decoded voice tone missing or distorted".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn offline_voice_check_requires_a_decoded_tone() {
        super::check_voice_runtime().unwrap();
        assert_eq!(
            super::round_trip(880).unwrap_err(),
            "Decoded voice tone missing or distorted"
        );
    }
}
