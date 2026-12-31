//! Small helpers for values below HKEY_CURRENT_USER.

use crate::text::wide;
use windows::Win32::System::Registry::*;
use windows::core::PCWSTR;

pub fn get_u32(key: &str, name: &str) -> Option<u32> {
    let (k, n) = (wide(key), wide(name));
    let (mut v, mut size) = (0u32, 4u32);
    // SAFETY: out pointers match the requested DWORD type.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(k.as_ptr()),
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as *mut _),
            Some(&mut size),
        )
    };
    r.is_ok().then_some(v)
}

pub fn exists(key: &str, name: &str) -> bool {
    let (k, n) = (wide(key), wide(name));
    // SAFETY: only asks for the presence of the value.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_ANY, None, None, None) }.is_ok()
}

fn set(key: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> bool {
    let (k, n) = (wide(key), wide(name));
    // SAFETY: data pointer and length belong together.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(k.as_ptr()),
            PCWSTR(n.as_ptr()),
            kind.0,
            Some(data.as_ptr() as *const _),
            data.len() as u32,
        )
    }
    .is_ok()
}

pub fn set_u32(key: &str, name: &str, v: u32) -> bool {
    set(key, name, REG_DWORD, &v.to_le_bytes())
}

pub fn set_text(key: &str, name: &str, v: &str) -> bool {
    let b: Vec<u8> = wide(v).iter().flat_map(|c| c.to_le_bytes()).collect();
    set(key, name, REG_SZ, &b)
}

pub fn delete_value(key: &str, name: &str) {
    let (k, n) = (wide(key), wide(name));
    // SAFETY: NUL-terminated strings.
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()));
    }
}

pub fn delete_key(key: &str) {
    let k = wide(key);
    // SAFETY: NUL-terminated string.
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()));
    }
}
