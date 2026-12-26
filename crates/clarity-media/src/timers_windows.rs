//! Windows looks after waiting threads only every 16 ms, unless a program asks
//! for more. GStreamer paces pictures, mixes voices and gives up lost packets
//! by waiting for a clock. So voices would be mixed about 9 ms late, and one in
//! nine pictures of a screen shared at 60 a second would come 30 ms after the
//! one before. Graphics drivers can ask for it on behalf of a program with a
//! window. The command line has none, and not every driver has to.
#![allow(unsafe_code)]

use std::sync::Once;
use windows_sys::Win32::{
    Media::{timeBeginPeriod, timeEndPeriod},
    System::Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
        ProcessPowerThrottling, SetProcessInformation,
    },
};

/// Waits end within a millisecond as long as one of these exists. Whatever
/// captures, sends or plays media keeps one. That costs power, so nothing else
/// does.
pub(crate) struct OnTime(());

impl OnTime {
    pub(crate) fn new() -> Self {
        listen_even_if_hidden();
        // SAFETY: takes a number, and Drop takes it back once.
        unsafe { timeBeginPeriod(1) };
        Self(())
    }
}

impl Drop for OnTime {
    fn drop(&mut self) {
        // SAFETY: belongs to the one call in new().
        unsafe { timeEndPeriod(1) };
    }
}

/// Windows 11 ignores that wish of a program that nobody sees or hears. This
/// one is behind the very game that it shares. Older versions refuse this and
/// do not need it.
fn listen_even_if_hidden() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let always = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        // SAFETY: the structure outlives the call, and the size is its own.
        unsafe {
            SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                (&raw const always).cast(),
                size_of_val(&always) as u32,
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gstreamer::{self as gst, ClockTime, prelude::*};

    #[test]
    fn waits_end_on_time_as_long_as_somebody_needs_it() {
        crate::ensure_gstreamer().unwrap();
        let _on_time = OnTime::new();
        let clock = gst::SystemClock::obtain();
        let mut late: Vec<_> = (0..40)
            .map(|n| {
                let wanted = clock.time() + ClockTime::from_mseconds(3 + n % 9);
                let _ = clock.new_single_shot_id(wanted).wait();
                clock.time().saturating_sub(wanted)
            })
            .collect();
        late.sort();
        // Half of them would be more than 8 ms late.
        assert!(late[20] < ClockTime::from_mseconds(4), "{}", late[20]);
    }
}
