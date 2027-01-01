//! Remembers what was copied last. Everything stays in memory and is gone when Zack ends.
//!
//! What password managers mark as secret is left out. A thread of its own does the work,
//! because the clipboard makes its readers wait for the program that filled it.

use super::shell::{dropped_files, init_com};
use crate::engine::{Image, MSG_NEWS, Notify};
use crate::text::wide;
use crate::ui::gfx::{decode, encode_png};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Shell::{HDROP, SHCreateMemStream};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

/// Entries to keep, and how much memory they may take together.
const KEEP: usize = 30;
const ROOM: usize = 24 << 20;
/// Larger pieces are not worth keeping.
const MAX_TEXT: usize = 1 << 20;
const MAX_PICTURE: usize = 160 << 20;

#[derive(Clone)]
pub enum Content {
    Text(String),
    Files(Vec<String>),
    Picture { png: Arc<Vec<u8>>, width: u32, height: u32, small: Arc<Image> },
}

impl Content {
    fn size(&self) -> usize {
        match self {
            Content::Text(t) => t.len(),
            Content::Files(f) => f.iter().map(String::len).sum(),
            Content::Picture { png, small, .. } => png.len() + small.pixels.len(),
        }
    }
    fn same(&self, o: &Content) -> bool {
        match (self, o) {
            (Content::Text(a), Content::Text(b)) => a == b,
            (Content::Files(a), Content::Files(b)) => a == b,
            (Content::Picture { png: a, .. }, Content::Picture { png: b, .. }) => a == b,
            _ => false,
        }
    }
}

#[derive(Clone)]
pub struct Clip {
    pub id: u64,
    pub content: Content,
    pub when: Instant,
}

type Clips = Arc<Mutex<Vec<Clip>>>;

pub struct Clipboard {
    clips: Clips,
    hwnd: isize,
}

const MSG_PUT: u32 = WM_APP + 1;

impl Clipboard {
    pub fn start(notify: Notify) -> Clipboard {
        let clips = Clips::default();
        let (tell, ready) = channel();
        let c = clips.clone();
        std::thread::spawn(move || listen(c, notify, tell));
        Clipboard { clips, hwnd: ready.recv().unwrap_or(0) }
    }
    /// Without the thread, for screenshots.
    pub fn demo(list: Vec<Content>) -> Clipboard {
        let clips = Clips::default();
        list.into_iter().rev().for_each(|c| add(&clips, c));
        Clipboard { clips, hwnd: 0 }
    }
    /// The latest first.
    pub fn list(&self) -> Vec<Clip> {
        self.clips.lock().unwrap().clone()
    }
    /// Copies an entry again.
    pub fn copy(&self, id: u64) {
        // SAFETY: posting to a window that is gone simply fails.
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), MSG_PUT, WPARAM(id as usize), LPARAM(0));
        }
    }
    pub fn remove(&self, id: u64) {
        self.clips.lock().unwrap().retain(|c| c.id != id);
    }
    pub fn clear(&self) {
        self.clips.lock().unwrap().clear();
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: as above; a window handle of zero would mean our own thread queue.
        unsafe {
            if self.hwnd != 0 {
                let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

static NEXT: AtomicU64 = AtomicU64::new(1);

fn add(clips: &Mutex<Vec<Clip>>, content: Content) {
    let mut c = clips.lock().unwrap();
    c.retain(|o| !o.content.same(&content));
    let id = NEXT.fetch_add(1, Relaxed);
    c.insert(0, Clip { id, content, when: Instant::now() });
    let mut room = ROOM;
    let mut keep = 0;
    while let Some(left) = c.get(keep).filter(|_| keep < KEEP).and_then(|o| room.checked_sub(o.content.size())) {
        (room, keep) = (left, keep + 1);
    }
    c.truncate(keep);
}

// ---- the thread ----

thread_local! {
    static HERE: RefCell<Option<(Clips, Notify)>> = const { RefCell::new(None) };
}

fn listen(clips: Clips, notify: Notify, tell: Sender<isize>) {
    init_com();
    HERE.with(|h| *h.borrow_mut() = Some((clips, notify)));
    // SAFETY: a window that only receives messages, used on this thread alone.
    unsafe {
        let module: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("ZackClipboard");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(on_message), hInstance: module, lpszClassName: class, ..Default::default() });
        let none = Default::default();
        let Ok(h) = CreateWindowExW(none, class, PCWSTR::null(), WS_POPUP, 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(module), None) else {
            return;
        };
        let _ = AddClipboardFormatListener(h);
        let _ = tell.send(h.0 as isize);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            DispatchMessageW(&m);
        }
    }
}

extern "system" fn on_message(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let here = || HERE.with(|h| h.borrow().clone());
    match msg {
        WM_CLIPBOARDUPDATE => {
            if let (Some(c), Some((clips, notify))) = (read(h), here()) {
                add(&clips, c);
                notify.send(MSG_NEWS);
            }
        }
        MSG_PUT => {
            let found = here().and_then(|(c, _)| c.lock().unwrap().iter().find(|c| c.id == w.0 as u64).map(|c| c.content.clone()));
            if let Some(c) = found {
                write(h, &c);
            }
        }
        // SAFETY: standard end of a window and its thread.
        WM_DESTROY => unsafe {
            let _ = RemoveClipboardFormatListener(h);
            PostQuitMessage(0);
        },
        // SAFETY: passes on what Windows sent.
        _ => return unsafe { DefWindowProcW(h, msg, w, l) },
    }
    LRESULT(0)
}

struct Opened;
impl Opened {
    /// Other programs may be using the clipboard for a moment.
    fn new(h: HWND) -> Option<Opened> {
        for _ in 0..12 {
            // SAFETY: closed again by `drop`.
            if unsafe { OpenClipboard(Some(h)) }.is_ok() {
                return Some(Opened);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        None
    }
    fn has(&self, format: u32) -> bool {
        // SAFETY: plain query.
        unsafe { IsClipboardFormatAvailable(format) }.is_ok()
    }
    fn bytes(&self, format: u32, max: usize) -> Option<Vec<u8>> {
        // SAFETY: the block belongs to the clipboard and is copied while it is locked.
        unsafe {
            let g = HGLOBAL(GetClipboardData(format).ok()?.0);
            let n = GlobalSize(g);
            if n == 0 || n > max {
                return None;
            }
            let p = GlobalLock(g) as *const u8;
            if p.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(p, n).to_vec();
            let _ = GlobalUnlock(g);
            Some(v)
        }
    }
    fn put(&self, format: u32, data: &[u8]) {
        // SAFETY: the block is sized for the data; Windows owns it once it is accepted.
        unsafe {
            let Ok(m) = GlobalAlloc(GMEM_MOVEABLE, data.len()) else { return };
            let p = GlobalLock(m) as *mut u8;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                let _ = GlobalUnlock(m);
                if SetClipboardData(format, Some(HANDLE(m.0))).is_ok() {
                    return;
                }
            }
            let _ = GlobalFree(Some(m));
        }
    }
}
impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: opened by us.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn format(name: PCWSTR) -> u32 {
    // SAFETY: constant string; the same name always gives the same number.
    unsafe { RegisterClipboardFormatW(name) }
}
fn png_format() -> u32 {
    format(w!("PNG"))
}

/// The marks that password managers and private windows use.
fn is_secret(c: &Opened) -> bool {
    let history = format(w!("CanIncludeInClipboardHistory"));
    c.has(format(w!("ExcludeClipboardContentFromMonitorProcessing")))
        || c.has(format(w!("Clipboard Viewer Ignore")))
        || (c.has(history) && c.bytes(history, 64).is_none_or(|b| b.iter().take(4).all(|b| *b == 0)))
}

fn read(h: HWND) -> Option<Content> {
    let c = Opened::new(h)?;
    if is_secret(&c) {
        return None;
    }
    if c.has(CF_HDROP) {
        // SAFETY: read while the clipboard is open.
        let files = unsafe { GetClipboardData(CF_HDROP) }.map(|h| dropped_files(HDROP(h.0))).unwrap_or_default();
        return (!files.is_empty()).then_some(Content::Files(files));
    }
    if c.has(CF_UNICODETEXT) {
        let units: Vec<u16> = c.bytes(CF_UNICODETEXT, MAX_TEXT)?.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        return (!text.trim().is_empty()).then_some(Content::Text(text));
    }
    let png = if c.has(png_format()) { c.bytes(png_format(), ROOM) } else { None };
    let dib = if png.is_none() && c.has(CF_DIB) { Some(c.bytes(CF_DIB, MAX_PICTURE)?) } else { None };
    drop(c); // the slow part needs nothing from the clipboard any more
    let png = match (png, dib) {
        (Some(p), _) => p,
        (None, Some(d)) => encode_png(&as_bmp(&d)?)?,
        _ => return None,
    };
    // SAFETY: the stream copies the bytes.
    let small = decode(&unsafe { SHCreateMemStream(Some(&png)) }?, 160)?;
    let (width, height) = png_size(&png)?;
    Some(Content::Picture { png: Arc::new(png), width, height, small: Arc::new(small) })
}

/// A picture on the clipboard is a BMP file without the first 14 bytes.
fn as_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |at: usize| Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?));
    let (head, bits, packed, used) = (u32_at(0)?, u32_at(12)? >> 16, u32_at(16)?, u32_at(32)?);
    let colors = if used > 0 {
        used.min(256)
    } else if bits <= 8 {
        1 << bits
    } else {
        0
    };
    let masks = if head == 40 && packed == 3 { 12 } else { 0 };
    let start = 14 + head.checked_add(masks + colors * 4)?;
    if head < 40 || start as usize - 14 > dib.len() {
        return None;
    }
    let mut v = b"BM".to_vec();
    v.extend((14 + dib.len() as u32).to_le_bytes());
    v.extend([0; 4]);
    v.extend(start.to_le_bytes());
    v.extend(dib);
    Some(v)
}

fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let at = |i: usize| Some(u32::from_be_bytes(png.get(i..i + 4)?.try_into().ok()?));
    Some((at(16)?, at(20)?))
}

/// Pixels the way every program understands them, on white where the picture is see-through.
fn as_dib(i: &Image) -> Vec<u8> {
    let mut v = Vec::with_capacity(40 + i.pixels.len());
    v.extend(40u32.to_le_bytes());
    v.extend(i.width.to_le_bytes());
    v.extend(i.height.to_le_bytes());
    v.extend([1, 0, 32, 0]);
    v.extend([0; 24]);
    for row in i.pixels.chunks_exact(i.width as usize * 4).rev() {
        v.extend(row.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2], 0].map(|c| c.saturating_add(255 - p[3]))));
    }
    v
}

fn write(h: HWND, content: &Content) {
    let picture = match content {
        // SAFETY: the stream copies the bytes.
        Content::Picture { png, .. } => unsafe { SHCreateMemStream(Some(png)) }.and_then(|s| decode(&s, u32::MAX)).map(|i| as_dib(&i)),
        _ => None,
    };
    let Some(c) = Opened::new(h) else { return };
    // SAFETY: the clipboard is open and becomes ours.
    if unsafe { EmptyClipboard() }.is_err() {
        return;
    }
    let bytes = |u: Vec<u16>| u.into_iter().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    match content {
        Content::Text(t) => c.put(CF_UNICODETEXT, &bytes(wide(t))),
        Content::Files(f) => {
            // DROPFILES: offset of the names, a point, two flags; the last one says UTF-16.
            let mut v: Vec<u8> = [20u32, 0, 0, 0, 1].into_iter().flat_map(u32::to_le_bytes).collect();
            v.extend(f.iter().flat_map(|f| bytes(wide(f))));
            v.extend([0; 2]);
            c.put(CF_HDROP, &v);
        }
        Content::Picture { png, .. } => {
            c.put(png_format(), png);
            if let Some(d) = picture {
                c.put(CF_DIB, &d);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn text(s: &str) -> Content {
        Content::Text(s.into())
    }
    fn texts(c: &Clipboard) -> Vec<String> {
        c.list().iter().map(|c| if let Content::Text(t) = &c.content { t.clone() } else { String::new() }).collect()
    }

    #[test]
    fn copying_twice_moves_to_the_top() {
        let c = Clipboard::demo(vec![text("a"), text("b"), text("c")]);
        assert_eq!(texts(&c), ["a", "b", "c"]);
        add(&c.clips, text("c"));
        assert_eq!(texts(&c), ["c", "a", "b"]);
        c.remove(c.list()[1].id);
        assert_eq!(texts(&c), ["c", "b"]);
        let mut ids: Vec<_> = c.list().iter().map(|c| c.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), 2);
    }
    #[test]
    fn stays_small() {
        let c = Clipboard::demo((0..99).map(|i| text(&i.to_string())).collect());
        assert_eq!(c.list().len(), KEEP);
        for i in 0..5 {
            add(&c.clips, text(&format!("{i}{}", "x".repeat(ROOM / 3))));
        }
        assert_eq!(c.list().len(), 2);
    }
    #[test]
    fn pictures_survive() {
        init_com();
        let px: Vec<u8> = (0..6 * 4u32).flat_map(|i| [(i * 9) as u8, 40, (i * 5) as u8, 255]).collect();
        let dib = as_dib(&Image { width: 6, height: 4, pixels: px.clone() });
        let png = encode_png(&as_bmp(&dib).unwrap()).unwrap();
        assert_eq!(png_size(&png), Some((6, 4)));
        let i = decode(&unsafe { SHCreateMemStream(Some(&png)) }.unwrap(), u32::MAX).unwrap();
        assert_eq!((i.width, i.height, i.pixels), (6, 4, px));
        assert!(as_bmp(&dib[..20]).is_none());
    }
}
