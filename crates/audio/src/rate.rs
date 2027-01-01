use anyhow::Result;
#[cfg(target_os = "macos")]
use {anyhow::ensure, cpal::traits::DeviceTrait};

/// Holds a device at a sample rate and puts the old one back when recording ends. The rate is
/// shared with every other app using the device, so it must not be left changed.
pub struct RateGuard {
    #[cfg(target_os = "macos")]
    saved: Option<(objc2_core_audio::AudioObjectID, f64)>,
}

#[cfg(target_os = "macos")]
mod rate {
    use std::ptr::{NonNull, null};
    use std::time::{Duration, Instant};

    use objc2_core_audio::*;

    fn address() -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress {
            mSelector: kAudioDevicePropertyNominalSampleRate,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        }
    }

    pub fn get(id: AudioObjectID) -> Option<f64> {
        let (mut addr, mut hz, mut size) = (address(), 0f64, 8u32);
        let status = unsafe {
            AudioObjectGetPropertyData(
                id,
                NonNull::from(&mut addr),
                0,
                null(),
                NonNull::from(&mut size),
                NonNull::from(&mut hz).cast(),
            )
        };
        (status == 0).then_some(hz)
    }

    /// Ask for a rate and wait until the hardware has really changed. USB interfaces can take
    /// a few seconds, and until then they still report the old rate.
    pub fn set(id: AudioObjectID, mut hz: f64) -> bool {
        let mut addr = address();
        let status = unsafe {
            AudioObjectSetPropertyData(id, NonNull::from(&mut addr), 0, null(), 8, NonNull::from(&mut hz).cast())
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while status == 0 && Instant::now() < deadline {
            if get(id) == Some(hz) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    /// Look the device up by its Core Audio UID.
    pub fn object_for_uid(uid: &str) -> Option<AudioObjectID> {
        let mut addr = AudioObjectPropertyAddress {
            mSelector: kAudioHardwarePropertyTranslateUIDToDevice,
            ..address()
        };
        let uid = objc2_core_foundation::CFString::from_str(uid);
        let uid_ptr: *const objc2_core_foundation::CFString = &*uid;
        let (mut id, mut size) = (0 as AudioObjectID, 4u32);
        let status = unsafe {
            AudioObjectGetPropertyData(
                kAudioObjectSystemObject as AudioObjectID,
                NonNull::from(&mut addr),
                size_of_val(&uid_ptr) as u32,
                (&raw const uid_ptr).cast(),
                NonNull::from(&mut size),
                NonNull::from(&mut id).cast(),
            )
        };
        (status == 0 && id != 0).then_some(id)
    }
}

impl RateGuard {
    #[cfg(target_os = "macos")]
    pub fn switch(device: &cpal::Device, hz: u32) -> Result<Self> {
        let id = device.id()?.id().to_owned();
        let Some(id) = rate::object_for_uid(&id) else { return Ok(Self { saved: None }) };
        // From here on the guard exists, so a failed switch is undone as well.
        let guard = Self { saved: rate::get(id).filter(|old| *old != hz as f64).map(|old| (id, old)) };
        if guard.saved.is_some() {
            ensure!(rate::set(id, hz as f64), "the device would not switch to {hz} Hz");
        }
        Ok(guard)
    }

    #[cfg(not(target_os = "macos"))]
    pub fn switch(_: &cpal::Device, _: u32) -> Result<Self> {
        Ok(Self {})
    }
}

#[cfg(target_os = "macos")]
impl Drop for RateGuard {
    fn drop(&mut self) {
        // Always set it: mid-switch, the device can still claim to be at the old rate.
        if let Some((id, hz)) = self.saved
            && !rate::set(id, hz) {
                eprintln!("could not return the device to {hz} Hz");
            }
    }
}
