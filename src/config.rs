//! `%APPDATA%\Zack\config.ini`: a handful of `name = value` lines.

use crate::text::Lang;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BarMode {
    /// Other windows end where the bar begins.
    #[default]
    Reserve,
    /// Always visible, on top of other windows.
    Overlap,
    /// Slides in when the mouse touches the edge of the screen.
    Hide,
}

/// An app that stays in the bar while it is not running.
#[derive(Clone, PartialEq, Debug)]
pub struct Pin {
    /// What a running window is recognised by: its app id or the path of its program.
    pub key: String,
    /// What to start: `app:<id>` or a file.
    pub open: String,
    pub name: String,
    /// What else its windows may be recognised by, or empty.
    pub exe: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Config {
    pub lang: Lang,
    pub search_hotkey: String,
    pub panel_hotkey: String,
    pub win_key: bool,
    pub bar: bool,
    pub bar_top: bool,
    pub bar_mode: BarMode,
    /// Shows on the icons in the bar which programs have sent a notification.
    pub marks: bool,
    /// Shows at the top of the screen what a new notification says.
    pub banner: bool,
    /// Opens the hub when the mouse touches the middle of the upper edge.
    pub notch: bool,
    /// Looks for a newer version once an hour.
    pub updates: bool,
    /// Remembers what was copied, in memory only.
    pub clipboard: bool,
    /// Asks lrclib.net for the lyrics of the current song.
    pub lyrics: bool,
    /// Videos of a part of the screen together with the camera.
    pub recorder: bool,
    /// A page in the hub for voice calls in Discord.
    pub discord: bool,
    /// The application the user has created for it at Discord. Not a secret.
    pub discord_id: String,
    pub web_search: String,
    /// `None` until the bar was used for the first time.
    pub pins: Option<Vec<Pin>>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            lang: Lang::En,
            search_hotkey: "alt+space".into(),
            panel_hotkey: "alt+shift+space".into(),
            win_key: false,
            bar: false,
            bar_top: false,
            bar_mode: BarMode::Reserve,
            marks: true,
            banner: false,
            notch: false,
            updates: true,
            clipboard: true,
            lyrics: false,
            recorder: false,
            discord: false,
            discord_id: String::new(),
            web_search: "https://duckduckgo.com/?q=".into(),
            pins: None,
        }
    }
}

fn env_dir(var: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Zack")
}

/// Folder for settings, the week plan and the board.
pub fn user_dir() -> PathBuf {
    env_dir("APPDATA")
}
pub fn file() -> PathBuf {
    user_dir().join("config.ini")
}
/// Folder for the index.
pub fn data_dir() -> PathBuf {
    env_dir("LOCALAPPDATA")
}

/// `None` when there are no settings yet.
pub fn load() -> Option<Config> {
    std::fs::read_to_string(file()).ok().map(|s| parse(&s))
}

pub fn save(c: &Config) -> std::io::Result<()> {
    write_file("config.ini", &render(c))
}

/// Writes a file in the user folder so that a crash never leaves half of it.
pub fn write_file(name: &str, body: &str) -> std::io::Result<()> {
    let dir = user_dir();
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{name}.new"));
    std::fs::write(&tmp, body)?;
    std::fs::rename(tmp, dir.join(name))
}

fn render(c: &Config) -> String {
    let yes = |b| if b { "yes" } else { "no" };
    let mode = match c.bar_mode {
        BarMode::Reserve => "reserve",
        BarMode::Overlap => "overlap",
        BarMode::Hide => "hide",
    };
    let mut s = format!(
        "; Zack settings. Everything here can also be changed in the settings window.\r\n\
         ; Keys: alt, ctrl, shift, win + a-z, 0-9, f1-f12, space\r\n\
         language = {}\r\nsearch_hotkey = {}\r\npanel_hotkey = {}\r\nwindows_key = {}\r\n\
         bar = {}\r\nbar_position = {}\r\n; reserve, overlap or hide\r\nbar_mode = {mode}\r\nmarks = {}\r\nbanner = {}\r\nnotch = {}\r\nupdates = {}\r\nclipboard = {}\r\nlyrics = {}\r\nrecorder = {}\r\ndiscord = {}\r\ndiscord_id = {}\r\nweb_search = {}\r\n",
        c.lang.code(),
        c.search_hotkey,
        c.panel_hotkey,
        yes(c.win_key),
        yes(c.bar),
        if c.bar_top { "top" } else { "bottom" },
        yes(c.marks),
        yes(c.banner),
        yes(c.notch),
        yes(c.updates),
        yes(c.clipboard),
        yes(c.lyrics),
        yes(c.recorder),
        yes(c.discord),
        c.discord_id,
        c.web_search
    );
    if let Some(pins) = &c.pins {
        s += "pins = custom\r\n";
        for p in pins {
            s += &format!("pin = {}|{}|{}|{}\r\n", p.key, p.open, p.name.replace('|', " "), p.exe);
        }
    }
    s
}

fn parse(s: &str) -> Config {
    let mut c = Config::default();
    for line in s.lines().map(str::trim).filter(|l| !l.starts_with(';')) {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim().to_owned();
        let on = matches!(v.as_str(), "yes" | "true" | "1" | "on");
        match k.trim() {
            "language" => c.lang = Lang::from_code(&v).unwrap_or_default(),
            "search_hotkey" => c.search_hotkey = v,
            "panel_hotkey" => c.panel_hotkey = v,
            "windows_key" => c.win_key = on,
            "bar" => c.bar = on,
            "bar_position" => c.bar_top = v == "top",
            "bar_mode" => {
                c.bar_mode = match v.as_str() {
                    "overlap" => BarMode::Overlap,
                    "hide" => BarMode::Hide,
                    _ => BarMode::Reserve,
                }
            }
            "marks" => c.marks = on,
            "banner" => c.banner = on,
            "notch" => c.notch = on,
            "clipboard" => c.clipboard = on,
            "lyrics" => c.lyrics = on,
            "recorder" => c.recorder = on,
            "discord" => c.discord = on,
            "discord_id" if crate::discord::is_id(&v) => c.discord_id = v,
            "updates" => c.updates = on,
            // Only real web addresses: this string is handed to the shell.
            "web_search" if v.starts_with("https://") || v.starts_with("http://") => c.web_search = v,
            "pins" => {
                c.pins.get_or_insert_default();
            }
            "pin" => {
                let mut p = v.splitn(4, '|');
                if let (Some(key), Some(open), Some(name)) = (p.next(), p.next(), p.next()) {
                    c.pins.get_or_insert_default().push(Pin {
                        key: key.into(),
                        open: open.into(),
                        name: name.into(),
                        exe: p.next().unwrap_or("").into(),
                    });
                }
            }
            _ => {}
        }
    }
    c
}

/// "ctrl+alt+space" -> (modifier bits, virtual key)
pub fn hotkey(s: &str) -> Option<(u32, u32)> {
    any_key(s).filter(|k| k.0 != 0)
}

/// Like [`hotkey`], but f1 to f12 may stand alone.
pub fn any_key(s: &str) -> Option<(u32, u32)> {
    let (mut mods, mut key) = (0, None);
    for part in s.to_lowercase().split('+').map(str::trim) {
        match part {
            "alt" => mods |= 1,
            "ctrl" => mods |= 2,
            "shift" => mods |= 4,
            "win" => mods |= 8,
            "space" => key = Some(0x20),
            p if p.len() == 1 && p.as_bytes()[0].is_ascii_alphanumeric() => key = Some(p.as_bytes()[0].to_ascii_uppercase() as u32),
            p => {
                let n: u32 = p.strip_prefix('f')?.parse().ok()?;
                key = (1..=12).contains(&n).then_some(0x6F + n);
            }
        }
    }
    key.filter(|k| mods != 0 || (0x70..=0x7B).contains(k)).map(|k| (mods, k))
}

/// The opposite of [`hotkey`]; `None` for keys that make no good shortcut.
pub fn hotkey_name(mods: u32, vk: u32) -> Option<String> {
    let key = match vk {
        0x20 => "space".to_owned(),
        0x30..=0x39 | 0x41..=0x5A => char::from(vk as u8).to_ascii_lowercase().to_string(),
        0x70..=0x7B => format!("f{}", vk - 0x6F),
        _ => return None,
    };
    // Shift alone would swallow ordinary capital letters.
    if mods & !4 == 0 {
        return None;
    }
    Some(join(mods, &key))
}

/// Like [`hotkey_name`], but f1 to f12 may stand alone.
pub fn any_key_name(mods: u32, vk: u32) -> Option<String> {
    if (0x70..=0x7B).contains(&vk) { Some(join(mods, &format!("f{}", vk - 0x6F))) } else { hotkey_name(mods, vk) }
}

fn join(mods: u32, key: &str) -> String {
    let names = [(8, "win"), (2, "ctrl"), (1, "alt"), (4, "shift")];
    let mut s: String = names.iter().filter(|n| mods & n.0 != 0).map(|n| format!("{}+", n.1)).collect();
    s += key;
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hotkeys() {
        assert_eq!(hotkey("Alt+Space"), Some((1, 0x20)));
        assert_eq!(hotkey("ctrl + shift + F12"), Some((6, 0x7B)));
        assert_eq!(hotkey("a"), None);
        assert_eq!(hotkey("ctrl+nonsense"), None);
        assert_eq!((hotkey("f9"), any_key("f9"), any_key("q")), (None, Some((0, 0x78)), None));
        assert_eq!((hotkey_name(0, 0x78), any_key_name(0, 0x78).as_deref()), (None, Some("f9")));
        assert_eq!((any_key_name(0, 0x51), any_key_name(2, 0x51).as_deref()), (None, Some("ctrl+q")));
        assert_eq!(hotkey_name(3, 0x4B).as_deref(), Some("ctrl+alt+k"));
        assert_eq!(hotkey_name(4, 0x4B), None);
        assert_eq!(hotkey(&hotkey_name(9, 0x7B).unwrap()), Some((9, 0x7B)));
    }
    #[test]
    fn web_search_must_be_a_web_address() {
        assert_eq!(parse("web_search = C:\\evil.exe").web_search, Config::default().web_search);
        assert_eq!(parse("web_search = https://x.org/?q=").web_search, "https://x.org/?q=");
    }
    #[test]
    fn settings_survive_a_restart() {
        let pin = Pin { key: "Brave".into(), open: r"C:\a=b\brave.exe".into(), name: "Brave".into(), exe: "x".into() };
        let c = Config {
            lang: Lang::Es,
            win_key: true,
            bar: true,
            bar_top: true,
            bar_mode: BarMode::Hide,
            banner: true,
            notch: true,
            recorder: true,
            discord: true,
            discord_id: "192741864418312192".into(),
            pins: Some(vec![pin]),
            ..Default::default()
        };
        assert_eq!(parse(&render(&c)), c);
        let none = Config { pins: Some(vec![]), ..Default::default() };
        assert_eq!(parse(&render(&none)), none);
        assert_eq!(parse("discord_id = 12 34\nbanner = yes"), Config { banner: true, ..Default::default() });
        assert_eq!(parse(&render(&Config::default())), Config::default());
    }
}
