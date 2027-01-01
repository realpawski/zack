//! Puts the Windows taskbar away while Zack's own bar is in use, and always brings it back.
//!
//! Nothing is patched: the taskbar is told to hide itself (so its space becomes free) and its
//! windows are made invisible. A second, tiny copy of Zack waits for the first one to end. If that
//! happens without a proper goodbye (a crash, or the Task Manager), it restores the taskbar.

use super::windows::class_of;
use crate::config;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

/// While true the taskbar goes away again as soon as Windows shows it.
static HIDDEN: AtomicBool = AtomicBool::new(false);
/// True while the taskbar is out but see-through.
static GHOST: AtomicBool = AtomicBool::new(false);

fn marker() -> PathBuf {
    config::data_dir().join("taskbar")
}

/// The main taskbar and the ones on other monitors.
fn bars() -> Vec<HWND> {
    let mut v = Vec::new();
    // SAFETY: plain window lookups.
    unsafe {
        for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
            let mut last = None;
            while let Ok(h) = FindWindowExW(None, last, class, PCWSTR::null()) {
                v.push(h);
                last = Some(h);
            }
        }
    }
    v
}

fn data() -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: bars().first().copied().unwrap_or_default(), ..Default::default() }
}
fn state() -> u32 {
    // SAFETY: valid structure.
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data()) as u32 }
}
fn set_state(s: u32) {
    let mut d = data();
    d.lParam = LPARAM(s as isize);
    // SAFETY: valid structure.
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut d) };
}

fn show_all(cmd: SHOW_WINDOW_CMD) {
    for h in bars() {
        // SAFETY: asynchronous, so a busy Explorer cannot block us.
        unsafe {
            let _ = ShowWindowAsync(h, cmd);
        }
    }
}

unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == 0 && HIDDEN.load(Relaxed) && matches!(class_of(h).as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
        // SAFETY: as in `show_all`.
        unsafe {
            let _ = ShowWindowAsync(h, SW_HIDE);
        }
    }
    if object == 0 {
        super::tray::place(h);
    }
}

/// Lets the main taskbar out without anyone seeing it.
pub fn ghost() {
    let Some(&h) = bars().first() else { return };
    GHOST.store(true, Relaxed);
    HIDDEN.store(false, Relaxed);
    // SAFETY: plain calls for a window of Explorer; `solid` undoes them.
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
        if style & WS_EX_LAYERED.0 as isize == 0 {
            SetWindowLongPtrW(h, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA);
        }
        let _ = ShowWindowAsync(h, SW_SHOWNA);
    }
}
pub fn ghost_ends() {
    if GHOST.swap(false, Relaxed) {
        HIDDEN.store(true, Relaxed);
        show_all(SW_HIDE);
    }
}
/// Makes a see-through taskbar visible again. Also cleans up after a copy of Zack that was killed.
fn solid() {
    GHOST.store(false, Relaxed);
    for h in bars() {
        let (mut alpha, mut how) = (255, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
        // SAFETY: as in `ghost`; nobody but us makes it completely invisible.
        unsafe {
            if GetLayeredWindowAttributes(h, None, Some(&mut alpha), Some(&mut how)).is_ok() && how.contains(LWA_ALPHA) && alpha == 0 {
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
                SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) & !(WS_EX_LAYERED.0 as isize));
            }
        }
    }
}

/// Hides the taskbar for as long as this value lives. Belongs to a thread with a message loop.
pub struct Away {
    hook: HWINEVENTHOOK,
}

impl Away {
    /// Hides nothing; for screenshots.
    pub fn nothing() -> Away {
        Away { hook: Default::default() }
    }

    #[allow(clippy::new_without_default)] // it does something to the desktop
    pub fn new() -> Away {
        let pid = std::process::id();
        // A marker left behind by a copy that never got to clean up holds the user's real value.
        let old = read_marker().map_or_else(state, |m| m.1);
        let _ = std::fs::create_dir_all(config::data_dir());
        let _ = std::fs::write(marker(), format!("{pid} {old}"));
        // One guard is enough, however often the bar is switched on.
        static GUARDED: AtomicBool = AtomicBool::new(false);
        if let (false, Ok(exe)) = (GUARDED.swap(true, Relaxed), std::env::current_exe()) {
            let _ = std::process::Command::new(exe).args(["--guard", &pid.to_string()]).spawn();
        }
        HIDDEN.store(true, Relaxed);
        set_state(ABS_AUTOHIDE);
        show_all(SW_HIDE);
        Away { hook: Away::watch() }
    }

    fn watch() -> HWINEVENTHOOK {
        // SAFETY: the callback is a plain function; the hook is removed in `drop`.
        unsafe {
            let mut explorer = 0;
            if let Some(h) = bars().first() {
                GetWindowThreadProcessId(*h, Some(&mut explorer));
            }
            SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), explorer, 0, WINEVENT_OUTOFCONTEXT)
        }
    }

    /// Explorer was restarted and has made itself a new taskbar.
    pub fn renew(&mut self) {
        // SAFETY: our own hook.
        unsafe {
            let _ = UnhookWinEvent(self.hook);
        }
        self.hook = Away::watch();
        set_state(ABS_AUTOHIDE);
        self.hide_again();
    }

    /// Shows the Windows taskbar for a moment, with the focus on its icons.
    pub fn peek(&self) {
        HIDDEN.store(false, Relaxed);
        solid();
        show_all(SW_SHOWNA);
        press(&[VK_LWIN, VK_B]);
    }
    pub fn peeking(&self) -> bool {
        !HIDDEN.load(Relaxed) && !GHOST.load(Relaxed)
    }
    pub fn hide_again(&self) {
        HIDDEN.store(true, Relaxed);
        show_all(SW_HIDE);
    }
}

impl Default for Away {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Away {
    fn drop(&mut self) {
        // SAFETY: our own hook.
        unsafe {
            let _ = UnhookWinEvent(self.hook);
        }
        HIDDEN.store(false, Relaxed);
        restore();
    }
}

fn read_marker() -> Option<(u32, u32)> {
    let s = std::fs::read_to_string(marker()).ok()?;
    let (pid, old) = s.trim().split_once(' ')?;
    Some((pid.parse().ok()?, old.parse().ok()?))
}

/// Brings the Windows taskbar back exactly as it was. Does nothing when it was never hidden.
pub fn restore() {
    let Some((_, old)) = read_marker() else { return };
    solid();
    show_all(SW_SHOWNA);
    set_state(old);
    let _ = std::fs::remove_file(marker());
}

/// Body of the second process: waits until the first one ends.
pub fn guard(pid: u32) {
    // SAFETY: the handle is closed again.
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            super::shell::release_memory();
            WaitForSingleObject(p, INFINITE);
            let _ = CloseHandle(p);
        }
    }
    if read_marker().is_some_and(|m| m.0 == pid) {
        restore();
    }
}

/// Tells the keyboard hook that a key press is our own.
pub const OURS: usize = 0x5A41_434B;

/// Presses keys together and lets go of them in reverse order.
pub fn press(keys: &[VIRTUAL_KEY]) {
    let one = |k: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: k,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                dwExtraInfo: OURS,
                ..Default::default()
            },
        },
    };
    let list: Vec<INPUT> = keys.iter().map(|k| one(*k, false)).chain(keys.iter().rev().map(|k| one(*k, true))).collect();
    // SAFETY: the size matches the structure.
    unsafe {
        SendInput(&list, size_of::<INPUT>() as i32);
    }
}
