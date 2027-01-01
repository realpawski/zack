//! A window that pops up, animates and goes away again.

use super::gfx::*;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    /// Upper middle of the screen, grows downwards.
    Middle,
    /// Right-hand corner next to the taskbar.
    Corner,
    /// Hangs from the middle of the upper edge.
    Top,
    /// Centred over (`true`) or under a point on the screen, in pixels.
    Point(i32, i32, bool),
}

/// Room at the edges that our own bar covers without Windows knowing, in layout units.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Space {
    pub top: f32,
    pub bottom: f32,
    pub bar_top: bool,
}

pub struct Pop {
    pub hwnd: HWND,
    pub canvas: Option<Canvas>,
    pub width: f32,
    pub max_height: f32,
    pub place: Place,
    /// An ordinary window: stays open when another one is clicked, and can be moved.
    pub sticky: bool,
    /// Grows upwards from its lower edge.
    up: bool,
    pub at: (i32, i32),
    moved: bool,
    pub opened: Instant,
    pub closed: Instant,
    pub height: f32,
}

/// Work area and scale of the monitor with the mouse on it.
pub fn monitor_at_mouse() -> (HMONITOR, RECT, f32) {
    // SAFETY: plain queries with valid out pointers.
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let m = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut i);
        (m, i.rcWork, scale_of(m))
    }
}

pub fn scale_of(m: HMONITOR) -> f32 {
    let (mut dx, mut dy) = (96, 96);
    // SAFETY: valid out pointers.
    unsafe {
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    dx as f32 / 96.0
}

impl Pop {
    pub fn new(hwnd: HWND, width: f32, max_height: f32, place: Place) -> Pop {
        let now = Instant::now();
        Pop {
            hwnd,
            canvas: None,
            width,
            max_height,
            place,
            sticky: false,
            up: place == Place::Corner,
            at: (0, 0),
            moved: false,
            opened: now,
            closed: now.checked_sub(Duration::from_secs(9)).unwrap_or(now),
            height: 0.0,
        }
    }
    pub fn sticky(mut self) -> Pop {
        self.sticky = true;
        self
    }
    pub fn is_open(&self) -> bool {
        self.canvas.is_some()
    }

    /// The work area below the mouse, and how large a step of the layout will be there.
    pub fn room(&self, space: Space) -> (RECT, f32) {
        let (_, area, scale) = monitor_at_mouse();
        // On a small screen with large scaling the whole window shrinks a little instead of being cut off.
        let room = (area.bottom - area.top) as f32 / (self.max_height + space.top + space.bottom + 16.0);
        let wide = (area.right - area.left) as f32 / (self.width + 16.0);
        (area, scale.min(room).min(wide))
    }

    pub fn open(&mut self, g: &Gfx, height: f32, space: Space) {
        let (area, scale) = self.room(space);
        let px = |v: f32| (v * scale).round() as i32;
        let (w, h) = (px(self.width), px(self.max_height));
        let (top, bottom) = (area.top + px(space.top), area.bottom - px(space.bottom));
        let clamp_x = |x: i32| x.min(area.right - w - px(8.0)).max(area.left + px(8.0));
        let (x, y) = match self.place {
            Place::Corner => {
                self.up = !space.bar_top;
                (area.right - w - px(12.0), if self.up { bottom - h - px(12.0) } else { top + px(12.0) })
            }
            Place::Middle => ((area.left + area.right - w) / 2, top + (bottom - top - h).max(0) * 2 / 5),
            Place::Top => ((area.left + area.right - w) / 2, top),
            Place::Point(x, y, up) => {
                self.up = up;
                (clamp_x(x - w / 2), if up { y - h } else { y })
            }
        };
        let m = px(MARGIN);
        if !std::mem::take(&mut self.moved) {
            self.at = (x - m, y - m);
        }
        let glass = Glass::capture(self.at.0 + m, self.at.1 + m, w, h);
        self.canvas = Canvas::new(g, w + 2 * m, h + 2 * m, scale, &glass).ok();
        self.height = height;
        self.opened = Instant::now();
    }

    pub fn close(&mut self) {
        self.canvas = None; // frees the bitmaps while nothing is shown
        self.closed = Instant::now();
        // SAFETY: our own window.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// The user has dragged the window somewhere else.
    pub fn moved_to(&mut self, x: i32, y: i32) {
        (self.at, self.moved) = ((x, y), true);
    }

    /// Looks at the desktop behind the window again.
    pub fn renew_glass(&mut self) {
        let Some(c) = &mut self.canvas else { return };
        let m = (MARGIN * c.scale).round() as i32;
        let g = behind(self.hwnd, || Glass::capture(self.at.0 + m, self.at.1 + m, c.w - 2 * m, c.h - 2 * m));
        c.set_glass(&g);
    }

    pub fn top(&self) -> f32 {
        if self.up { self.max_height - self.height } else { 0.0 }
    }

    /// Window pixels to layout units.
    pub fn point(&self, l: LPARAM) -> (f32, f32) {
        let k = self.canvas.as_ref().map_or(1.0, |c| c.scale);
        let (x, y) = ((l.0 & 0xffff) as i16 as f32, (l.0 >> 16 & 0xffff) as i16 as f32);
        (x / k - MARGIN, y / k - MARGIN - self.top())
    }

    pub fn present(&self) {
        let Some(c) = &self.canvas else { return };
        let k = (self.opened.elapsed().as_secs_f32() / 0.13).min(1.0);
        let ease = 1.0 - (1.0 - k).powi(3);
        let slide = (1.0 - ease) * 10.0 * c.scale * if self.up { 1.0 } else { -1.0 };
        c.present(self.hwnd, self.at.0, self.at.1 + slide as i32, ease);
    }

    /// Moves the height towards `target`. Returns whether it changed, and whether anything still moves.
    pub fn step(&mut self, target: f32) -> (bool, bool) {
        let d = target - self.height;
        self.height = if d.abs() < 1.0 { target } else { self.height + d * 0.42 };
        (d != 0.0, d != 0.0 || self.opened.elapsed() < Duration::from_millis(150))
    }
}

/// Runs a screen snapshot in which `hwnd` is invisible, so a window can see what is behind it.
pub fn behind<T>(hwnd: HWND, snapshot: impl FnOnce() -> T) -> T {
    // SAFETY: our own window; DwmFlush waits until the change is on screen.
    unsafe {
        let hidden = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_ok();
        let _ = windows::Win32::Graphics::Dwm::DwmFlush();
        let r = snapshot();
        if hidden {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_NONE);
        }
        r
    }
}
