//! `%APPDATA%\Zack\config.ini`: a handful of `name = value` lines.

use crate::text::t;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    pub search_hotkey: String,
    pub panel_hotkey: String,
    pub web_search: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            search_hotkey: "alt+space".into(),
            panel_hotkey: "alt+shift+space".into(),
            web_search: "https://duckduckgo.com/?q=".into(),
        }
    }
}

fn env_dir(var: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Zack")
}

pub fn file() -> PathBuf {
    env_dir("APPDATA").join("config.ini")
}

/// Folder for the index.
pub fn data_dir() -> PathBuf {
    env_dir("LOCALAPPDATA")
}

pub fn load() -> Config {
    let path = file();
    match std::fs::read_to_string(&path) {
        Ok(s) => parse(&s),
        Err(_) => {
            let c = Config::default();
            let _ = std::fs::create_dir_all(path.parent().unwrap());
            let head = t(
                "; Zack-Einstellungen. Nach dem Speichern Zack neu starten.\r\n; Tasten: alt, ctrl, shift, win + a-z, 0-9, f1-f12, space\r\n",
                "; Zack settings. Restart Zack after saving.\r\n; Keys: alt, ctrl, shift, win + a-z, 0-9, f1-f12, space\r\n",
            );
            let body = format!(
                "{head}search_hotkey = {}\r\npanel_hotkey = {}\r\nweb_search = {}\r\n",
                c.search_hotkey, c.panel_hotkey, c.web_search
            );
            let _ = std::fs::write(&path, body);
            c
        }
    }
}

fn parse(s: &str) -> Config {
    let mut c = Config::default();
    for line in s.lines().map(str::trim).filter(|l| !l.starts_with(';')) {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim().to_owned();
        match k.trim() {
            "search_hotkey" => c.search_hotkey = v,
            "panel_hotkey" => c.panel_hotkey = v,
            // Only real web addresses: this string is handed to the shell.
            "web_search" if v.starts_with("https://") || v.starts_with("http://") => c.web_search = v,
            _ => {}
        }
    }
    c
}

/// "ctrl+alt+space" -> (modifier bits, virtual key)
pub fn hotkey(s: &str) -> Option<(u32, u32)> {
    let (mut mods, mut key) = (0, None);
    for part in s.to_lowercase().split('+').map(str::trim) {
        match part {
            "alt" => mods |= 1,
            "ctrl" | "strg" => mods |= 2,
            "shift" | "umschalt" => mods |= 4,
            "win" => mods |= 8,
            "space" | "leertaste" => key = Some(0x20),
            p if p.len() == 1 && p.as_bytes()[0].is_ascii_alphanumeric() => key = Some(p.as_bytes()[0].to_ascii_uppercase() as u32),
            p => {
                let n: u32 = p.strip_prefix('f')?.parse().ok()?;
                key = (1..=12).contains(&n).then_some(0x6F + n);
            }
        }
    }
    key.filter(|_| mods != 0).map(|k| (mods, k))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hotkeys() {
        assert_eq!(hotkey("Alt+Space"), Some((1, 0x20)));
        assert_eq!(hotkey("ctrl + shift + F12"), Some((6, 0x7B)));
        assert_eq!(hotkey("a"), None);
        assert_eq!(hotkey("ctrl+quatsch"), None);
    }
    #[test]
    fn web_search_must_be_a_web_address() {
        assert_eq!(parse("web_search = C:\\evil.exe").web_search, Config::default().web_search);
        assert_eq!(parse("web_search = https://x.org/?q=").web_search, "https://x.org/?q=");
    }
}
