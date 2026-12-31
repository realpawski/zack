//! Opens Zack with the Windows key instead of the start menu.
//!
//! The hook looks at one thing only: was the Windows key pressed and released with no other key in
//! between. Nothing is stored, and shortcuts such as Win+E or Win+L keep working.
//!
//! When it was, the release is replaced by Win and a key like F24, a shortcut this program has registered. That
//! keeps the start menu closed and also gives our window the right to come to the front.

use super::taskbar::OURS;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering::Relaxed};
use std::sync::mpsc::channel;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

static STAND_IN: AtomicU16 = AtomicU16::new(0);
static DOWN: AtomicBool = AtomicBool::new(false);
static ALONE: AtomicBool = AtomicBool::new(false);

/// Active while it lives.
pub struct WinKey {
    thread: u32,
}

impl WinKey {
    /// `stand_in` together with Win is a free shortcut the caller has registered.
    pub fn new(stand_in: VIRTUAL_KEY) -> Option<WinKey> {
        STAND_IN.store(stand_in.0, Relaxed);
        let (tx, rx) = channel();
        // A thread of its own: typing must never wait for our windows to paint.
        std::thread::spawn(move || {
            // SAFETY: the hook lives as long as this message loop.
            unsafe {
                let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0);
                let mut m = MSG::default();
                let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE); // creates the message queue
                let _ = tx.send(hook.is_ok().then(|| GetCurrentThreadId()));
                let Ok(hook) = hook else { return };
                while GetMessageW(&mut m, None, 0, 0).0 > 0 {}
                let _ = UnhookWindowsHookEx(hook);
            }
        });
        rx.recv().ok().flatten().map(|thread| WinKey { thread })
    }
}

impl Drop for WinKey {
    fn drop(&mut self) {
        // SAFETY: ends the message loop above.
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: Windows passes this structure to keyboard hooks.
        let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        let up = matches!(w.0 as u32, WM_KEYUP | WM_SYSKEYUP);
        let win = k.vkCode == VK_LWIN.0 as u32 || k.vkCode == VK_RWIN.0 as u32;
        if k.dwExtraInfo == OURS {
            // our own replacement passes through
        } else if !win {
            ALONE.store(false, Relaxed);
        } else if !up {
            if !DOWN.swap(true, Relaxed) {
                ALONE.store(!others_down(), Relaxed);
            }
        } else {
            DOWN.store(false, Relaxed);
            if ALONE.swap(false, Relaxed) && finish(VIRTUAL_KEY(k.vkCode as u16)) {
                return LRESULT(1);
            }
        }
    }
    // SAFETY: passes the event on.
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// Ctrl+Win and the like are shortcuts of other programs.
fn others_down() -> bool {
    // SAFETY: plain queries.
    [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LBUTTON, VK_RBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0)
}

fn finish(win: VIRTUAL_KEY) -> bool {
    let one = |k, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: k,
                dwFlags: if up { KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY } else { KEYEVENTF_EXTENDEDKEY },
                dwExtraInfo: OURS,
                ..Default::default()
            },
        },
    };
    let key = VIRTUAL_KEY(STAND_IN.load(Relaxed));
    let list = [one(key, false), one(key, true), one(win, true)];
    // SAFETY: the size matches the structure.
    unsafe { SendInput(&list, size_of::<INPUT>() as i32) == list.len() as u32 }
}
