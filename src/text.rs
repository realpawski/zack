//! German and English, picked once from the Windows display language.

use std::sync::OnceLock;

pub fn german() -> bool {
    static G: OnceLock<bool> = OnceLock::new();
    *G.get_or_init(|| {
        if let Some(l) = std::env::var_os("ZACK_LANG") {
            return l == "de";
        }
        const LANG_GERMAN: u16 = 0x07;
        // SAFETY: no arguments, no failure mode.
        unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff == LANG_GERMAN }
    })
}

pub fn t(de: &'static str, en: &'static str) -> &'static str {
    if german() { de } else { en }
}

/// 1234567 -> "1.234.567" (or with commas in English).
pub fn number(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(if german() { '.' } else { ',' });
        }
        out.push(c);
    }
    out
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
