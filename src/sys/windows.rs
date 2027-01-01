//! The windows other programs have open, and which app each one belongs to.

use super::notes::Note;
use crate::config::Pin;
use crate::text::wide;
use std::collections::HashMap;
use std::path::Path;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_FileDescription};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, PCWSTR, PWSTR};

#[derive(Clone, PartialEq, Debug)]
pub struct Window {
    pub hwnd: isize,
    pub title: String,
    /// App id if the program has one, otherwise the path of its file in lower case.
    pub key: String,
    pub exe: String,
}

pub fn handle(h: isize) -> HWND {
    HWND(h as *mut _)
}

pub fn class_of(h: HWND) -> String {
    let mut b = [0u16; 128];
    // SAFETY: the buffer length is passed along with the buffer.
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

fn cloaked(h: HWND) -> bool {
    let mut c = 0u32;
    // SAFETY: a DWORD is what this attribute returns.
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as *mut _, 4) }.is_ok() && c != 0
}

fn title(h: HWND) -> String {
    let mut b = [0u16; 256];
    // SAFETY: the buffer length is passed along with the buffer.
    let n = unsafe { GetWindowTextW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

/// The same choice Windows makes for its own taskbar.
fn belongs_in_bar(h: HWND) -> bool {
    // SAFETY: plain queries.
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        let forced = ex.contains(WS_EX_APPWINDOW);
        let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid());
        (forced || (!owned && !ex.contains(WS_EX_TOOLWINDOW) && !ex.contains(WS_EX_NOACTIVATE))) && !cloaked(h)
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

fn id_in(store: &IPropertyStore) -> Option<String> {
    // SAFETY: plain COM calls.
    unsafe {
        let v = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        Some(take(PropVariantToStringAlloc(&v).ok()?)).filter(|s| !s.is_empty())
    }
}

/// App id and program file of the process behind a window.
fn process_of(h: HWND) -> (Option<String>, String) {
    let mut pid = 0;
    // SAFETY: valid out pointer.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    process(pid)
}

fn process(pid: u32) -> (Option<String>, String) {
    // SAFETY: the process handle is closed again; buffers are passed with their length.
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return (None, String::new()) };
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let exe = match QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n) {
            Ok(()) => String::from_utf16_lossy(&b[..n as usize]),
            Err(_) => String::new(),
        };
        let mut n = b.len() as u32;
        let id = (GetApplicationUserModelId(p, &mut n, Some(PWSTR(b.as_mut_ptr()))) == ERROR_SUCCESS)
            .then(|| String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize]));
        let _ = CloseHandle(p);
        (id, exe)
    }
}

/// Remembers who a window belongs to, because asking takes a while.
#[derive(Default)]
pub struct Windows {
    known: HashMap<isize, (String, String)>,
}

impl Windows {
    pub fn list(&mut self) -> Vec<Window> {
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            // SAFETY: `l` is the vector below, alive during EnumWindows.
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
            true.into()
        }
        let mut all: Vec<HWND> = Vec::new();
        // SAFETY: the callback only pushes into `all`.
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
        }
        let mut known = HashMap::new();
        let mut out = Vec::new();
        for h in all.into_iter().filter(|h| belongs_in_bar(*h)) {
            let title = title(h);
            if title.is_empty() {
                continue;
            }
            let id = h.0 as isize;
            let (key, exe) = self.known.remove(&id).unwrap_or_else(|| identify(h));
            known.insert(id, (key.clone(), exe.clone()));
            if !key.is_empty() {
                out.push(Window { hwnd: id, title, key, exe });
            }
        }
        self.known = known;
        out
    }

    /// Some programs set their id only after their window appeared.
    pub fn forget(&mut self, hwnd: isize) {
        self.known.remove(&hwnd);
    }
}

fn identify(h: HWND) -> (String, String) {
    // SAFETY: plain COM call.
    let own = unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(h) }.ok().and_then(|s| id_in(&s));
    let (id, exe) = process_of(h);
    (own.or(id).unwrap_or_else(|| key_of(&exe)), exe)
}

const EXPLORER: &str = "Microsoft.Windows.Explorer";

/// Splits off the version folder that some programs change with every update:
/// "C:\Discord\app-1.2\Discord.exe" is the same app as "C:\Discord\app-1.3\Discord.exe".
fn without_version(exe: &str) -> Option<String> {
    let mut p: Vec<&str> = exe.split('\\').collect();
    let at = p.len().checked_sub(2)?;
    let digit = p[at].strip_prefix("app-")?.starts_with(|c: char| c.is_ascii_digit());
    digit.then(|| {
        p.remove(at);
        p.join("\\")
    })
}
fn key_of(exe: &str) -> String {
    let e = without_version(exe).unwrap_or_else(|| exe.to_owned()).to_lowercase();
    if e.ends_with(r"\windows\explorer.exe") { EXPLORER.into() } else { e }
}
/// The file to start: in the newest version folder if the app has such folders.
pub fn current(exe: &str) -> String {
    let p = Path::new(exe);
    let (Some(dir), Some(file), false) = (p.parent(), p.file_name(), p.exists()) else { return exe.to_owned() };
    let found = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|d| d.file_name().to_string_lossy().starts_with("app-"));
    let newest = found.map(|d| d.path().join(file)).filter(|f| f.exists()).max_by_key(|f| f.metadata().and_then(|m| m.modified()).ok());
    newest.map_or_else(|| exe.to_owned(), |f| f.to_string_lossy().into_owned())
}

/// "C:\…\brave.exe" -> the name its maker gave it, or "brave".
pub fn app_name(key: &str, exe: &str) -> String {
    let shell_name = |path: &str| {
        let p = wide(path);
        // SAFETY: NUL-terminated string; the result is freed by `take`.
        unsafe {
            let i: IShellItem = SHCreateItemFromParsingName(PCWSTR(p.as_ptr()), None).ok()?;
            i.GetDisplayName(SIGDN_NORMALDISPLAY).ok().map(|n| take(n))
        }
    };
    let name = shell_name(&format!("shell:AppsFolder\\{key}")).or_else(|| shell_name(exe)).unwrap_or_default();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    if name.is_empty() { key.to_owned() } else { name.to_owned() }
}

/// Key, name and icon of the app a process belongs to; all empty when Windows does not tell.
pub fn app_of(pid: u32) -> (String, String, String) {
    let (id, exe) = process(pid);
    let item = |path: &str| {
        let p = wide(path);
        // SAFETY: NUL-terminated string.
        unsafe { SHCreateItemFromParsingName::<_, _, IShellItem2>(PCWSTR(p.as_ptr()), None) }.ok()
    };
    if let Some(id) = id {
        let path = format!("shell:AppsFolder\\{id}");
        // SAFETY: the result is freed by `take`.
        if let Some(name) = item(&path).and_then(|i| unsafe { i.GetDisplayName(SIGDN_NORMALDISPLAY) }.ok().map(|n| unsafe { take(n) })) {
            return (id, name, path);
        }
    }
    // SAFETY: as above.
    let about = item(&exe).and_then(|i| unsafe { i.GetString(&PKEY_FileDescription) }.ok().map(|n| unsafe { take(n) }));
    let file = Path::new(&exe).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    (key_of(&exe), about.filter(|a| !a.trim().is_empty()).unwrap_or(file), exe)
}

/// How to start another window of the app.
pub fn launch_of(key: &str, exe: &str) -> String {
    let p = wide(&format!("shell:AppsFolder\\{key}"));
    // SAFETY: NUL-terminated string.
    let known = unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(p.as_ptr()), None) }.is_ok();
    if known && !key.contains('\\') { format!("app:{key}") } else { without_version(exe).unwrap_or_else(|| exe.to_owned()) }
}

/// Icon of an app: from the start menu, its file, or the window itself.
pub fn icon(key: &str, open: &str, hwnd: Option<isize>) -> Option<crate::engine::Image> {
    use super::shell::{icon_pixels, image};
    let named = match open.strip_prefix("app:") {
        Some(id) => image(&format!("shell:AppsFolder\\{id}")),
        None => None,
    };
    named
        .or_else(|| if key.contains('\\') { None } else { image(&format!("shell:AppsFolder\\{key}")) })
        .or_else(|| hwnd.and_then(|h| icon_pixels(window_icon(handle(h))?)))
        .or_else(|| if open.starts_with("app:") || open.is_empty() { None } else { image(&current(open)) })
}

fn window_icon(h: HWND) -> Option<HICON> {
    let mut r = 0usize;
    // SAFETY: queries with a timeout, so a hung program cannot block us. The icon stays theirs.
    unsafe {
        SendMessageTimeoutW(h, WM_GETICON, WPARAM(ICON_BIG as usize), LPARAM(0), SMTO_ABORTIFHUNG, 150, Some(&mut r));
        if r == 0 {
            r = GetClassLongPtrW(h, GCLP_HICON);
        }
    }
    (r != 0).then_some(HICON(r as *mut _))
}

/// An open window of the program that sent a notification.
pub fn window_of(n: &Note) -> Option<isize> {
    let all = Windows::default().list();
    let by_id = all.iter().find(|w| n.is_from(&w.key, ""));
    by_id.or_else(|| all.iter().find(|w| n.is_from(&w.key, &app_name(&w.key, &w.exe)))).map(|w| w.hwnd)
}

/// Brings a window to the front, the way a click on its taskbar button does.
pub fn activate(h: isize) {
    let h = handle(h);
    // SAFETY: plain calls; a window that is gone makes them fail.
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        let top = GetLastActivePopup(h);
        let to = if IsWindowVisible(top).as_bool() { top } else { h };
        if !SetForegroundWindow(to).as_bool() {
            SwitchToThisWindow(to, true);
        }
    }
}

pub fn minimize(h: isize) {
    // SAFETY: as above.
    unsafe {
        let _ = ShowWindowAsync(handle(h), SW_MINIMIZE);
    }
}

pub fn close(h: isize) {
    // SAFETY: the same request the X button sends; the program may still ask to save.
    unsafe {
        let _ = PostMessageW(Some(handle(h)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
    }
}

/// True when the window in front fills its whole monitor, like a game or a video.
pub fn fullscreen_monitor() -> Option<isize> {
    // SAFETY: plain queries with valid out pointers.
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() || matches!(class_of(h).as_str(), "Progman" | "WorkerW" | "ZackWindow" | "Shell_TrayWnd") {
            return None;
        }
        let m = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut r = RECT::default();
        if !GetMonitorInfoW(m, &mut i).as_bool() || GetWindowRect(h, &mut r).is_err() {
            return None;
        }
        let s = i.rcMonitor;
        let covers = r.left <= s.left && r.top <= s.top && r.right >= s.right && r.bottom >= s.bottom;
        // A maximised window covers the monitor as well when no space is reserved for a bar.
        let framed = GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0;
        (covers && !(IsZoomed(h).as_bool() && framed) && !cloaked(h)).then_some(m.0 as isize)
    }
}

/// The apps pinned to the Windows taskbar, to start with something familiar.
pub fn windows_pins() -> Vec<Pin> {
    let Some(base) = std::env::var_os("APPDATA") else { return vec![] };
    let dir = Path::new(&base).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let mut files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.retain(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")));
    files.sort_by_key(|p| p.metadata().and_then(|m| m.created()).ok());
    let mut pins: Vec<Pin> = Vec::new();
    for f in files {
        let Some((id, exe)) = read_link(&f) else { continue };
        let name = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        // The File Explorer link has no file behind it.
        let exe_key = if exe.is_empty() { EXPLORER.into() } else { key_of(&exe) };
        let pin = match id {
            Some(id) => Pin { open: launch_of(&id, &f.to_string_lossy()), key: id, name, exe: exe_key },
            None if exe_key == EXPLORER => Pin { open: format!("app:{EXPLORER}"), key: exe_key.clone(), name, exe: exe_key },
            None => Pin { open: launch_of(&exe_key, &exe), key: exe_key.clone(), name, exe: exe_key },
        };
        if !pins.iter().any(|p| p.key == pin.key) {
            pins.push(pin);
        }
    }
    pins
}

fn read_link(file: &Path) -> Option<(Option<String>, String)> {
    let f = wide(&file.to_string_lossy());
    // SAFETY: plain COM calls; the buffer is passed with its length.
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(PCWSTR(f.as_ptr()), STGM_READ).ok()?;
        let mut b = [0u16; 1024];
        let _ = l.GetPath(&mut b, std::ptr::null_mut(), 0);
        let end = b.iter().position(|&c| c == 0).unwrap_or(0);
        let id = l.cast::<IPropertyStore>().ok().and_then(|s| id_in(&s));
        let mut exe = String::from_utf16_lossy(&b[..end]);
        // "Update.exe --processStart Discord.exe" stands for Discord.exe next to it.
        let mut a = [0u16; 1024];
        if l.GetArguments(&mut a).is_ok() {
            let args = String::from_utf16_lossy(&a[..a.iter().position(|&c| c == 0).unwrap_or(0)]);
            let started =
                args.split_once("--processStart").and_then(|x| x.1.split_whitespace().next().map(|f| f.trim_matches('"').to_owned()));
            if let (Some(file), Some((dir, _))) = (started, exe.rsplit_once('\\')) {
                exe = format!(r"{dir}\{file}");
            }
        }
        Some((id, exe))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn updates_do_not_make_a_new_app() {
        assert_eq!(key_of(r"C:\U\Discord\app-1.0.9\Discord.exe"), r"c:\u\discord\discord.exe");
        assert_eq!(key_of(r"C:\apps\app-store\x.exe"), r"c:\apps\app-store\x.exe");
        assert_eq!(key_of(r"C:\Windows\explorer.exe"), EXPLORER);
        assert_eq!(key_of(""), "");
    }
}
