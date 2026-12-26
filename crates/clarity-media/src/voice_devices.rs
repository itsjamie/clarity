//! Endpoint metadata stays local. Only the platform's voice provider is
//! queried, and discovery never takes an audio element out of NULL.
use gstreamer::{self as gst, prelude::*};

#[cfg(all(test, target_os = "linux"))]
mod pulse;

#[cfg(windows)]
const PROVIDER: &str = "wasapi2deviceprovider";
#[cfg(not(windows))]
const PROVIDER: &str = "pulsedeviceprovider";
pub(crate) const SOURCE: &str = if cfg!(windows) {
    "wasapi2src"
} else {
    "pulsesrc"
};
pub(crate) const SINK: &str = if cfg!(windows) {
    "wasapi2sink"
} else {
    "pulsesink"
};

/// Equal devices share an ID. The name is only a label, which can change
/// while the device keeps working.
#[derive(Clone, Eq)]
pub struct AudioDevice {
    id: String,
    name: String,
    factory: &'static str,
}

impl PartialEq for AudioDevice {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.factory == other.factory
    }
}

impl AudioDevice {
    /// A microphone from an earlier choice. It need not be connected.
    pub fn microphone(id: String, name: String) -> Self {
        Self {
            id,
            name,
            factory: SOURCE,
        }
    }

    /// Speakers from an earlier choice. They need not be connected.
    pub fn speakers(id: String, name: String) -> Self {
        Self {
            id,
            name,
            factory: SINK,
        }
    }

    /// The system's own name for it, which stays on this computer.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// A device that was unplugged after it was chosen.
    #[cfg(test)]
    pub(crate) fn missing() -> Self {
        Self::microphone("clarity-missing-device".into(), "Missing".into())
    }

    pub(crate) fn apply(&self, element: &gst::Element) -> Result<(), ()> {
        if element.factory().is_none_or(|f| f.name() != self.factory) {
            return Err(());
        }
        // IDs are opaque. In particular they must never enter a launch string.
        element.set_property("device", &self.id);
        (element.property::<Option<String>>("device").as_ref() == Some(&self.id))
            .then_some(())
            .ok_or(())
    }
}

#[derive(Default)]
pub struct VoiceDevices {
    pub inputs: Vec<AudioDevice>,
    pub outputs: Vec<AudioDevice>,
}

fn usable(id: &str, loopback: bool) -> bool {
    !loopback && !id.trim().is_empty() && !id.ends_with(".monitor")
}

/// On Windows GStreamer lists the default of the system once more, as if it
/// were a device of its own. It would follow the system under another name.
/// PulseAudio's `is-default` is about a real device, so that one stays.
fn follows_system(properties: Option<&gst::StructureRef>) -> bool {
    properties.is_some_and(|all| all.get("device.default") == Ok(true))
}

impl VoiceDevices {
    pub fn discover() -> Result<Self, String> {
        crate::ensure_gstreamer().map_err(|_| "Audio system unavailable")?;
        let provider = gst::DeviceProviderFactory::by_name(PROVIDER).ok_or("No audio provider")?;
        let mut result = Self::default();
        for device in provider.devices() {
            if follows_system(device.properties().as_deref()) {
                continue;
            }
            let Ok(element) = device.create_element(None) else {
                continue;
            };
            let Some(factory) = element.factory() else {
                continue;
            };
            let (factory, list) = match factory.name().as_str() {
                SOURCE => (SOURCE, &mut result.inputs),
                SINK => (SINK, &mut result.outputs),
                _ => continue,
            };
            let Some(id) = element.property::<Option<String>>("device") else {
                continue;
            };
            let loopback =
                element.find_property("loopback").is_some() && element.property::<bool>("loopback");
            if !usable(&id, loopback) || list.iter().any(|d| d.id == id) {
                continue;
            }
            list.push(AudioDevice {
                id,
                name: device.display_name().to_string(),
                factory,
            });
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_default_aliases_and_render_monitors() {
        assert!(!usable("", false));
        assert!(!usable("speaker", true));
        assert!(!usable("alsa_output.analog-stereo.monitor", false));
        assert!(usable("alsa_input.usb", false));
    }

    #[test]
    fn the_default_of_the_system_is_not_offered_as_a_device_of_its_own() {
        crate::ensure_gstreamer().unwrap();
        let marked = |name: &str, value: bool| {
            let properties = gst::Structure::builder("device").field(name, value);
            follows_system(Some(&properties.build()))
        };
        assert!(marked("device.default", true));
        assert!(!marked("device.default", false));
        assert!(!marked("is-default", true));
        assert!(!follows_system(None));
    }

    #[test]
    fn a_renamed_device_is_still_the_same_device() {
        let device = AudioDevice::missing();
        let mut renamed = device.clone();
        renamed.name = "Studio headset".into();
        assert!(device == renamed);
        renamed.id = "another".into();
        assert!(device != renamed);
    }

    #[test]
    #[ignore = "requires a desktop with an installed audio provider and endpoints"]
    fn enumerated_endpoints_round_trip_without_starting_capture() {
        let devices = VoiceDevices::discover().unwrap();
        println!(
            "inputs={} outputs={}",
            devices.inputs.len(),
            devices.outputs.len()
        );
        assert!(!devices.inputs.is_empty() && !devices.outputs.is_empty());
        for device in devices.inputs.iter().chain(&devices.outputs) {
            assert!(!device.name.starts_with("Default Audio "));
            let element = gst::ElementFactory::make(device.factory).build().unwrap();
            device.apply(&element).unwrap();
            assert_eq!(element.current_state(), gst::State::Null);
        }
    }
}
