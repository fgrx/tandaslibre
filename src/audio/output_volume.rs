use rodio::cpal::Device;
use std::time::{Duration, Instant};

const CHECK_INTERVAL: Duration = Duration::from_millis(250);

#[cfg(target_os = "macos")]
#[path = "output_volume/macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "output_volume/windows.rs"]
mod platform;

pub(super) struct MaximumVolume {
    control: platform::VolumeControl,
    previous: f32,
    next_check: Instant,
}

impl MaximumVolume {
    pub(super) fn set(device: &Device) -> Option<Self> {
        let control = platform::VolumeControl::new(device)?;
        let previous = control.get()?;
        if previous != 1.0 && !control.set(1.0) {
            return None;
        }
        Some(Self {
            control,
            previous,
            next_check: Instant::now() + CHECK_INTERVAL,
        })
    }

    pub(super) fn maintain(&mut self, now: Instant) -> Duration {
        if now >= self.next_check {
            if self.control.get().is_some_and(|volume| volume != 1.0) {
                self.control.set(1.0);
            }
            self.next_check = now + CHECK_INTERVAL;
        }
        self.next_check - now
    }
}

impl Drop for MaximumVolume {
    fn drop(&mut self) {
        if self.previous != 1.0 && self.control.get() == Some(1.0) {
            self.control.set(self.previous);
        }
    }
}
