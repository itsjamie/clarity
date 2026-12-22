//! A device-free acoustic path. The reference and microphone clocks come
//! from the same tee. The microphone gets a delayed, attenuated copy of
//! the reference, followed by an independent near-end signal.
use gstreamer::{self as gst, prelude::*};
use std::sync::{Arc, Mutex};

const RATE: usize = 48_000;
const FRAME: usize = RATE / 100;

fn inject(pad: gst::Pad, samples: Vec<i16>) -> Arc<Mutex<usize>> {
    let injected = Arc::new(Mutex::new(0));
    let offset = injected.clone();
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        if let Some(buffer) = info.buffer_mut()
            && let Ok(mut map) = buffer.make_mut().map_writable()
        {
            let mut index = offset.lock().unwrap();
            for bytes in map.as_mut_slice().as_chunks_mut::<2>().0 {
                if let Some(sample) = samples.get(*index) {
                    bytes.copy_from_slice(&sample.to_le_bytes());
                }
                *index += 1;
            }
        }
        gst::PadProbeReturn::Ok
    })
    .unwrap();
    injected
}

fn rms(samples: &[i16]) -> f64 {
    (samples.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / samples.len() as f64).sqrt()
}

#[test]
#[ignore = "real-time audio processing check, requires webrtcdsp"]
fn delayed_echo_is_reduced_and_near_end_remains_audible() {
    clarity_media::ensure_gstreamer().unwrap();
    if ["webrtcdsp", "webrtcechoprobe"]
        .iter()
        .any(|name| gst::ElementFactory::find(name).is_none())
    {
        eprintln!("Skipping echo measurement, missing WebRTC DSP plugin");
        return;
    }
    let mut seed = 42u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as i16 / 4
    };
    // Four seconds of seeded noise, 40 ms delay and half-amplitude
    // reflection. After a one-second tail, speak on the near side only.
    let mut reference: Vec<_> = (0..4 * RATE).map(|_| noise()).collect();
    reference.resize(6 * RATE, 0);
    let mut microphone = vec![0; 6 * RATE];
    for (out, &sample) in microphone[4 * FRAME..].iter_mut().zip(&reference) {
        *out = sample / 2;
    }
    for sample in &mut microphone[5 * RATE..] {
        *sample = noise();
    }
    let raw = rms(&microphone[3 * RATE..4 * RATE]);
    let near = rms(&microphone[5 * RATE..]);
    let pipeline = gst::parse::launch(
        "audiotestsrc is-live=true samplesperbuffer=480 num-buffers=600 name=clocksrc \
        ! audio/x-raw,format=S16LE,rate=48000,channels=1,layout=interleaved ! tee name=split \
        split. ! webrtcechoprobe name=clarity_echo_lab ! fakesink async=false sync=true",
    )
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let capture = gst::parse::bin_from_description(
        "identity name=mic ! webrtcdsp echo-cancel=true probe=clarity_echo_lab \
        noise-suppression=false gain-control=false high-pass-filter=false \
        ! fakesink name=measured async=false sync=false",
        true,
    )
    .unwrap();
    pipeline.add(&capture).unwrap();
    pipeline.by_name("split").unwrap().link(&capture).unwrap();
    let reference_count = inject(
        pipeline
            .by_name("clocksrc")
            .unwrap()
            .static_pad("src")
            .unwrap(),
        reference,
    );
    let microphone_count = inject(
        capture.by_name("mic").unwrap().static_pad("src").unwrap(),
        microphone,
    );
    let output = Arc::new(Mutex::new(Vec::new()));
    let recorded = output.clone();
    capture
        .by_name("measured")
        .unwrap()
        .static_pad("sink")
        .unwrap()
        .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            if let Some(buffer) = info.buffer()
                && let Ok(map) = buffer.map_readable()
            {
                recorded.lock().unwrap().extend(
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
        .unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let result = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(12),
        &[gst::MessageType::Error, gst::MessageType::Eos],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    assert_eq!(result.unwrap().type_(), gst::MessageType::Eos);
    assert_eq!(*reference_count.lock().unwrap(), 6 * RATE);
    assert_eq!(*microphone_count.lock().unwrap(), 6 * RATE);
    let output = output.lock().unwrap();
    assert_eq!(output.len(), 6 * RATE);
    let residual = rms(&output[3 * RATE..4 * RATE]);
    let local = rms(&output[5 * RATE..]);
    println!("echo RMS {raw:.1} -> {residual:.1}, near-end RMS {near:.1} -> {local:.1}");
    assert!(residual < raw * 0.5);
    assert!(local > near * 0.5);
}
