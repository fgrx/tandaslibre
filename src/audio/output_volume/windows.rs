use rodio::cpal::{platform::DeviceInner, Device};
use std::ptr::null;
use windows::Win32::{Media::Audio::Endpoints::IAudioEndpointVolume, System::Com::CLSCTX_ALL};

pub(super) struct VolumeControl(IAudioEndpointVolume);

impl VolumeControl {
    pub(super) fn new(device: &Device) -> Option<Self> {
        let DeviceInner::Wasapi(device) = device.as_inner();
        // CPAL has initialized COM on this thread when resolving the WASAPI device.
        unsafe { device.immdevice()?.Activate(CLSCTX_ALL, None) }
            .ok()
            .map(Self)
    }

    pub(super) fn get(&self) -> Option<f32> {
        unsafe { self.0.GetMasterVolumeLevelScalar() }.ok()
    }

    pub(super) fn set(&self, volume: f32) -> bool {
        unsafe { self.0.SetMasterVolumeLevelScalar(volume, null()) }.is_ok()
    }
}
