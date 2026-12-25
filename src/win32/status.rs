use super::*;
use windows::Win32::{
    Media::Audio::{Endpoints::*, *},
    NetworkManagement::WiFi::*,
    System::Com::*,
};
use windows_core::implement;

#[implement(IAudioEndpointVolumeCallback, IMMNotificationClient)]
struct Listener(isize);
impl Listener_Impl {
    fn signal(&self, device: bool) -> Result<()> {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.0 as _)),
                STATUS,
                WPARAM(device as usize),
                LPARAM(0),
            );
        }
        Ok(())
    }
}
impl IAudioEndpointVolumeCallback_Impl for Listener_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        self.signal(false)
    }
}
impl IMMNotificationClient_Impl for Listener_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eMultimedia {
            self.signal(true)
        } else {
            Ok(())
        }
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}
unsafe extern "system" fn wireless(_: *mut L2_NOTIFICATION_DATA, ctx: *mut std::ffi::c_void) {
    unsafe {
        let _ = PostMessageW(Some(HWND(ctx)), STATUS, WPARAM(0), LPARAM(0));
    }
}

pub struct Status {
    wlan: HANDLE,
    devices: Option<IMMDeviceEnumerator>,
    listener: IMMNotificationClient,
    callback: IAudioEndpointVolumeCallback,
    volume: Option<IAudioEndpointVolume>,
    pub wifi: bool,
    pub level: Option<f32>,
}
impl Status {
    pub fn new(h: HWND) -> Self {
        unsafe {
            let listener: IMMNotificationClient = Listener(h.0 as _).into();
            let callback = listener.cast().unwrap();
            let devices: Option<IMMDeviceEnumerator> =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).ok();
            if let Some(d) = &devices {
                let _ = d.RegisterEndpointNotificationCallback(&listener);
            }
            let mut wlan = HANDLE::default();
            if WlanOpenHandle(2, None, &mut 0, &mut wlan) == 0 {
                WlanRegisterNotification(
                    wlan,
                    WLAN_NOTIFICATION_SOURCE_ACM,
                    true,
                    Some(wireless),
                    Some(h.0),
                    None,
                    None,
                );
            }
            let mut s = Self {
                wlan,
                devices,
                listener,
                callback,
                volume: None,
                wifi: false,
                level: None,
            };
            s.update(true);
            s
        }
    }
    pub fn update(&mut self, device: bool) {
        unsafe {
            if device {
                if let Some(v) = self.volume.take() {
                    let _ = v.UnregisterControlChangeNotify(&self.callback);
                }
                self.volume = self
                    .devices
                    .as_ref()
                    .and_then(|d| d.GetDefaultAudioEndpoint(eRender, eMultimedia).ok())
                    .and_then(|d| {
                        d.Activate::<IAudioEndpointVolume>(CLSCTX_INPROC_SERVER, None)
                            .ok()
                    });
                if let Some(v) = &self.volume {
                    let _ = v.RegisterControlChangeNotify(&self.callback);
                }
            }
            self.level = self.volume.as_ref().and_then(|v| {
                if v.GetMute().ok()?.as_bool() {
                    Some(0.)
                } else {
                    v.GetMasterVolumeLevelScalar().ok()
                }
            });
            let mut list = std::ptr::null_mut();
            self.wifi = false;
            if !self.wlan.is_invalid()
                && WlanEnumInterfaces(self.wlan, None, &mut list) == 0
                && !list.is_null()
            {
                let first = std::ptr::addr_of!((*list).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>();
                self.wifi = std::slice::from_raw_parts(first, (*list).dwNumberOfItems as usize)
                    .iter()
                    .any(|i| i.isState == wlan_interface_state_connected);
                WlanFreeMemory(list.cast());
            }
        }
    }
}
impl Drop for Status {
    fn drop(&mut self) {
        unsafe {
            if let Some(v) = &self.volume {
                let _ = v.UnregisterControlChangeNotify(&self.callback);
            }
            if let Some(d) = &self.devices {
                let _ = d.UnregisterEndpointNotificationCallback(&self.listener);
            }
            if !self.wlan.is_invalid() {
                WlanCloseHandle(self.wlan, None);
            }
        }
    }
}
