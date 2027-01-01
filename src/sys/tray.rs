//! Opens the little window with the icons of other programs over the arrow in Zack's own bar,
//! while the Windows taskbar that it belongs to stays away.

use super::taskbar;
use super::windows::class_of;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BSTR, PCWSTR, Result, w};

/// Windows 10 and taskbars in its style.
const CLASSIC: PCWSTR = w!("NotifyIconOverflowWindow");
/// Windows 11.
const MODERN: PCWSTR = w!("TopLevelWindowForOverflowXamlIsland");
/// The arrow in a classic taskbar.
const ARROW: u32 = 1502;
/// How long Windows gets to open the window.
const PATIENCE: Duration = Duration::from_millis(1500);

/// The point over (`true`) or under which the window belongs, while it is wanted.
static SPOT: Mutex<Option<(i32, i32, bool)>> = Mutex::new(None);
/// The arrow of Windows 11 has been pressed, or could not be.
static FAILED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Look {
    Coming,
    Open,
    Gone,
    /// Windows does not want to. Its taskbar has to come out after all.
    Failed,
}

pub struct Tray {
    classic: bool,
    asked: Instant,
    seen: bool,
    /// What the user was doing.
    before: HWND,
}

fn find(class: PCWSTR) -> Option<HWND> {
    // SAFETY: plain window lookup.
    unsafe { FindWindowW(class, None) }.ok()
}
fn is_out(h: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: plain queries; the size matches the variable.
    unsafe {
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
        IsWindowVisible(h).as_bool() && cloaked == 0
    }
}
fn open_one() -> Option<HWND> {
    [CLASSIC, MODERN].into_iter().filter_map(find).find(|h| is_out(*h))
}

/// Presses the arrow of a classic taskbar. That works while it is hidden.
fn press_classic() -> bool {
    // SAFETY: plain lookups and a message that Windows itself sends for a click.
    unsafe {
        let Some(bar) = find(w!("Shell_TrayWnd")) else { return false };
        let Ok(area) = FindWindowExW(Some(bar), None, w!("TrayNotifyWnd"), PCWSTR::null()) else { return false };
        let Ok(arrow) = GetDlgItem(Some(area), ARROW as i32) else { return false };
        find(CLASSIC).is_some() && PostMessageW(Some(area), WM_COMMAND, WPARAM(ARROW as usize), LPARAM(arrow.0 as isize)).is_ok()
    }
}

/// Presses the arrow of Windows 11 through the interface for screen readers.
/// That one only knows what is on the screen, so the taskbar comes out see-through.
fn press_modern() {
    FAILED.store(false, Relaxed);
    if find(MODERN).is_none() {
        return FAILED.store(true, Relaxed);
    }
    taskbar::ghost();
    std::thread::spawn(|| {
        // SAFETY: COM is started and ended on this thread, and everything made in between is gone by then.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            std::thread::sleep(Duration::from_millis(40));
            if press_arrow().is_err() {
                FAILED.store(true, Relaxed);
            }
            CoUninitialize();
        }
    });
}

/// # Safety
/// COM has to be running on this thread.
unsafe fn press_arrow() -> Result<()> {
    unsafe {
        let none = || windows::core::Error::from(ERROR_NOT_FOUND);
        let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let bar = ui.ElementFromHandle(find(w!("Shell_TrayWnd")).ok_or_else(none)?)?;
        let is = |p, v: &str| ui.CreatePropertyCondition(p, &BSTR::from(v).into());
        // The name depends on the language, the rest on the version.
        let arrow = is(UIA_ClassNamePropertyId, "SystemTray.ChevronIconView")?;
        let first = ui.CreateAndCondition(
            &is(UIA_ClassNamePropertyId, "SystemTray.NormalButton")?,
            &is(UIA_AutomationIdPropertyId, "SystemTrayIcon")?,
        )?;
        for wanted in [arrow, first] {
            let Ok(e) = bar.FindFirst(TreeScope_Descendants, &wanted) else { continue };
            if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                return p.Invoke();
            }
            if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                return p.Toggle();
            }
        }
        Err(none())
    }
}

/// Puts the window where the arrow is. Called as soon as Windows shows it.
pub fn place(h: HWND) {
    let Some((x, y, up)) = *SPOT.lock().unwrap() else { return };
    if !matches!(class_of(h).as_str(), "NotifyIconOverflowWindow" | "TopLevelWindowForOverflowXamlIsland") {
        return;
    }
    // SAFETY: valid out pointers; the move is asynchronous, so a busy Explorer cannot block us.
    unsafe {
        let mut r = RECT::default();
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetWindowRect(h, &mut r);
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut m);
        let to = spot((x, y, up), (r.right - r.left, r.bottom - r.top), &m.rcMonitor);
        if to != (r.left, r.top) {
            let how = SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), to.0, to.1, 0, 0, how);
        }
    }
}

/// The upper left corner for a window of this size.
fn spot((x, y, up): (i32, i32, bool), (w, h): (i32, i32), area: &RECT) -> (i32, i32) {
    (((x - w / 2).min(area.right - w - 8)).max(area.left + 8), if up { y - h } else { y })
}

impl Tray {
    pub fn open(x: i32, y: i32, up: bool) -> Tray {
        *SPOT.lock().unwrap() = Some((x, y, up));
        // SAFETY: the user has just clicked on us, so we may pass the focus on to Explorer.
        let before = unsafe {
            let mut explorer = 0;
            GetWindowThreadProcessId(find(w!("Shell_TrayWnd")).unwrap_or_default(), Some(&mut explorer));
            let _ = AllowSetForegroundWindow(explorer);
            GetForegroundWindow()
        };
        let classic = press_classic();
        if !classic {
            press_modern();
        }
        Tray { classic, asked: Instant::now(), seen: false, before }
    }

    /// Looks what has become of the window, and keeps it in its place.
    pub fn look(&mut self) -> Look {
        if let Some(h) = open_one() {
            place(h);
            if !std::mem::replace(&mut self.seen, true) {
                // It closes by itself as soon as it loses the focus, so it needs to have it.
                // SAFETY: plain call.
                unsafe {
                    let _ = SetForegroundWindow(h);
                }
            }
            return Look::Open;
        }
        if self.seen {
            return Look::Gone;
        }
        if self.asked.elapsed() > PATIENCE || (!self.classic && FAILED.load(Relaxed)) {
            return Look::Failed;
        }
        Look::Coming
    }

    /// A second click on the arrow.
    pub fn close(&self) {
        if open_one().is_some() {
            if self.classic {
                press_classic();
            } else {
                // It goes away as soon as something else has the focus.
                // SAFETY: plain call, also with a window that is gone.
                unsafe {
                    let _ = SetForegroundWindow(self.before);
                }
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        *SPOT.lock().unwrap() = None;
        if !self.classic {
            taskbar::ghost_ends();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_on_the_monitor() {
        let m = RECT { left: 1920, top: 0, right: 3840, bottom: 1080 };
        assert_eq!(spot((3000, 1010, true), (200, 160), &m), (2900, 850));
        assert_eq!(spot((3800, 1010, true), (200, 160), &m), (3632, 850));
        assert_eq!(spot((1930, 60, false), (200, 160), &m), (1928, 60));
    }
}
