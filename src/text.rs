//! Texts. English is the default; the user can pick another language in the settings.

mod table;

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::GetDateFormatEx;
use windows::core::PCWSTR;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Lang {
    #[default]
    En,
    De,
    Es,
    Fr,
}

impl Lang {
    pub const ALL: [Lang; 4] = [Lang::En, Lang::De, Lang::Es, Lang::Fr];
    pub fn code(self) -> &'static str {
        ["en", "de", "es", "fr"][self as usize]
    }
    pub fn name(self) -> &'static str {
        ["English", "Deutsch", "Español", "Français"][self as usize]
    }
    pub fn from_code(s: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.code() == s)
    }
    fn locale(self) -> &'static str {
        ["en-US", "de-DE", "es-ES", "fr-FR"][self as usize]
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn lang() -> Lang {
    Lang::ALL[LANG.load(Relaxed) as usize]
}
pub fn set_lang(l: Lang) {
    LANG.store(l as u8, Relaxed);
}

/// The English text is the key; a text without a translation stays English.
pub fn t(en: &'static str) -> &'static str {
    translate(en, lang())
}

fn translate(en: &'static str, l: Lang) -> &'static str {
    static MAP: OnceLock<HashMap<&'static str, [&'static str; 3]>> = OnceLock::new();
    if l == Lang::En {
        return en;
    }
    let map = MAP.get_or_init(|| table::TABLE.iter().map(|r| (r.0, r.1)).collect());
    map.get(en).map_or(en, |r| r[l as usize - 1])
}

/// 1234567 -> "1,234,567", with the separator of the language.
pub fn number(n: usize) -> String {
    let sep = [',', '.', '.', '\u{202F}'][lang() as usize];
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// "7.4" or "7,4".
pub fn decimal(x: f64, digits: usize) -> String {
    let s = format!("{x:.digits$}");
    if lang() == Lang::En { s } else { s.replace('.', ",") }
}

fn date(now: &SYSTEMTIME, pattern: &str) -> String {
    let mut buf = [0u16; 80];
    let (pattern, locale) = (wide(pattern), wide(lang().locale()));
    // SAFETY: the buffer length is passed along with the buffer.
    let n = unsafe {
        GetDateFormatEx(PCWSTR(locale.as_ptr()), Default::default(), Some(now), PCWSTR(pattern.as_ptr()), Some(&mut buf), PCWSTR::null())
    };
    String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize])
}

/// "Wednesday, January 13" in the current language.
pub fn long_date(now: &SYSTEMTIME) -> String {
    date(now, ["dddd, MMMM d", "dddd, d. MMMM", "dddd, d 'de' MMMM", "dddd d MMMM"][lang() as usize])
}
/// "Wed 13"
pub fn short_date(now: &SYSTEMTIME) -> String {
    date(now, "ddd d")
}
/// "Wed"
pub fn weekday(now: &SYSTEMTIME) -> String {
    date(now, "ddd")
}
/// "January 2027"
pub fn month(now: &SYSTEMTIME) -> String {
    date(now, "MMMM yyyy")
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `t("…")` in the source must have a row in the table.
    #[test]
    fn everything_is_translated() {
        fn visit(dir: &std::path::Path, found: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    visit(&p, found);
                } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("text.rs") {
                    let s = std::fs::read_to_string(&p).unwrap().replace("t(\n", "t(");
                    for (at, _) in s.match_indices("t(") {
                        if at > 0 && (s.as_bytes()[at - 1].is_ascii_alphanumeric() || b"_.".contains(&s.as_bytes()[at - 1])) {
                            continue;
                        }
                        let Some(rest) = s[at + 2..].trim_start().strip_prefix('"') else { continue };
                        found.push(rest[..rest.find('"').unwrap()].replace("\\n", "\n"));
                    }
                }
            }
        }
        let mut found = Vec::new();
        visit(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
        assert!(found.len() > 60, "the search for texts is broken");
        let missing: Vec<_> = found.iter().filter(|f| !table::TABLE.iter().any(|r| r.0 == f.as_str())).collect();
        assert!(missing.is_empty(), "no translation for {missing:#?}");
        let unused: Vec<_> = table::TABLE.iter().filter(|r| !found.iter().any(|f| f == r.0)).map(|r| r.0).collect();
        assert!(unused.is_empty(), "never used: {unused:#?}");
    }

    #[test]
    fn languages() {
        assert_eq!(translate("Search", Lang::De), "Suche");
        assert_eq!(translate("Search", Lang::En), "Search");
        assert_eq!(Lang::from_code("fr"), Some(Lang::Fr));
    }
}
