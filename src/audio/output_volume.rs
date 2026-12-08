use rodio::cpal::Device;

#[cfg(target_os = "macos")]
#[path = "output_volume/macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "output_volume/windows.rs"]
mod platform;

pub(super) struct MaximumVolume {
    control: platform::VolumeControl,
    previous: f32,
}

impl MaximumVolume {
    pub(super) fn set(device: &Device) -> Option<Self> {
        let control = platform::VolumeControl::new(device)?;
        let previous = control.get()?;
        if previous != 1.0 && !control.set(1.0) {
            return None;
        }
        Some(Self { control, previous })
    }

    pub(super) fn maintain(&self) {
        if self.control.get().is_some_and(|volume| volume != 1.0) {
            self.control.set(1.0);
        }
    }
}

impl Drop for MaximumVolume {
    fn drop(&mut self) {
        if self.previous != 1.0 && self.control.get() == Some(1.0) {
            self.control.set(self.previous);
        }
    }
}
