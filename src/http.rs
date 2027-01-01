//! A very small HTTP client on top of the one in Windows.

use std::io::{Error, ErrorKind, Result};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{PCWSTR, w};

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

pub struct Response {
    pub status: u32,
    /// Where a redirect leads.
    pub location: String,
    pub body: Vec<u8>,
}

/// Anything but an answer that helps is an error.
pub fn get(url: &str, follow: bool, limit: usize, progress: &mut dyn FnMut(f32)) -> Result<Response> {
    let r = ask(url, None, follow, limit, progress)?;
    if (200..400).contains(&r.status) { Ok(r) } else { Err(Error::other(format!("HTTP {}", r.status))) }
}

/// Sends the fields of a form. The server may explain in its answer why it refuses.
pub fn post(url: &str, form: &str) -> Result<Response> {
    ask(url, Some(form), false, 1 << 20, &mut |_| ())
}

fn ask(url: &str, form: Option<&str>, follow: bool, limit: usize, progress: &mut dyn FnMut(f32)) -> Result<Response> {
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
            if form.is_some() { w!("POST") } else { w!("GET") },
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
        match form {
            None => WinHttpSendRequest(r.0, None, None, 0, 0, 0)?,
            Some(f) => {
                let kind: Vec<u16> = "Content-Type: application/x-www-form-urlencoded".encode_utf16().collect();
                WinHttpSendRequest(r.0, Some(&kind), Some(f.as_ptr() as *const _), f.len() as u32, f.len() as u32, 0)?;
            }
        }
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
        Ok(Response { status, location, body })
    }
}
