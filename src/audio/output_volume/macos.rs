#[allow(deprecated)] // The virtual main volume selector belongs to Audio Hardware Service.
use objc2_audio_toolbox::{
    kAudioHardwareServiceDeviceProperty_VirtualMainVolume, AudioHardwareServiceGetPropertyData,
    AudioHardwareServiceSetPropertyData,
};
use objc2_core_audio::{
    kAudioDevicePropertyScopeOutput, kAudioDevicePropertyVolumeScalar,
    kAudioHardwarePropertyTranslateUIDToDevice, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject, kAudioObjectUnknown,
    AudioObjectGetPropertyData, AudioObjectID, AudioObjectPropertyAddress,
    AudioObjectSetPropertyData,
};
use objc2_core_foundation::CFString;
use rodio::cpal::{traits::DeviceTrait, Device};
use std::ptr::{from_mut, from_ref, null, NonNull};

pub(super) struct VolumeControl {
    device: AudioObjectID,
    address: AudioObjectPropertyAddress,
}

impl VolumeControl {
    pub(super) fn new(device: &Device) -> Option<Self> {
        let uid = CFString::from_str(device.id().ok()?.id());
        let qualifier = from_ref(&*uid);
        let address = AudioObjectPropertyAddress {
            mSelector: kAudioHardwarePropertyTranslateUIDToDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut device = kAudioObjectUnknown;
        let mut size = size_of::<AudioObjectID>() as u32;
        // Core Audio expects a CFString pointer as the qualifier and writes one AudioObjectID.
        let status = unsafe {
            AudioObjectGetPropertyData(
                kAudioObjectSystemObject as AudioObjectID,
                NonNull::from(&address),
                size_of::<*const CFString>() as u32,
                from_ref(&qualifier).cast(),
                NonNull::from(&mut size),
                NonNull::from(&mut device).cast(),
            )
        };
        if status != 0 || device == kAudioObjectUnknown {
            return None;
        }
        // Virtual main volume also covers devices with per-channel controls, preserving balance.
        [
            kAudioDevicePropertyVolumeScalar,
            kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
        ]
        .into_iter()
        .map(|selector| Self {
            device,
            address: AudioObjectPropertyAddress {
                mSelector: selector,
                mScope: kAudioDevicePropertyScopeOutput,
                mElement: kAudioObjectPropertyElementMain,
            },
        })
        .find(|control| control.get().is_some())
    }

    #[allow(deprecated)] // The virtual main volume selector belongs to Audio Hardware Service.
    pub(super) fn get(&self) -> Option<f32> {
        let mut volume = 0.0_f32;
        let mut size = size_of::<f32>() as u32;
        // Both selectors read a Float32 and take no qualifier data.
        let status = unsafe {
            if self.address.mSelector == kAudioHardwareServiceDeviceProperty_VirtualMainVolume {
                AudioHardwareServiceGetPropertyData(
                    self.device,
                    &self.address,
                    0,
                    null(),
                    &mut size,
                    from_mut(&mut volume).cast(),
                )
            } else {
                AudioObjectGetPropertyData(
                    self.device,
                    NonNull::from(&self.address),
                    0,
                    null(),
                    NonNull::from(&mut size),
                    NonNull::from(&mut volume).cast(),
                )
            }
        };
        (status == 0 && size == size_of::<f32>() as u32).then_some(volume)
    }

    #[allow(deprecated)]
    pub(super) fn set(&self, volume: f32) -> bool {
        let size = size_of::<f32>() as u32;
        // Both selectors take a Float32 and no qualifier data.
        let status = unsafe {
            if self.address.mSelector == kAudioHardwareServiceDeviceProperty_VirtualMainVolume {
                AudioHardwareServiceSetPropertyData(
                    self.device,
                    &self.address,
                    0,
                    null(),
                    size,
                    from_ref(&volume).cast(),
                )
            } else {
                AudioObjectSetPropertyData(
                    self.device,
                    NonNull::from(&self.address),
                    0,
                    null(),
                    size,
                    NonNull::from(&volume).cast(),
                )
            }
        };
        status == 0
    }
}
