//! Opening files, icons, the app list and other odds and ends of the Windows shell.

use crate::engine::{Image, Target};
use crate::text::wide;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::{GetFileAttributesW, INVALID_FILE_ATTRIBUTES};
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, HICON, ICONINFO, SW_SHOWNORMAL};
use windows::core::{Interface, PCWSTR, PWSTR, w};

pub fn init_com() {
    // SAFETY: called once per background thread.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

/// For threads that have no windows and only wait for devices.
pub fn init_mta() {
    // SAFETY: as above.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// Hands memory we do not need right now back to Windows. The index stays in the file cache.
pub fn release_memory() {
    // SAFETY: (-1, -1) is the documented way to trim the own working set.
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

pub fn attributes(path: &str) -> Option<u32> {
    let p = wide(&long(path));
    // SAFETY: NUL-terminated string.
    let a = unsafe { GetFileAttributesW(PCWSTR(p.as_ptr())) };
    // "Access denied" still means the file is there.
    (a != INVALID_FILE_ATTRIBUTES).then_some(a).or_else(|| {
        let gone = matches!(unsafe { GetLastError() }, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND);
        (!gone).then_some(0)
    })
}

fn long(path: &str) -> String {
    if path.len() > 240 { format!("\\\\?\\{path}") } else { path.to_owned() }
}

pub fn open(t: &Target) {
    let file = match t {
        Target::App(id) => format!("shell:AppsFolder\\{id}"),
        Target::File(p) | Target::Web(p) => p.clone(),
        Target::Tool(_) => return,
    };
    let folder = match t {
        Target::File(p) => p.rsplit_once('\\').map(|x| wide(x.0)),
        _ => None,
    };
    let file = wide(&file);
    let dir = folder.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr()));
    // SAFETY: all strings are NUL-terminated and live until the call returns.
    unsafe {
        ShellExecuteW(None, PCWSTR::null(), PCWSTR(file.as_ptr()), PCWSTR::null(), dir, SW_SHOWNORMAL);
    }
}

pub fn show_in_folder(path: &str) {
    let p = wide(path);
    // SAFETY: the item list is freed after use.
    unsafe {
        let mut pidl = std::ptr::null_mut();
        if SHParseDisplayName(PCWSTR(p.as_ptr()), None, &mut pidl, 0, None).is_ok() {
            let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
            CoTaskMemFree(Some(pidl as *const _));
        }
    }
}

pub fn copy_text(hwnd: HWND, s: &str) {
    const CF_UNICODETEXT: u32 = 13;
    let s = wide(s);
    // SAFETY: the global block is sized for the text; ownership moves to the clipboard on success.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(m) = GlobalAlloc(GMEM_MOVEABLE, s.len() * 2) {
            let p = GlobalLock(m) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(s.as_ptr(), p, s.len());
                let _ = GlobalUnlock(m);
                let _ = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(m.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

pub fn paste_text(hwnd: HWND) -> Option<String> {
    // SAFETY: the clipboard text is NUL-terminated and bounded by the size of its block.
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let text = GetClipboardData(13).ok().and_then(|h| {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let all = std::slice::from_raw_parts(p, (GlobalSize(g) / 2).min(2000));
            let end = all.iter().position(|&c| c == 0).unwrap_or(all.len());
            let s = String::from_utf16_lossy(&all[..end]);
            let _ = GlobalUnlock(g);
            Some(s)
        });
        let _ = CloseClipboard();
        text
    }
}

unsafe fn take(p: PWSTR) -> String {
    // SAFETY: the shell returned a NUL-terminated string that we must free.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// Everything the start menu knows, as (name, id).
pub fn installed_apps() -> Vec<(String, String)> {
    let mut v = Vec::new();
    // SAFETY: plain COM calls on interfaces we own.
    unsafe {
        let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(w!("shell:AppsFolder"), None) else { return v };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return v };
        loop {
            let mut one = [None];
            if items.Next(&mut one, None).is_err() {
                break;
            }
            let Some(item) = one[0].take() else { break };
            if let (Ok(name), Ok(id)) = (item.GetDisplayName(SIGDN_NORMALDISPLAY), item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)) {
                v.push((take(name), take(id)));
            }
        }
    }
    v
}

/// Preview or icon, 96 pixels at most.
pub fn image(name: &str) -> Option<Image> {
    image_of(name, 96)
}

/// Preview or icon, `max` pixels at most.
pub fn image_of(name: &str, max: i32) -> Option<Image> {
    let n = wide(name);
    // SAFETY: the bitmap handle is ours and freed below.
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(n.as_ptr()), None).ok()?;
        let bmp = f.GetImage(SIZE { cx: max, cy: max }, SIIGBF_RESIZETOFIT).ok()?;
        let img = pixels(bmp);
        let _ = DeleteObject(bmp.into());
        img
    }
}

/// Pixels of an icon that belongs to someone else.
pub fn icon_pixels(icon: HICON) -> Option<Image> {
    let mut i = ICONINFO::default();
    // SAFETY: GetIconInfo hands us two bitmaps that we must delete.
    unsafe {
        GetIconInfo(icon, &mut i).ok()?;
        let img = if i.hbmColor.is_invalid() { None } else { pixels(i.hbmColor) };
        let _ = DeleteObject(i.hbmColor.into());
        let _ = DeleteObject(i.hbmMask.into());
        img
    }
}

/// Paths from a drag and drop or a copied selection of files.
pub fn dropped_files(d: HDROP) -> Vec<String> {
    // SAFETY: with no buffer the call returns the needed length.
    unsafe {
        let n = DragQueryFileW(d, u32::MAX, None);
        (0..n)
            .map(|i| {
                let mut b = vec![0u16; DragQueryFileW(d, i, None) as usize + 1];
                let len = DragQueryFileW(d, i, Some(&mut b)) as usize;
                String::from_utf16_lossy(&b[..len])
            })
            .collect()
    }
}

/// Files copied in Explorer.
pub fn paste_files(hwnd: HWND) -> Vec<String> {
    const CF_HDROP: u32 = 15;
    // SAFETY: the handle belongs to the clipboard and is only read while it is open.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return vec![];
        }
        let v = GetClipboardData(CF_HDROP).map(|h| dropped_files(HDROP(h.0))).unwrap_or_default();
        let _ = CloseClipboard();
        v
    }
}

pub fn downloads() -> std::path::PathBuf {
    // SAFETY: the returned string is freed by `take`.
    unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).map(|p| take(p).into()) }
        .unwrap_or_else(|_| std::env::temp_dir())
}

pub fn videos() -> std::path::PathBuf {
    // SAFETY: as above.
    unsafe { SHGetKnownFolderPath(&FOLDERID_Videos, KF_FLAG_DEFAULT, None).map(|p| take(p).into()) }
        .unwrap_or_else(|_| std::env::temp_dir())
}

unsafe fn pixels(bmp: HBITMAP) -> Option<Image> {
    // SAFETY: `pixels` is sized from the header we pass in.
    unsafe {
        let mut b = BITMAP::default();
        if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as *mut _)) == 0 {
            return None;
        }
        let (w, h) = (b.bmWidth, b.bmHeight.abs());
        if w <= 0 || h <= 0 || w > 2048 || h > 2048 {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let got = GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if got == 0 {
            return None;
        }
        // Photos come without alpha; make them opaque.
        if px.chunks_exact(4).all(|p| p[3] == 0) {
            px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        } else {
            px.chunks_exact_mut(4).for_each(|p| (0..3).for_each(|i| p[i] = p[i].min(p[3])));
        }
        Some(Image { width: w as u32, height: h as u32, pixels: px })
    }
}

/// Creates a shortcut file.
pub fn shortcut(link: &std::path::Path, exe: &std::path::Path, about: &str) -> windows::core::Result<()> {
    let (link, exe, about) = (wide(&link.to_string_lossy()), wide(&exe.to_string_lossy()), wide(about));
    // SAFETY: NUL-terminated strings.
    unsafe {
        let s: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        s.SetPath(PCWSTR(exe.as_ptr()))?;
        s.SetDescription(PCWSTR(about.as_ptr()))?;
        s.cast::<IPersistFile>()?.Save(PCWSTR(link.as_ptr()), true)
    }
}

/// Percent-encodes a search text for a web address.
pub fn url_encode(s: &str) -> String {
    s.bytes().fold(String::new(), |mut o, b| {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o += &format!("%{b:02X}");
        }
        o
    })
}
