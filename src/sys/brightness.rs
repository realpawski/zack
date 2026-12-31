//! Screen brightness: built-in panels through the display driver, monitors through DDC/CI.

use std::ffi::c_void;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::core::{BOOL, w};

const IOCTL_QUERY: u32 = 0x23_0498;
const IOCTL_SET: u32 = 0x23_049C;

fn panel(code: u32, input: Option<[u8; 3]>) -> Option<[u8; 3]> {
    // SAFETY: DISPLAY_BRIGHTNESS is three bytes: policy, AC level, DC level.
    unsafe {
        let h = CreateFileW(
            w!("\\\\.\\LCD"),
            0x8000_0000 | 0x4000_0000,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            Default::default(),
            None,
        )
        .ok()?;
        let (mut out, mut got) = ([0u8; 3], 0);
        let r = DeviceIoControl(
            h,
            code,
            input.as_ref().map(|i| i.as_ptr() as *const c_void),
            if input.is_some() { 3 } else { 0 },
            Some(out.as_mut_ptr() as *mut c_void),
            3,
            Some(&mut got),
            None,
        );
        let _ = CloseHandle(h);
        r.ok()?;
        (input.is_some() || got == 3).then_some(out)
    }
}

fn each_monitor(mut f: impl FnMut(HANDLE)) {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the vector passed below.
        unsafe { (*(list.0 as *mut Vec<HMONITOR>)).push(m) };
        true.into()
    }
    let mut list: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback only runs during the call; monitor handles are released afterwards.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut list as *mut _ as isize));
        for m in list {
            let mut n = 0;
            if GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n).is_err() || n == 0 {
                continue;
            }
            let mut p = vec![PHYSICAL_MONITOR::default(); n as usize];
            if GetPhysicalMonitorsFromHMONITOR(m, &mut p).is_ok() {
                p.iter().for_each(|p| f(p.hPhysicalMonitor));
                let _ = DestroyPhysicalMonitors(&p);
            }
        }
    }
}

/// 0..1, or `None` when no screen lets us control it.
pub fn get() -> Option<f32> {
    if let Some(b) = panel(IOCTL_QUERY, None) {
        return Some(b[1].max(b[2]) as f32 / 100.0);
    }
    let mut found = None;
    each_monitor(|m| {
        let (mut lo, mut now, mut hi) = (0, 0, 0);
        // SAFETY: valid monitor handle and out pointers.
        if found.is_none() && unsafe { GetMonitorBrightness(m, &mut lo, &mut now, &mut hi) } != 0 && hi > lo {
            found = Some((now.saturating_sub(lo)) as f32 / (hi - lo) as f32);
        }
    });
    found
}

pub fn set(x: f32) {
    let pct = (x.clamp(0.0, 1.0) * 100.0).round() as u8;
    if panel(IOCTL_SET, Some([3, pct, pct])).is_some() {
        return;
    }
    each_monitor(|m| {
        let (mut lo, mut now, mut hi) = (0, 0, 0);
        // SAFETY: valid monitor handle and out pointers.
        unsafe {
            if GetMonitorBrightness(m, &mut lo, &mut now, &mut hi) != 0 && hi > lo {
                SetMonitorBrightness(m, lo + ((hi - lo) as f32 * x.clamp(0.0, 1.0)).round() as u32);
            }
        }
    });
}
