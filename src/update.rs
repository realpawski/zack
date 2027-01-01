//! Looks for a newer version once an hour, and installs it when the user says so.
//!
//! The question goes to GitHub's public release page and carries nothing but the program name.
//! Everything travels over HTTPS and the download must match the checksum of its release.

use crate::config;
use crate::engine::Notify;
use crate::http::get;
use std::io::{Error, ErrorKind, Result};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

/// Set at build time only, to try updates against a server of your own.
const RELEASES: &str = match option_env!("ZACK_RELEASES") {
    Some(s) => s,
    None => "https://github.com/realpawski/zack/releases",
};
const SETUP: &str = "ZackSetup.exe";
const DAY: u64 = 24 * 60 * 60;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Version(u32, u32, u32);

impl Version {
    pub fn own() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version(0, 0, 0))
    }
    /// Accepts "1.2.3" and "v1.2.3" and nothing else, so no other text ever ends up in an address.
    pub fn parse(s: &str) -> Option<Version> {
        let mut p =
            s.strip_prefix('v').unwrap_or(s).split('.').map(|n| n.parse::<u32>().ok().filter(|_| n.bytes().all(|b| b.is_ascii_digit())));
        let v = Version(p.next()??, p.next()??, p.next()??);
        p.next().is_none().then_some(v)
    }
    /// The page that says what is new.
    pub fn page(self) -> String {
        format!("{RELEASES}/tag/v{self}")
    }
}
impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

// ---- when to look ----

/// How often to look while Zack is running.
pub const EVERY: Duration = Duration::from_secs(match option_env!("ZACK_RELEASES") {
    Some(_) => 12,
    None => 60 * 60,
});
/// How soon to try again when the message would have been in the way.
pub const SOON: Duration = Duration::from_secs(match option_env!("ZACK_RELEASES") {
    Some(_) => 3,
    None => 60,
});

/// The version that the user does not want to hear about for now, and until when.
fn note() -> PathBuf {
    config::data_dir().join("skipped-update")
}
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
/// Remembers that the message about this version was closed. It comes back a day later; a newer version does at once.
pub fn skip(v: Version) {
    let _ = std::fs::create_dir_all(config::data_dir());
    let _ = std::fs::write(note(), format!("{v} {}", now() + DAY));
}
pub fn forget_skipped() {
    let _ = std::fs::remove_file(note());
}
fn skipped(v: Version) -> bool {
    std::fs::read_to_string(note()).is_ok_and(|s| covers(&s, v, now()))
}
/// A time more than a day ahead comes from a wrong clock and does not count.
fn covers(note: &str, v: Version, now: u64) -> bool {
    let Some((old, until)) = note.trim().split_once(' ') else { return false };
    let until = until.parse().unwrap_or(0);
    Version::parse(old).is_some_and(|old| v <= old) && now < until && until <= now + DAY
}

/// Asks in the background and sends `msg` when there is something newer.
pub fn look(found: Arc<Mutex<Option<Version>>>, notify: Notify, msg: u32) {
    std::thread::spawn(move || {
        // Right after the start or after a sleep there may be no network yet.
        let mut answer = latest();
        for _ in 0..4 {
            if answer.is_ok() {
                break;
            }
            std::thread::sleep(SOON);
            answer = latest();
        }
        if let Some(v) = answer.ok().flatten().filter(|v| *v > Version::own() && !skipped(*v)) {
            *found.lock().unwrap() = Some(v);
            notify.send(msg);
        }
    });
}

/// The address of the latest release leads on to one that ends in its version.
fn latest() -> Result<Option<Version>> {
    let r = get(&format!("{RELEASES}/latest"), false, 1 << 20, &mut |_| ())?;
    Ok(r.location.rsplit_once("/tag/").and_then(|(_, tag)| Version::parse(tag.trim_end_matches('/'))))
}

// ---- installing ----

pub fn folder() -> PathBuf {
    config::data_dir().join("update")
}

/// Downloads and checks the new version and starts it; it then replaces the running one.
pub fn install(v: Version, progress: &mut dyn FnMut(f32)) -> Result<()> {
    let from = format!("{RELEASES}/download/v{v}");
    let sums = get(&format!("{from}/SHA256SUMS.txt"), true, 1 << 16, &mut |_| ())?.body;
    let wanted = checksum(&String::from_utf8_lossy(&sums)).ok_or_else(|| Error::other("SHA256SUMS.txt"))?;
    let exe = get(&format!("{from}/{SETUP}"), true, 64 << 20, progress)?.body;
    if sha256(&exe) != wanted {
        return Err(Error::new(ErrorKind::InvalidData, "SHA-256"));
    }
    let dir = folder();
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(SETUP);
    std::fs::write(&file, exe)?;
    std::process::Command::new(file).args(["--install", "--silent", "--updated"]).current_dir(std::env::temp_dir()).spawn()?;
    Ok(())
}

fn checksum(list: &str) -> Option<String> {
    let line = list.lines().find(|l| l.split_whitespace().nth(1).is_some_and(|n| n.trim_start_matches('*') == SETUP))?;
    let sum = line.split_whitespace().next()?.to_lowercase();
    (sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit())).then_some(sum)
}

fn sha256(data: &[u8]) -> String {
    let mut out = [0u8; 32];
    // SAFETY: both buffers are passed with their length. An all-zero result matches nothing.
    unsafe {
        let _ = BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out);
    }
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// Removes the installer of the last update.
pub fn clean_up() {
    let _ = std::fs::remove_file(config::data_dir().join("next-update-check")); // up to version 0.5.0
    let _ = std::fs::remove_file(folder().join(SETUP));
    let _ = std::fs::remove_dir(folder());
}

/// Long enough after the start that nothing else is waiting for the disk or the network.
pub const FIRST_LOOK: Duration = Duration::from_secs(20);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions() {
        let v = |s| Version::parse(s);
        assert!(v("v0.10.0") > v("v0.9.9") && v("1.0.0") > v("0.99.99"));
        assert_eq!(v("v1.2.3").unwrap().to_string(), "1.2.3");
        for bad in ["", "v1", "1.2", "1.2.3.4", "1.2.3-beta", "1.2.+3", "1.2.3/../x"] {
            assert_eq!(v(bad), None, "{bad}");
        }
    }
    #[test]
    fn a_closed_message_stays_away_for_a_day() {
        let v = |s| Version::parse(s).unwrap();
        let note = format!("0.6.0 {}", 1000 + DAY);
        assert!(covers(&note, v("0.6.0"), 1000) && covers(&note, v("0.6.0"), 999 + DAY));
        assert!(!covers(&note, v("0.6.0"), 1000 + DAY), "the day is over");
        assert!(!covers(&note, v("0.6.1"), 1000), "a newer version is news");
        assert!(!covers(&note, v("0.6.0"), 5), "the clock was wrong");
        assert!(!covers("", v("0.6.0"), 5) && !covers("0.6.0 x", v("0.6.0"), 5));
    }
    #[test]
    fn checksums() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let sum = "AB".repeat(32);
        assert_eq!(checksum(&format!("{}  other.exe\r\n{sum}  ZackSetup.exe\r\n", "0".repeat(64))), Some(sum.to_lowercase()));
        assert_eq!(checksum("abc  ZackSetup.exe"), None);
    }
}
