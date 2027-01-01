//! The open windows of an app as small live pictures, shown over its icon in the bar.

use super::gfx::*;
use super::pop::{behind, monitor_at_mouse};
use super::{Act, Ctx, Do, Place, Pop, Space, View};
use crate::engine::Image;
use crate::sys::windows::handle;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const PAD: f32 = 10.0;
const GAP: f32 = 4.0;
const CARD: f32 = 216.0;
const HEAD: f32 = 36.0;
const PICTURE: f32 = 122.0;
const TALL: f32 = HEAD + PICTURE + 8.0;
/// With too many windows for pictures there is a list instead.
const WIDE: f32 = 340.0;
const ROW: f32 = 38.0;
const ROWS: usize = 12;

/// After a window was closed the preview waits this long for the mouse to come back to it.
const HOLD: Duration = Duration::from_secs(3);

const LIVE_CLASS: PCWSTR = w!("ZackLive");

#[derive(Clone, PartialEq, Debug)]
pub struct Card {
    pub hwnd: isize,
    pub title: String,
    /// This window is the one that asks for attention.
    pub calls: bool,
}

/// Windows draws live pictures only onto ordinary windows, not onto see-through ones like ours.
/// So each picture is a small window of its own that lies on top and lets the mouse through.
struct Live {
    hwnd: HWND,
    thumb: isize,
}
impl Drop for Live {
    fn drop(&mut self) {
        // SAFETY: both were created by us on this thread.
        unsafe {
            let _ = DwmUnregisterThumbnail(self.thumb);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

pub struct Peek {
    pub pop: Pop,
    /// The app this is about.
    pub key: String,
    /// When the mouse was last seen to be somewhere else.
    left: Option<Instant>,
    hold: Option<Instant>,
    cards: Vec<Card>,
    pictures: bool,
    first: usize,
    icon: Option<ID2D1Bitmap>,
    live: Vec<Live>,
    settled: bool,
    hot: Option<(usize, bool)>,
    demo: Vec<ID2D1Bitmap>,
}

impl Peek {
    pub fn new(pop: Pop) -> Peek {
        Peek {
            pop,
            key: String::new(),
            left: None,
            hold: None,
            cards: vec![],
            pictures: true,
            first: 0,
            icon: None,
            live: vec![],
            settled: false,
            hot: None,
            demo: vec![],
        }
    }

    pub fn show(&mut self, g: &Gfx, key: &str, cards: Vec<Card>, icon: Option<Arc<Image>>, at: Place, space: Space) {
        let was_open = self.pop.is_open();
        self.closed();
        let (_, area, scale) = monitor_at_mouse();
        let room = (area.right - area.left) as f32 / scale - 24.0;
        self.fill(key, cards, room);
        self.pop.place = at;
        let height = self.pop.max_height;
        if was_open {
            // Changes in one step instead of going away and sliding in again.
            behind(self.pop.hwnd, || self.pop.open(g, height, space));
            self.pop.opened = self.pop.opened.checked_sub(Duration::from_secs(1)).unwrap_or(self.pop.opened);
            self.hot = self.under_mouse();
        } else {
            self.pop.open(g, height, space);
        }
        self.icon = icon.and_then(|i| self.pop.canvas.as_ref()?.upload(i.width, i.height, &i.pixels));
    }

    fn fill(&mut self, key: &str, cards: Vec<Card>, room: f32) {
        let n = cards.len() as f32;
        let width = 2.0 * PAD + n * CARD + (n - 1.0) * GAP;
        self.pictures = width <= room;
        self.pop.width = if self.pictures { width } else { WIDE };
        self.pop.max_height = 2.0 * PAD + if self.pictures { TALL } else { ROW * cards.len().min(ROWS) as f32 };
        (self.key, self.cards) = (key.to_owned(), cards);
        (self.first, self.hot, self.left, self.hold, self.settled) = (0, None, None, None, false);
    }

    fn under_mouse(&self) -> Option<(usize, bool)> {
        let mut p = POINT::default();
        // SAFETY: valid out pointer.
        unsafe { GetCursorPos(&mut p) }.ok()?;
        let at = ((p.y - self.pop.at.1) as isize & 0xffff) << 16 | ((p.x - self.pop.at.0) as isize & 0xffff);
        let (x, y) = self.pop.point(LPARAM(at));
        self.hit(x, y)
    }

    /// Where to show one window less: so that the cross of the next one is under the mouse.
    pub fn place_for(&self, left: usize) -> Option<Place> {
        let (c, Place::Point(_, y, up)) = (self.pop.canvas.as_ref()?, self.pop.place) else { return None };
        let (at, _) = self.under_mouse().filter(|_| self.pictures && left + 1 == self.cards.len())?;
        // The left edge stays where it is, or the right one when the last window is gone.
        let step = (CARD + GAP) / 2.0 * c.scale;
        let middle = self.pop.at.0 as f32 + c.w as f32 / 2.0;
        Some(Place::Point((if at < left { middle - step } else { middle + step }).round() as i32, y, up))
    }
    pub fn hold(&mut self) {
        self.hold = Some(Instant::now());
    }
    /// True once the mouse has been away for a moment.
    pub fn is_over(&mut self, inside: bool) -> bool {
        if inside {
            (self.left, self.hold) = (None, None);
        }
        if inside || self.hold.is_some_and(|h| h.elapsed() < HOLD) {
            return false;
        }
        self.left.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(250)
    }

    /// New titles for the same windows. Returns whether any changed, or `None` for other windows.
    pub fn renew(&mut self, cards: &[Card]) -> Option<bool> {
        if cards.iter().map(|c| c.hwnd).ne(self.cards.iter().map(|c| c.hwnd)) {
            return None;
        }
        let changed = cards != self.cards;
        self.cards = cards.to_vec();
        Some(changed)
    }

    fn spots(&self) -> impl Iterator<Item = (usize, Rect)> + '_ {
        (self.first..self.cards.len()).take(if self.pictures { usize::MAX } else { ROWS }).map(|i| {
            let at = (i - self.first) as f32;
            let r = if self.pictures {
                rect(PAD + at * (CARD + GAP), PAD, CARD, TALL)
            } else {
                rect(PAD, PAD + at * ROW, WIDE - 2.0 * PAD, ROW)
            };
            (i, r)
        })
    }
    fn picture(r: Rect) -> Rect {
        rect(r.x + 8.0, r.y + HEAD, r.w - 16.0, PICTURE)
    }
    fn cross(r: Rect) -> Rect {
        rect(r.right() - 33.0, r.y + 5.0, 28.0, 28.0)
    }
    fn hit(&self, x: f32, y: f32) -> Option<(usize, bool)> {
        self.spots().find(|s| s.1.contains(x, y)).map(|(i, r)| (i, Self::cross(r).contains(x, y)))
    }

    /// Adds the live pictures once the window has stopped moving.
    pub fn settle(&mut self) {
        if !self.pop.is_open() || !self.pictures || std::mem::replace(&mut self.settled, true) {
            return;
        }
        let Some(c) = &self.pop.canvas else { return };
        let (k, left, top) = (c.scale, self.pop.at.0 as f32, self.pop.at.1 as f32);
        let live = self.spots().filter_map(|(i, r)| {
            let p = Self::picture(r);
            let px = |v: f32, from: f32| (from + (v + MARGIN) * k).round() as i32;
            let (x, y) = (px(p.x, left), px(p.y + self.pop.top(), top));
            Live::new(self.cards[i].hwnd, x, y, (p.w * k) as i32, (p.h * k) as i32)
        });
        self.live = live.collect();
    }

    pub(super) fn demo(&mut self, titles: &[&str], icon: &Image, pictures: &[Image]) {
        let cards = titles.iter().enumerate().map(|(i, t)| Card { hwnd: i as isize, title: t.to_string(), calls: false });
        self.fill("", cards.collect(), 9999.0);
        self.hot = Some((0, false));
        self.icon = self.pop.canvas.as_ref().and_then(|c| c.upload(icon.width, icon.height, &icon.pixels));
        self.demo = pictures.iter().filter_map(|i| self.pop.canvas.as_ref()?.upload(i.width, i.height, &i.pixels)).collect();
    }
    pub(super) fn size_for(n: usize) -> (f32, f32) {
        (2.0 * PAD + n as f32 * CARD + (n as f32 - 1.0) * GAP, 2.0 * PAD + TALL)
    }
}

impl Live {
    /// Puts the picture of `source` into the middle of the given space.
    fn new(source: isize, x: i32, y: i32, w: i32, h: i32) -> Option<Live> {
        // SAFETY: the window is ours, and `Live` cleans up when something fails on the way.
        unsafe {
            let module: HINSTANCE = GetModuleHandleW(None).ok()?.into();
            let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(ex, LIVE_CLASS, w!(""), WS_POPUP, x, y, w, h, None, None, Some(module), None).ok()?;
            let Ok(thumb) = DwmRegisterThumbnail(hwnd, handle(source)) else {
                let _ = DestroyWindow(hwnd);
                return None;
            };
            let live = Live { hwnd, thumb };
            let size = DwmQueryThumbnailSourceSize(thumb).ok()?;
            // Windows has no picture of some minimised windows, only their title bar.
            if size.cx < 40 || size.cy < 60 {
                return None;
            }
            let k = (w as f32 / size.cx as f32).min(h as f32 / size.cy as f32).min(1.0);
            let (tw, th) = ((size.cx as f32 * k).round() as i32, (size.cy as f32 * k).round() as i32);
            let all = DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY;
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: all,
                rcDestination: RECT { left: 0, top: 0, right: tw, bottom: th },
                opacity: 255,
                fVisible: true.into(),
                ..Default::default()
            };
            DwmUpdateThumbnailProperties(thumb, &props).ok()?;
            // Round corners where Windows has them, without its frame.
            let (round, none) = (DWMWCP_ROUNDSMALL, DWMWA_COLOR_NONE);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as *const _, 4);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &none as *const _ as *const _, 4);
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(hwnd, Some(HWND_TOPMOST), x + (w - tw) / 2, y + (h - th) / 2, tw, th, flags).ok()?;
            Some(live)
        }
    }
}

unsafe extern "system" fn live_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        // SAFETY: standard handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

pub fn register(module: HINSTANCE) {
    // SAFETY: constant name and a procedure that lives as long as the program.
    unsafe {
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(live_proc),
            hInstance: module,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: LIVE_CLASS,
            ..Default::default()
        });
    }
}

impl View for Peek {
    fn pop(&self) -> &Pop {
        &self.pop
    }
    fn pop_mut(&mut self) -> &mut Pop {
        &mut self.pop
    }
    #[allow(clippy::misnamed_getters)] // always as high as it can be
    fn height(&self) -> f32 {
        self.pop.max_height
    }
    fn closed(&mut self) {
        self.live.clear();
        self.icon = None;
    }
    fn on_move(&mut self, _: &Ctx, x: f32, y: f32) -> Do {
        let hot = self.hit(x, y);
        if std::mem::replace(&mut self.hot, hot) == hot { Do::Nothing } else { Do::Paint }
    }
    fn on_click(&mut self, _: &Ctx, x: f32, y: f32) -> Do {
        match self.hit(x, y) {
            Some((i, true)) => Do::Act(Act::Close(vec![self.cards[i].hwnd])),
            Some((i, false)) => Do::Act(Act::Front(self.cards[i].hwnd)),
            None => Do::Nothing,
        }
    }
    fn on_wheel(&mut self, _: &Ctx, x: f32, y: f32, up: bool) -> Do {
        if self.pictures {
            return Do::Nothing;
        }
        let last = self.cards.len().saturating_sub(ROWS);
        self.first = if up { self.first.saturating_sub(1) } else { (self.first + 1).min(last) };
        self.hot = self.hit(x, y);
        Do::Paint
    }
    fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = &x.gfx;
        let all = rect(0.0, 0.0, self.pop.width, height);
        c.panel(all, 22.0, all);
        let icon = |r: Rect, size: f32, a: f32| match &self.icon {
            Some(b) => c.icon_picture(b, r),
            None => c.icon(g, '\u{ECAA}', r, size, white(a)),
        };
        for (i, r) in self.spots() {
            let card = &self.cards[i];
            let over = self.hot.filter(|h| h.0 == i);
            if card.calls {
                c.fill(r, 14.0, rgba(c.accent.r, c.accent.g, c.accent.b, if over.is_some() { 0.42 } else { 0.28 }));
            } else if over.is_some() {
                c.fill(r, 14.0, white(0.13));
            }
            let head = rect(r.x, r.y, r.w, if self.pictures { HEAD } else { ROW });
            icon(rect(head.x + 11.0, head.y + (head.h - 16.0) / 2.0, 16.0, 16.0), 13.0, 0.7);
            let room = if over.is_some() { 72.0 } else { 44.0 };
            c.text(g, &card.title, rect(head.x + 35.0, head.y, head.w - room, head.h), 12.5, 600, white(0.95), Align::Left);
            if let Some((_, cross)) = over {
                let x = Self::cross(r);
                if cross {
                    c.fill(x, 10.0, rgba(0.90, 0.24, 0.28, 1.0));
                }
                c.icon(g, '\u{E8BB}', x, 9.0, white(0.95));
            }
            if self.pictures {
                let p = Self::picture(r);
                match self.demo.get(i) {
                    Some(b) => c.picture(b, p, 6.0, 1.0, true),
                    None => {
                        // Stays visible when Windows has no picture of the window.
                        c.fill(p, 6.0, white(0.06));
                        icon(rect(p.x + p.w / 2.0 - 20.0, p.y + p.h / 2.0 - 20.0, 40.0, 40.0), 30.0, 0.35);
                    }
                }
            }
        }
    }
}
