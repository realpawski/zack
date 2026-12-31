//! Looks for a newer version once a day, and installs it when the user says so.
//!
//! The question goes to GitHub's public release page and carries nothing but the program name.
//! Everything travels over HTTPS and the download must match the checksum of its release.

use crate::config;
use crate::engine::Notify;
use std::io::{Error, ErrorKind, Result};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::{PCWSTR, w};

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

fn note() -> PathBuf {
    config::data_dir().join("next-update-check")
}
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
/// A note far in the future comes from a wrong clock and does not count.
pub fn is_due() -> bool {
    let next = std::fs::read_to_string(note()).ok().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0);
    now() >= next || next > now() + 30 * DAY
}
pub fn ask_again_in(days: u64) {
    let _ = std::fs::create_dir_all(config::data_dir());
    let _ = std::fs::write(note(), (now() + days * DAY).to_string());
}

/// Asks in the background and sends `msg` when there is something newer.
pub fn look(found: Arc<Mutex<Option<Version>>>, notify: Notify, msg: u32) {
    ask_again_in(1);
    std::thread::spawn(move || {
        if let Some(v) = latest().ok().flatten().filter(|v| *v > Version::own()) {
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

// ---- a very small HTTP client on top of the one in Windows ----

struct Handle(*mut std::ffi::c_void);
impl Handle {
    fn new(h: *mut std::ffi::c_void) -> Result<Handle> {
        if h.is_null() { Err(Error::last_os_error()) } else { Ok(Handle(h)) }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: opened by us, closed once.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

struct Response {
    location: String,
    body: Vec<u8>,
}

fn get(url: &str, follow: bool, limit: usize, progress: &mut dyn FnMut(f32)) -> Result<Response> {
    let bad = || Error::new(ErrorKind::InvalidInput, "address");
    let (scheme, rest) = url.split_once("://").ok_or_else(bad)?;
    let (host, path) = rest.split_once('/').ok_or_else(bad)?;
    let secure = scheme == "https";
    let (host, port) = match host.split_once(':') {
        Some((h, p)) => (h, p.parse().map_err(|_| bad())?),
        None => (host, if secure { 443 } else { 80 }),
    };
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (host, path) = (wide(host), wide(&format!("/{path}")));
    // SAFETY: all strings are NUL-terminated and outlive the calls; buffers are passed with their length.
    unsafe {
        let s = Handle::new(WinHttpOpen(w!("Zack"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 20_000, 20_000)?;
        let c = Handle::new(WinHttpConnect(s.0, PCWSTR(host.as_ptr()), port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { Default::default() };
        let r = Handle::new(WinHttpOpenRequest(
            c.0,
            w!("GET"),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ))?;
        if !follow {
            let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_le_bytes();
            WinHttpSetOption(Some(r.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&never))?;
        }
        WinHttpSendRequest(r.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut())?;
        let number = |what: u32| {
            let (mut v, mut n) = (0u32, 4u32);
            let ok = WinHttpQueryHeaders(
                r.0,
                what | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut v as *mut u32 as *mut _),
                &mut n,
                std::ptr::null_mut(),
            );
            ok.is_ok().then_some(v)
        };
        let status = number(WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        if !(200..400).contains(&status) {
            return Err(Error::other(format!("HTTP {status}")));
        }
        let mut b = [0u16; 1024];
        let mut n = size_of_val(&b) as u32;
        let ok =
            WinHttpQueryHeaders(r.0, WINHTTP_QUERY_LOCATION, PCWSTR::null(), Some(b.as_mut_ptr() as *mut _), &mut n, std::ptr::null_mut());
        let location = if ok.is_ok() { String::from_utf16_lossy(&b[..n as usize / 2]) } else { String::new() };

        let total = number(WINHTTP_QUERY_CONTENT_LENGTH);
        let mut body = Vec::new();
        let mut part = vec![0u8; 64 * 1024];
        loop {
            let mut n = 0;
            WinHttpReadData(r.0, part.as_mut_ptr() as *mut _, part.len() as u32, &mut n)?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&part[..n as usize]);
            if body.len() > limit {
                return Err(Error::other("too large"));
            }
            progress(total.map_or(0.0, |t| body.len() as f32 / t.max(1) as f32));
        }
        if total.is_some_and(|t| t as usize != body.len()) {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        Ok(Response { location, body })
    }
}

/// Removes the installer of the last update.
pub fn clean_up() {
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
    fn checksums() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let sum = "AB".repeat(32);
        assert_eq!(checksum(&format!("{}  other.exe\r\n{sum}  ZackSetup.exe\r\n", "0".repeat(64))), Some(sum.to_lowercase()));
        assert_eq!(checksum("abc  ZackSetup.exe"), None);
    }
}
