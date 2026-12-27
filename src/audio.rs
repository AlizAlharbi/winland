//! Speaker volume, microphone mute and the level meter.

use crate::event::{Ev, post};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::{GUID, PCWSTR, Result, implement};

/// Marks changes made by Winland itself.
const OURS: GUID = GUID::from_u128(0x7d1c_5a0e_93b2_4c11_9a57_2f0d61c3b8e4);

#[implement(IAudioEndpointVolumeCallback)]
struct OnVolume {
    mic: bool,
}

impl IAudioEndpointVolumeCallback_Impl for OnVolume_Impl {
    fn OnNotify(&self, d: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        let d = unsafe { &*d };
        if self.mic {
            post(Ev::Mic { muted: d.bMuted.as_bool() });
        } else {
            post(Ev::Volume { level: d.fMasterVolume, muted: d.bMuted.as_bool(), ours: d.guidEventContext == OURS });
        }
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct OnDevice;

impl IMMNotificationClient_Impl for OnDevice_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if role == eConsole {
            post(Ev::AudioDevice);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

struct End {
    vol: IAudioEndpointVolume,
    cb: IAudioEndpointVolumeCallback,
    dev: IMMDevice,
}

impl End {
    fn new(e: &IMMDeviceEnumerator, mic: bool) -> Result<End> {
        unsafe {
            let dev = e.GetDefaultAudioEndpoint(if mic { eCapture } else { eRender }, eConsole)?;
            let vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
            let cb: IAudioEndpointVolumeCallback = OnVolume { mic }.into();
            vol.RegisterControlChangeNotify(&cb)?;
            Ok(End { vol, cb, dev })
        }
    }
    fn muted(&self) -> bool {
        unsafe { self.vol.GetMute() }.is_ok_and(|m| m.as_bool())
    }
}

impl Drop for End {
    fn drop(&mut self) {
        unsafe {
            let _ = self.vol.UnregisterControlChangeNotify(&self.cb);
        }
    }
}

pub struct Audio {
    list: IMMDeviceEnumerator,
    _watch: IMMNotificationClient,
    out: Option<End>,
    mic: Option<End>,
    meter: Option<IAudioMeterInformation>,
}

impl Audio {
    pub fn new() -> Result<Audio> {
        unsafe {
            let list: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let watch: IMMNotificationClient = OnDevice.into();
            list.RegisterEndpointNotificationCallback(&watch)?;
            let mut a = Audio { list, _watch: watch, out: None, mic: None, meter: None };
            a.rebind();
            Ok(a)
        }
    }

    /// Follows the default devices after a headset is plugged in or out.
    pub fn rebind(&mut self) {
        self.meter = None;
        self.out = End::new(&self.list, false).ok();
        self.mic = End::new(&self.list, true).ok();
    }

    pub fn volume(&self) -> (f32, bool) {
        self.out
            .as_ref()
            .map(|e| (unsafe { e.vol.GetMasterVolumeLevelScalar() }.unwrap_or(0.0), e.muted()))
            .unwrap_or((0.0, true))
    }

    pub fn set_volume(&self, v: f32) {
        if let Some(e) = &self.out {
            unsafe {
                let _ = e.vol.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), &OURS);
                if v > 0.0 && e.muted() {
                    let _ = e.vol.SetMute(false, &OURS);
                }
            }
        }
    }

    pub fn toggle_mute(&self) {
        if let Some(e) = &self.out {
            unsafe {
                let _ = e.vol.SetMute(!e.muted(), &OURS);
            }
        }
    }

    pub fn has_mic(&self) -> bool {
        self.mic.is_some()
    }

    pub fn mic_muted(&self) -> bool {
        self.mic.as_ref().is_some_and(|e| e.muted())
    }

    pub fn set_mic_muted(&self, m: bool) {
        if let Some(e) = &self.mic {
            unsafe {
                let _ = e.vol.SetMute(m, &OURS);
            }
        }
    }

    /// Loudness right now, 0 to 1. The meter exists only while something shows it.
    pub fn peak(&mut self) -> f32 {
        if self.meter.is_none() {
            self.meter = self.out.as_ref().and_then(|e| unsafe { e.dev.Activate(CLSCTX_ALL, None).ok() });
        }
        self.meter.as_ref().and_then(|m| unsafe { m.GetPeakValue().ok() }).unwrap_or(0.0)
    }

    pub fn drop_meter(&mut self) {
        self.meter = None;
    }
}
