//! Volume, microphone and output device.

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::*;
use windows::core::{GUID, HRESULT, IUnknown, PCWSTR, Result, interface};

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Level {
    pub name: String,
    pub value: f32,
    pub muted: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub active: bool,
}

/// Undocumented but stable since Windows 7; the only way to change the default device.
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    unsafe fn r0(&self) -> HRESULT;
    unsafe fn r1(&self) -> HRESULT;
    unsafe fn r2(&self) -> HRESULT;
    unsafe fn r3(&self) -> HRESULT;
    unsafe fn r4(&self) -> HRESULT;
    unsafe fn r5(&self) -> HRESULT;
    unsafe fn r6(&self) -> HRESULT;
    unsafe fn r7(&self) -> HRESULT;
    unsafe fn r8(&self) -> HRESULT;
    unsafe fn r9(&self) -> HRESULT;
    unsafe fn set_default_endpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
}
const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

fn devices() -> Result<IMMDeviceEnumerator> {
    // SAFETY: COM is initialised on this thread.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn volume_of(flow: EDataFlow) -> Result<(IMMDevice, IAudioEndpointVolume)> {
    // SAFETY: plain COM calls.
    unsafe {
        let d = devices()?.GetDefaultAudioEndpoint(flow, eMultimedia)?;
        let v = d.Activate(CLSCTX_ALL, None)?;
        Ok((d, v))
    }
}

fn name_of(d: &IMMDevice) -> String {
    // SAFETY: the string is freed after copying.
    unsafe {
        d.OpenPropertyStore(STGM_READ)
            .and_then(|s| {
                s.GetValue(&windows::Win32::Foundation::PROPERTYKEY {
                    // PKEY_Device_DeviceDesc: "Headphones" rather than "Headphones (Realtek ...)"
                    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
                    pid: 2,
                })
            })
            .and_then(|v| PropVariantToStringAlloc(&v))
            .map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                s
            })
            .unwrap_or_default()
    }
}

fn id_of(d: &IMMDevice) -> String {
    // SAFETY: the string is freed after copying.
    unsafe {
        d.GetId().map_or_else(
            |_| String::new(),
            |p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                s
            },
        )
    }
}

fn level(flow: EDataFlow) -> Option<Level> {
    let (d, v) = volume_of(flow).ok()?;
    // SAFETY: plain COM calls.
    unsafe { Some(Level { name: name_of(&d), value: v.GetMasterVolumeLevelScalar().ok()?, muted: v.GetMute().ok()?.as_bool() }) }
}

pub fn output() -> Option<Level> {
    level(eRender)
}
pub fn input() -> Option<Level> {
    level(eCapture)
}

fn set(flow: EDataFlow, x: f32) {
    if let Ok((_, v)) = volume_of(flow) {
        // SAFETY: plain COM calls.
        unsafe {
            let _ = v.SetMasterVolumeLevelScalar(x.clamp(0.0, 1.0), std::ptr::null());
            let _ = v.SetMute(false, std::ptr::null());
        }
    }
}
fn toggle_mute(flow: EDataFlow) {
    if let Ok((_, v)) = volume_of(flow) {
        // SAFETY: plain COM calls.
        unsafe {
            if let Ok(m) = v.GetMute() {
                let _ = v.SetMute(!m.as_bool(), std::ptr::null());
            }
        }
    }
}
pub fn set_output(x: f32) {
    set(eRender, x)
}
pub fn set_input(x: f32) {
    set(eCapture, x)
}
pub fn mute_output() {
    toggle_mute(eRender)
}
pub fn mute_input() {
    toggle_mute(eCapture)
}

pub fn outputs() -> Vec<Device> {
    let list = || -> Result<Vec<Device>> {
        // SAFETY: plain COM calls.
        unsafe {
            let e = devices()?;
            let active = e.GetDefaultAudioEndpoint(eRender, eMultimedia).map(|d| id_of(&d)).unwrap_or_default();
            let c = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            (0..c.GetCount()?)
                .map(|i| {
                    let d = c.Item(i)?;
                    let id = id_of(&d);
                    Ok(Device { active: id == active, name: name_of(&d), id })
                })
                .collect()
        }
    };
    list().unwrap_or_default()
}

pub fn select_output(id: &str) {
    let id = crate::text::wide(id);
    // SAFETY: see `IPolicyConfig`; failure is reported through the HRESULT.
    unsafe {
        if let Ok(p) = CoCreateInstance::<_, IPolicyConfig>(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) {
            for role in [eConsole, eMultimedia, eCommunications] {
                let _ = p.set_default_endpoint(PCWSTR(id.as_ptr()), role);
            }
        }
    }
}
