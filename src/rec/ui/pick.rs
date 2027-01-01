//! Choosing what to record, much like Win+Shift+S, but the area always keeps the right shape.

use super::{QUIET, window};
use crate::text::t;
use crate::ui::gfx::*;
use crate::ui::pop::scale_of;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

/// Narrower areas would only be a blur in the video.
const LEAST: i32 = 240;
const EDGE: i32 = 3;

pub fn width(r: &RECT) -> i32 {
    r.right - r.left
}
pub fn height(r: &RECT) -> i32 {
    r.bottom - r.top
}

/// The area between the point where the button went down and the mouse, inside `all`.
pub fn dragged(from: (i32, i32), to: (i32, i32), aspect: f32, all: &RECT) -> RECT {
    let from = (from.0.clamp(all.left, all.right), from.1.clamp(all.top, all.bottom));
    let (right, down) = (to.0 >= from.0, to.1 >= from.1);
    let room_x = if right { all.right - from.0 } else { from.0 - all.left };
    let room_y = if down { all.bottom - from.1 } else { from.1 - all.top };
    let wish = ((to.0 - from.0).abs() as f32).max((to.1 - from.1).abs() as f32 * aspect);
    let w = wish.min(room_x as f32).min(room_y as f32 * aspect);
    let (w, h) = (w.round() as i32, (w / aspect).round() as i32);
    let x = if right { from.0 } else { from.0 - w };
    let y = if down { from.1 } else { from.1 - h };
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

/// The largest area of the right shape in the middle of a window, as far as it is on the screen.
pub fn inside(window: &RECT, aspect: f32, all: &RECT) -> RECT {
    let (l, t) = (window.left.max(all.left), window.top.max(all.top));
    let (r, b) = (window.right.min(all.right), window.bottom.min(all.bottom));
    let w = ((r - l) as f32).min((b - t) as f32 * aspect).max(0.0);
    let (w, h) = (w.floor() as i32, (w / aspect).floor() as i32);
    let (x, y) = (l + (r - l - w) / 2, t + (b - t - h) / 2);
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

/// The screen area of what a window shows, without its title bar.
fn content(h: HWND) -> RECT {
    let (mut r, mut p) = (RECT::default(), POINT::default());
    // SAFETY: valid out pointers.
    unsafe {
        let _ = GetClientRect(h, &mut r);
        let _ = ClientToScreen(h, &mut p);
    }
    RECT { left: p.x, top: p.y, right: p.x + r.right, bottom: p.y + r.bottom }
}

/// The uppermost window of another program at a point.
pub fn window_at(x: i32, y: i32) -> Option<HWND> {
    // SAFETY: plain queries; a window that disappears meanwhile only leads to an error.
    unsafe {
        let mut h = GetTopWindow(None).ok();
        while let Some(w) = h {
            let (mut pid, mut cloaked, mut r) = (0, 0u32, RECT::default());
            GetWindowThreadProcessId(w, Some(&mut pid));
            let _ = DwmGetWindowAttribute(w, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
            let _ = GetWindowRect(w, &mut r);
            // Overlays let the mouse through; nobody means those.
            let through = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32 & (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) != 0;
            let hit = x >= r.left && x < r.right && y >= r.top && y < r.bottom;
            if hit && !through && cloaked == 0 && pid != GetCurrentProcessId() && IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool() {
                let class = crate::sys::windows::class_of(w);
                return (!matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")).then_some(w);
            }
            h = GetWindow(w, GW_HWNDNEXT).ok();
        }
        None
    }
}

/// The process whose sound belongs to an area, and its name.
pub fn program_in(r: &RECT) -> Option<(u32, String)> {
    let h = window_at((r.left + r.right) / 2, (r.top + r.bottom) / 2)?;
    let mut pid = 0;
    // SAFETY: plain queries with valid out pointers.
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        // Store apps are only guests in the window of another process.
        if crate::sys::windows::class_of(h) == "ApplicationFrameWindow"
            && let Ok(guest) = FindWindowExW(Some(h), None, windows::core::w!("Windows.UI.Core.CoreWindow"), None)
        {
            GetWindowThreadProcessId(guest, Some(&mut pid));
        }
    }
    (pid != 0).then(|| (pid, crate::sys::windows::app_of(pid).1))
}

pub fn monitor_at(x: i32, y: i32) -> (HMONITOR, RECT) {
    let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: valid out pointer.
    unsafe {
        let m = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(m, &mut i);
        (m, i.rcMonitor)
    }
}

/// The frame around an area: outside of it, but never beyond the edge of the screen.
fn around(r: &RECT, all: &RECT) -> RECT {
    RECT {
        left: (r.left - EDGE).max(all.left),
        top: (r.top - EDGE).max(all.top),
        right: (r.right + EDGE).min(all.right),
        bottom: (r.bottom + EDGE).min(all.bottom),
    }
}

/// A frame around the area. Like all windows of the recorder it is not recorded itself.
pub struct Ring {
    hwnd: HWND,
    brush: Option<HBRUSH>,
}

impl Ring {
    pub fn new() -> Result<Ring> {
        let hwnd = window("Zack Recorder Frame", QUIET | WS_EX_TRANSPARENT)?;
        // SAFETY: our own window.
        unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 235, LWA_ALPHA)? };
        Ok(Ring { hwnd, brush: None })
    }
    /// `color` is 0x00BBGGRR.
    pub fn show(&mut self, r: &RECT, color: u32) {
        let out = around(r, &monitor_at((r.left + r.right) / 2, (r.top + r.bottom) / 2).1);
        let (w, h) = (width(&out), height(&out));
        // SAFETY: the window owns the region once it is set; the brush lives as long as the class uses it.
        unsafe {
            let all = CreateRoundRectRgn(0, 0, w + 1, h + 1, 2 * EDGE, 2 * EDGE);
            let hole = CreateRectRgn(EDGE, EDGE, w - EDGE, h - EDGE);
            CombineRgn(Some(all), Some(all), Some(hole), RGN_DIFF);
            let _ = DeleteObject(hole.into());
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), out.left, out.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            SetWindowRgn(self.hwnd, Some(all), true);
            let old = self.brush.replace(CreateSolidBrush(COLORREF(color)));
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, self.brush.unwrap_or_default().0 as isize);
            let _ = InvalidateRect(Some(self.hwnd), None, true);
            if let Some(b) = old {
                let _ = DeleteObject(b.into());
            }
        }
    }
    pub fn hide(&self) {
        // SAFETY: our own window.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}
impl Drop for Ring {
    fn drop(&mut self) {
        // SAFETY: our own window and brush.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            if let Some(b) = self.brush.take() {
                let _ = DeleteObject(b.into());
            }
        }
    }
}

const HINT: (f32, f32) = (520.0, 40.0);
const SIZE: (f32, f32) = (130.0, 32.0);

/// The dimmed screen while an area is being chosen.
pub struct Picker {
    /// Takes all clicks. Practically invisible: a window that is fully clear would let them through.
    pub hwnd: HWND,
    dim: HWND,
    hint: HWND,
    size: HWND,
    screen: RECT,
    aspect: f32,
    /// Where the mouse is.
    at: (i32, i32),
    from: Option<(i32, i32)>,
    pub area: RECT,
    /// Where to return the keyboard to.
    before: HWND,
}

pub enum Picked {
    Nothing,
    Moved,
    Done,
}

impl Picker {
    pub fn open(g: &Gfx, aspect: f32) -> Result<Picker> {
        // SAFETY: our own windows and plain queries.
        unsafe {
            let at = |i| GetSystemMetrics(i);
            let (x, y) = (at(SM_XVIRTUALSCREEN), at(SM_YVIRTUALSCREEN));
            let screen = RECT { left: x, top: y, right: x + at(SM_CXVIRTUALSCREEN), bottom: y + at(SM_CYVIRTUALSCREEN) };
            let before = GetForegroundWindow();
            let place = |h, alpha| {
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), alpha, LWA_ALPHA);
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, width(&screen), height(&screen), SWP_NOACTIVATE);
            };
            let dim = window("Zack Recorder Dim", QUIET | WS_EX_TRANSPARENT)?;
            SetWindowLongPtrW(dim, GWLP_USERDATA, GetStockObject(BLACK_BRUSH).0 as isize);
            place(dim, 120);
            let hint = window("Zack Recorder Hint", QUIET | WS_EX_TRANSPARENT)?;
            let size = window("Zack Recorder Size", QUIET | WS_EX_TRANSPARENT)?;
            let hwnd = window("Zack Recorder Area", WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST)?;
            place(hwnd, 1);
            let mut p = Picker { hwnd, dim, hint, size, screen, aspect, at: Self::mouse(), from: None, area: RECT::default(), before };
            p.say(g);
            p.look(g);
            let _ = ShowWindow(dim, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(hint, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(size, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            Ok(p)
        }
    }

    fn mouse() -> (i32, i32) {
        let mut p = POINT::default();
        // SAFETY: valid out pointer.
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        (p.x, p.y)
    }

    /// Follows the mouse: the area being drawn, or the window below.
    pub fn look(&mut self, g: &Gfx) {
        let at = self.at;
        let area = match self.from {
            Some(f) if (f.0 - at.0).abs().max((f.1 - at.1).abs()) > 8 => dragged(f, at, self.aspect, &monitor_at(f.0, f.1).1),
            _ => {
                let (x, y) = self.from.unwrap_or(at);
                let all = monitor_at(x, y).1;
                let w = window_at(x, y).map_or(all, content);
                let a = inside(&w, self.aspect, &all);
                if width(&a) < LEAST { inside(&all, self.aspect, &all) } else { a }
            }
        };
        if area != self.area {
            self.area = area;
            self.cut();
            self.label(g, at);
        }
    }

    /// Leaves the area bright.
    fn cut(&self) {
        let (s, a) = (&self.screen, &self.area);
        // SAFETY: the window owns the region once it is set.
        unsafe {
            let all = CreateRectRgn(0, 0, width(s), height(s));
            let hole = CreateRectRgn(a.left - s.left, a.top - s.top, a.right - s.left, a.bottom - s.top);
            CombineRgn(Some(all), Some(all), Some(hole), RGN_DIFF);
            let _ = DeleteObject(hole.into());
            SetWindowRgn(self.dim, Some(all), true);
        }
    }

    fn label(&self, g: &Gfx, at: (i32, i32)) {
        let scale = scale_of(monitor_at(at.0, at.1).0);
        let px = |v: f32| (v * scale) as i32;
        let small = width(&self.area) < LEAST;
        let Some(c) = pill(g, SIZE, scale) else { return };
        c.begin(0.0);
        c.fill(rect(0.0, 0.0, SIZE.0, SIZE.1), 16.0, rgba(0.07, 0.07, 0.09, 0.92));
        let ink = if small { rgba(1.0, 0.5, 0.5, 1.0) } else { white(0.96) };
        let text = format!("{} × {}", width(&self.area), height(&self.area));
        c.text(g, &text, rect(0.0, 0.0, SIZE.0, SIZE.1), 14.0, 600, ink, Align::Center);
        c.finish();
        let x = (self.area.left + self.area.right) / 2 - px(SIZE.0) / 2;
        // Below the area, or in it when there is no room.
        let low = monitor_at(self.area.left, self.area.top).1.bottom;
        let y = self.area.bottom + px(10.0);
        let y = if y + px(SIZE.1) > low { self.area.bottom - px(SIZE.1 + 12.0) } else { y };
        c.present(self.size, x, y, 1.0);
    }

    fn say(&self, g: &Gfx) {
        let at = self.at;
        let (m, r) = monitor_at(at.0, at.1);
        let scale = scale_of(m);
        let text = t("Draw an area, or click a window. Esc cancels.");
        let w = (g.measure(text, 14.5, 600) + 44.0).min(HINT.0 * 1.4);
        let Some(c) = pill(g, (w, HINT.1), scale) else { return };
        c.begin(0.0);
        c.fill(rect(0.0, 0.0, w, HINT.1), 20.0, rgba(0.07, 0.07, 0.09, 0.92));
        c.text(g, text, rect(0.0, 0.0, w, HINT.1), 14.5, 600, white(0.96), Align::Center);
        c.finish();
        c.present(self.hint, (r.left + r.right) / 2 - (w * scale) as i32 / 2, r.top + (28.0 * scale) as i32, 1.0);
    }

    pub fn on_message(&mut self, g: &Gfx, msg: u32, l: LPARAM) -> Picked {
        if matches!(msg, WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP) {
            // Where the mouse was at that moment, which is more exact than asking now.
            self.at = (self.screen.left + (l.0 & 0xffff) as i16 as i32, self.screen.top + (l.0 >> 16 & 0xffff) as i16 as i32);
        }
        match msg {
            WM_LBUTTONDOWN => {
                self.from = Some(self.at);
                // SAFETY: our own window.
                unsafe { windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(self.hwnd) };
                Picked::Moved
            }
            WM_MOUSEMOVE => {
                self.look(g);
                Picked::Moved
            }
            WM_LBUTTONUP if self.from.is_some() => {
                self.look(g);
                self.from = None;
                // SAFETY: matches SetCapture.
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                }
                if width(&self.area) < LEAST {
                    self.look(g); // too small: another try
                    return Picked::Moved;
                }
                Picked::Done
            }
            _ => Picked::Nothing,
        }
    }
}

/// A small label without a shadow.
fn pill(g: &Gfx, size: (f32, f32), scale: f32) -> Option<Canvas> {
    let glass = Glass::from_pixels(4, 4, vec![30; 64]);
    let mut c = Canvas::new(g, (size.0 * scale) as i32, (size.1 * scale) as i32, scale, &glass).ok()?;
    c.margin = 0.0;
    Some(c)
}

impl Drop for Picker {
    fn drop(&mut self) {
        // SAFETY: our own windows; the program in front before gets the keyboard back.
        unsafe {
            for h in [self.hwnd, self.size, self.hint, self.dim] {
                let _ = DestroyWindow(h);
            }
            if !self.before.is_invalid() {
                let _ = SetForegroundWindow(self.before);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ALL: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
    fn shape(r: &RECT) -> f32 {
        width(r) as f32 / height(r) as f32
    }

    #[test]
    fn the_area_keeps_its_shape_in_every_direction() {
        for to in [(1500, 500), (100, 500), (1500, 30), (100, 30), (900, 1000), (5000, 5000), (-5000, -5000)] {
            for aspect in [16.0 / 9.0, 9.0 / 8.0] {
                let r = dragged((800, 400), to, aspect, &ALL);
                assert!((shape(&r) / aspect - 1.0).abs() < 0.01, "{to:?} {r:?}");
                assert!(r.left >= 0 && r.top >= 0 && r.right <= 1920 && r.bottom <= 1080, "{to:?} {r:?}");
                assert!(r.left == 800 || r.right == 800, "begins where the button went down");
            }
        }
        // On a second monitor to the left.
        let left = RECT { left: -2560, top: -200, right: 0, bottom: 1240 };
        let r = dragged((-2000, 0), (500, 2000), 16.0 / 9.0, &left);
        assert_eq!((r.left, r.top, r.right), (-2000, 0, 0));
    }

    #[test]
    fn the_frame_stays_on_the_screen() {
        assert_eq!(around(&ALL, &ALL), ALL);
        let r = RECT { left: 100, top: 0, right: 420, bottom: 180 };
        assert_eq!(around(&r, &ALL), RECT { left: 97, top: 0, right: 423, bottom: 183 });
    }

    #[test]
    fn a_click_takes_the_middle_of_a_window() {
        assert_eq!(inside(&ALL, 16.0 / 9.0, &ALL), ALL);
        let tall = RECT { left: 100, top: 100, right: 700, bottom: 1000 };
        let r = inside(&tall, 16.0 / 9.0, &ALL);
        assert!(r.left == 100 && r.right == 700 && ((r.top + r.bottom) / 2 - 550).abs() <= 1);
        // Half of it hangs out of the screen.
        let out = RECT { left: 1600, top: -300, right: 2600, bottom: 900 };
        let r = inside(&out, 16.0 / 9.0, &ALL);
        assert!(r.left >= 1600 && r.right <= 1920 && r.top >= 0);
        assert_eq!(width(&inside(&RECT { left: 3000, top: 0, right: 3100, bottom: 50 }, 1.0, &ALL)), 0);
    }
}
