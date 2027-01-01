//! Zack's own taskbar: three small islands of glass on every monitor.

use super::gfx::*;
use super::hub::Page;
use super::menu::{Item, SEPARATOR, item};
use super::peek::Card;
use super::pop::{behind, scale_of};
use super::{Act, Ctx, Do, MSG_APPBAR, Place, Which, create_window};
use crate::config::{BarMode, Pin};
use crate::engine::{Image, MSG_NEWS, Notify};
use crate::sys::notes::{Calls, Note, Notes};
use crate::sys::taskbar::Away;
use crate::sys::tray::{Look, Tray};
use crate::sys::windows::{Window, Windows, app_name, fullscreen_monitor, icon, launch_of};
use crate::sys::{Cmd, State, shell};
use crate::text::{short_date, t};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

/// Height the bar takes up, with the gaps above and below the islands.
pub const STRIP: f32 = 56.0;
const ISLAND: f32 = 44.0;
const GAP: f32 = 6.0;
const SLOT: f32 = 46.0;
/// How long an icon hops when its app calls.
const HOP: f32 = 0.9;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    Zack,
    Hub,
    Timer,
    Media,
    Play,
    App(usize),
    Icons,
    Status,
    Clock,
    Bell,
}

struct Win {
    hwnd: HWND,
    /// Two rows of pixels at the edge that notice the mouse while the bar is away.
    edge: HWND,
    monitor: isize,
    area: RECT,
    scale: f32,
    canvas: Option<Canvas>,
    icons: HashMap<String, ID2D1Bitmap>,
    art: Option<(usize, ID2D1Bitmap)>,
    hot: Option<Hot>,
    /// 0 is out of sight, 1 is in place.
    shown: f32,
    want: bool,
    left: Option<Instant>,
    registered: bool,
}

struct Group {
    key: String,
    name: String,
    open: String,
    pinned: bool,
    windows: Vec<Window>,
}
impl Group {
    fn sent(&self, n: &Note) -> bool {
        n.is_from(&self.key, &self.name)
    }
}

struct Info {
    name: String,
    open: String,
    icon: Option<Arc<Image>>,
}

struct Ask {
    key: String,
    exe: String,
    open: String,
    hwnd: Option<isize>,
}

type Answers = Arc<Mutex<Vec<(String, Info)>>>;

pub struct Bar {
    wins: Vec<Win>,
    /// The icons of other programs are out. Ends before `away` does.
    tray: Option<Tray>,
    away: Away,
    top: bool,
    mode: BarMode,
    windows: Windows,
    groups: Vec<Group>,
    /// Apps and windows keep the place where they first appeared.
    order: Vec<String>,
    seen: Vec<isize>,
    recent: HashMap<String, isize>,
    flashing: HashSet<isize>,
    /// `None` while the user does not want it.
    notes: Option<Notes>,
    calls: Calls,
    hops: HashMap<String, Instant>,
    front: isize,
    infos: HashMap<String, Info>,
    asked: HashSet<String>,
    ask: Sender<Ask>,
    answers: Answers,
    state: State,
    peeked: Option<Instant>,
}

struct Layout {
    islands: Vec<Rect>,
    spots: Vec<(Hot, Rect)>,
}

fn appbar(hwnd: HWND, top: bool, area: RECT) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: MSG_APPBAR,
        uEdge: if top { ABE_TOP } else { ABE_BOTTOM },
        rc: area,
        ..Default::default()
    }
}

pub fn monitors() -> Vec<(isize, RECT)> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, r: *mut RECT, l: LPARAM) -> BOOL {
        // SAFETY: `l` is the vector below, alive during the call; `r` comes from Windows.
        unsafe { (*(l.0 as *mut Vec<(isize, RECT)>)).push((m.0 as isize, *r)) };
        true.into()
    }
    let mut v: Vec<(isize, RECT)> = Vec::new();
    // SAFETY: the callback only pushes into `v`.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

impl Bar {
    pub fn new(c: &Ctx, main: HWND) -> windows::core::Result<Bar> {
        let (ask, questions) = channel::<Ask>();
        let answers = Answers::default();
        let (out, notify) = (answers.clone(), Notify::new(main));
        // Names and icons can take a moment, so they are fetched on the side.
        std::thread::spawn(move || {
            shell::init_com();
            while let Ok(q) = questions.recv() {
                let open = if q.open.is_empty() { launch_of(&q.key, &q.exe) } else { q.open };
                let icon = icon(&q.key, &open, q.hwnd).map(Arc::new);
                out.lock().unwrap().push((q.key.clone(), Info { name: app_name(&q.key, &q.exe), open, icon }));
                notify.send(MSG_NEWS);
            }
        });
        let mut b = Bar {
            wins: vec![],
            tray: None,
            away: Away::new(),
            top: c.config.bar_top,
            mode: c.config.bar_mode,
            windows: Windows::default(),
            groups: vec![],
            order: vec![],
            seen: vec![],
            recent: HashMap::new(),
            flashing: HashSet::new(),
            notes: None,
            calls: Calls::default(),
            hops: HashMap::new(),
            front: 0,
            infos: HashMap::new(),
            asked: HashSet::new(),
            ask,
            answers,
            state: c.system.state.lock().unwrap().clone(),
            peeked: None,
        };
        b.watch_notes(c, main);
        b.build(c)?;
        c.system.send(Cmd::Refresh);
        Ok(b)
    }

    /// Starts or stops counting notifications, as the settings say.
    pub fn watch_notes(&mut self, c: &Ctx, main: HWND) {
        if c.config.marks != self.notes.is_some() {
            self.calls = Calls::default();
            self.notes = c.config.marks.then(|| Notes::start(Notify::new(main))).flatten();
        }
    }

    /// One bar per monitor. Also called when monitors come and go.
    pub fn build(&mut self, c: &Ctx) -> windows::core::Result<()> {
        self.wins.clear();
        for (m, area) in monitors() {
            let scale = scale_of(HMONITOR(m as *mut _));
            let ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
            let (hwnd, edge) = (create_window("Zack Bar", ex)?, create_window("Zack Edge", ex)?);
            let mut w = Win {
                hwnd,
                edge,
                monitor: m,
                area,
                scale,
                canvas: None,
                icons: HashMap::new(),
                art: None,
                hot: None,
                shown: 0.0,
                want: self.mode != BarMode::Hide,
                left: None,
                registered: false,
            };
            w.register(self.top, self.mode);
            let y = if self.top { area.top } else { area.bottom - 2 };
            // SAFETY: our own window. Nearly transparent, but it still receives the mouse.
            unsafe {
                let _ = SetLayeredWindowAttributes(edge, COLORREF(0), 1, LWA_ALPHA);
                let flags = SWP_NOACTIVATE | if self.mode == BarMode::Hide { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
                let _ = SetWindowPos(edge, Some(HWND_TOPMOST), area.left, y, area.right - area.left, 2, flags);
            }
            self.wins.push(w);
        }
        self.refresh(c);
        for i in 0..self.wins.len() {
            if self.wins[i].want {
                self.reveal(c, i);
            }
        }
        Ok(())
    }

    // ---- which windows are open ----

    /// Looks at the open windows again. Returns true when something changed.
    pub fn refresh(&mut self, c: &Ctx) -> bool {
        let mut list = self.windows.list();
        // An app may be pinned under its name and run under its file.
        let pins = c.config.pins.as_deref().unwrap_or_default();
        for w in &mut list {
            if let Some(p) = pins.iter().find(|p| !p.exe.is_empty() && p.exe == w.key) {
                w.key = p.key.clone();
            }
        }
        // SAFETY: plain query.
        let front = unsafe { GetForegroundWindow() }.0 as isize;
        self.flashing.remove(&front);
        self.flashing.retain(|h| list.iter().any(|w| w.hwnd == *h));
        self.seen.retain(|h| list.iter().any(|w| w.hwnd == *h));
        // EnumWindows starts at the top, so walk backwards: older windows come first.
        for w in list.iter().rev() {
            if !self.seen.contains(&w.hwnd) {
                self.seen.push(w.hwnd);
            }
            if !self.order.contains(&w.key) {
                self.order.push(w.key.clone());
            }
            if w.hwnd == front {
                self.recent.insert(w.key.clone(), front);
            }
        }
        let mut groups: Vec<Group> = c
            .config
            .pins
            .iter()
            .flatten()
            .map(|p| Group { key: p.key.clone(), name: p.name.clone(), open: p.open.clone(), pinned: true, windows: vec![] })
            .collect();
        for key in &self.order {
            if list.iter().any(|w| w.key == *key) && !groups.iter().any(|g| g.key == *key) {
                groups.push(Group { key: key.clone(), name: String::new(), open: String::new(), pinned: false, windows: vec![] });
            }
        }
        for g in &mut groups {
            g.windows = list.iter().filter(|w| w.key == g.key).cloned().collect();
            g.windows.sort_by_key(|w| self.seen.iter().position(|s| *s == w.hwnd));
            if self.asked.insert(g.key.clone()) {
                let w = g.windows.first();
                let _ = self.ask.send(Ask {
                    key: g.key.clone(),
                    exe: w.map_or(String::new(), |w| w.exe.clone()),
                    open: g.open.clone(),
                    hwnd: w.map(|w| w.hwnd),
                });
            }
            if let Some(i) = self.infos.get(&g.key) {
                if g.name.is_empty() {
                    g.name = i.name.clone();
                }
                if g.open.is_empty() {
                    g.open = i.open.clone();
                }
            }
        }
        self.order.retain(|k| groups.iter().any(|g| g.key == *k));
        let look = |g: &[Group]| -> Vec<(String, String, Vec<isize>)> {
            g.iter().map(|g| (g.key.clone(), g.name.clone(), g.windows.iter().map(|w| w.hwnd).collect())).collect()
        };
        let moved = front != self.front;
        let mut changed = look(&groups) != look(&self.groups) || moved;
        (self.groups, self.front) = (groups, front);
        changed |= self.look_at_front();
        // The user may have cleared some in the notification centre.
        if let Some(n) = self.notes.as_ref().filter(|_| moved && self.calls.count(|_| true) > 0) {
            n.look_again();
        }
        changed
    }

    pub fn flash(&mut self, hwnd: isize) -> bool {
        let new = hwnd != self.front && self.flashing.insert(hwnd);
        if new && let Some(g) = self.groups.iter().find(|g| g.windows.iter().any(|w| w.hwnd == hwnd)) {
            self.hops.insert(g.key.clone(), Instant::now());
        }
        new
    }
    /// What the app in front has sent needs no mark. Returns true when there was one.
    fn look_at_front(&mut self) -> bool {
        let Some(g) = self.groups.iter().find(|g| g.windows.iter().any(|w| w.hwnd == self.front)) else { return false };
        let any = self.calls.count(|n| g.sent(n)) > 0;
        self.calls.seen(|n| g.sent(n));
        any
    }
    fn take_notes(&mut self) -> bool {
        let Some(list) = self.notes.as_ref().and_then(Notes::take) else { return false };
        let new = self.calls.update(list, Instant::now());
        self.look_at_front();
        for g in self.groups.iter().filter(|g| new.iter().any(|n| g.sent(n)) && self.calls.count(|n| g.sent(n)) > 0) {
            self.hops.insert(g.key.clone(), Instant::now());
        }
        true
    }
    /// True while an icon hops and the bar has to be drawn again and again.
    pub fn hopping(&mut self) -> bool {
        self.hops.retain(|_, t| t.elapsed().as_secs_f32() < HOP + 0.05);
        !self.hops.is_empty()
    }
    /// Notifications of apps that are not in the bar.
    fn others(&self) -> usize {
        self.calls.count(|n| !self.groups.iter().any(|g| g.sent(n)))
    }

    /// The app with open windows that the mouse points at, and where its preview belongs.
    pub fn pointed(&self, c: &Ctx) -> Option<(String, Place)> {
        let (i, n) = self.wins.iter().enumerate().find_map(|(i, w)| match w.hot {
            Some(Hot::App(n)) => Some((i, n)),
            _ => None,
        })?;
        let g = self.groups.get(n).filter(|g| !g.windows.is_empty())?;
        let r = self.layout(c, &self.wins[i]).spots.into_iter().find(|s| s.0 == Hot::App(n))?.1;
        Some((g.key.clone(), self.anchor(i, r)))
    }
    pub fn cards(&self, key: &str) -> Vec<Card> {
        let of = self.groups.iter().filter(|g| g.key == key).flat_map(|g| &g.windows);
        of.map(|w| Card { hwnd: w.hwnd, title: w.title.clone(), calls: self.flashing.contains(&w.hwnd) }).collect()
    }
    pub fn icon_of(&self, key: &str) -> Option<Arc<Image>> {
        self.infos.get(key)?.icon.clone()
    }
    pub fn forget(&mut self, hwnd: isize) {
        self.windows.forget(hwnd);
    }

    /// Names and icons that have arrived.
    pub fn on_news(&mut self, c: &Ctx) -> bool {
        let list = std::mem::take(&mut *self.answers.lock().unwrap());
        let noted = self.take_notes();
        let any = !list.is_empty();
        for (k, i) in list {
            self.wins.iter_mut().for_each(|w| {
                w.icons.remove(&k);
            });
            self.infos.insert(k, i);
        }
        if any {
            self.refresh(c);
        }
        any || noted
    }
    pub fn on_state(&mut self, s: State) {
        self.state = s;
    }

    // ---- showing and hiding ----

    pub fn owns(&self, h: HWND) -> Option<usize> {
        self.wins.iter().position(|w| w.hwnd == h || w.edge == h)
    }
    pub fn is_edge(&self, h: HWND) -> bool {
        self.wins.iter().any(|w| w.edge == h)
    }
    /// Room that popups have to leave free.
    pub fn space(&self) -> super::Space {
        let s = if self.mode == BarMode::Reserve { 0.0 } else { STRIP };
        super::Space { top: if self.top { s } else { 0.0 }, bottom: if self.top { 0.0 } else { s }, bar_top: self.top }
    }

    pub fn reveal(&mut self, c: &Ctx, i: usize) {
        let w = &mut self.wins[i];
        (w.want, w.left) = (true, None);
        if w.canvas.is_none() {
            let (width, height) = (w.area.right - w.area.left, ((STRIP + GAP) * w.scale).round() as i32);
            let y = if self.top { w.area.top } else { w.area.bottom - height };
            let glass = Glass::capture(w.area.left, y, width, height);
            if let Ok(mut canvas) = Canvas::new(&c.gfx, width, height, w.scale, &glass) {
                (canvas.margin, canvas.shadow) = (0.0, 5.0);
                w.canvas = Some(canvas);
            }
        }
        self.paint_one(c, i);
        // SAFETY: our own windows; the bar never takes the focus.
        unsafe {
            let w = &self.wins[i];
            let _ = SetWindowPos(w.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = ShowWindow(w.edge, SW_HIDE);
        }
    }

    fn conceal(&mut self, i: usize) {
        self.wins[i].want = false;
    }

    /// One step of the slide. Returns true while something still moves.
    pub fn animate(&mut self) -> bool {
        let mut busy = false;
        for w in &mut self.wins {
            let to = if w.want { 1.0 } else { 0.0 };
            if w.shown == to || w.canvas.is_none() {
                continue;
            }
            let d = to - w.shown;
            w.shown = if d.abs() < 0.02 { to } else { w.shown + d * 0.30 };
            busy |= w.shown != to;
            w.present(self.top);
            if w.shown == 0.0 {
                w.canvas = None;
                w.icons.clear();
                (w.art, w.hot) = (None, None);
                // SAFETY: our own windows.
                unsafe {
                    let _ = ShowWindow(w.hwnd, SW_HIDE);
                    if self.mode == BarMode::Hide {
                        let _ = ShowWindow(w.edge, SW_SHOWNOACTIVATE);
                    }
                }
            }
        }
        busy
    }

    /// Hides the bar once the mouse has been away for a moment, and in front of games and videos.
    /// `keep` is true while one of our popups is open.
    pub fn watch(&mut self, c: &Ctx, keep: bool) {
        if self.away.peeking() {
            self.end_peek(c);
            return;
        }
        let keep = match self.tray.as_mut().map(Tray::look) {
            None => keep,
            Some(Look::Coming | Look::Open) => true,
            Some(Look::Gone) => {
                self.tray = None;
                true
            }
            Some(Look::Failed) => {
                self.tray = None;
                self.peek();
                return;
            }
        };
        let full = fullscreen_monitor();
        let mut p = POINT::default();
        // SAFETY: valid out pointer.
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        for i in 0..self.wins.len() {
            let w = &mut self.wins[i];
            if full == Some(w.monitor) {
                if w.want {
                    self.conceal(i);
                }
                // SAFETY: our own window; a game must not lose clicks to it.
                unsafe {
                    let _ = ShowWindow(self.wins[i].edge, SW_HIDE);
                }
                continue;
            }
            if self.mode != BarMode::Hide {
                if !w.want {
                    self.reveal(c, i);
                }
                continue;
            }
            if !w.want {
                // SAFETY: our own window.
                unsafe {
                    if w.shown == 0.0 && !IsWindowVisible(w.edge).as_bool() {
                        let _ = ShowWindow(w.edge, SW_SHOWNOACTIVATE);
                    }
                }
                continue;
            }
            let strip = (STRIP * w.scale) as i32;
            let inside = p.x >= w.area.left
                && p.x < w.area.right
                && if self.top {
                    p.y >= w.area.top && p.y < w.area.top + strip
                } else {
                    p.y < w.area.bottom && p.y >= w.area.bottom - strip
                };
            if inside || keep {
                w.left = None;
            } else if w.left.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(350) {
                self.conceal(i);
            }
        }
    }
    /// True while [`Bar::watch`] has to be called again and again.
    pub fn needs_watching(&self) -> bool {
        self.tray.is_some() || self.away.peeking() || (self.mode == BarMode::Hide && self.wins.iter().any(|w| w.want))
    }

    /// Opens or closes the icons of other programs over the arrow.
    pub fn icons(&mut self, at: Place) {
        let Place::Point(x, y, up) = at else { return };
        match &self.tray {
            Some(t) => t.close(),
            None => self.tray = Some(Tray::open(x, y, up)),
        }
    }

    /// Lets the Windows taskbar out for a moment.
    pub fn peek(&mut self) {
        self.peeked = Some(Instant::now());
        (0..self.wins.len()).for_each(|i| self.conceal(i));
        self.away.peek();
    }
    fn end_peek(&mut self, c: &Ctx) {
        // SAFETY: plain query.
        let class = crate::sys::windows::class_of(unsafe { GetForegroundWindow() });
        let theirs = class.contains("Tray") || class.contains("Xaml") || class.contains("NotifyIcon") || class == "#32768";
        if theirs || self.peeked.is_some_and(|p| p.elapsed() < Duration::from_millis(1200)) {
            return;
        }
        self.away.hide_again();
        self.peeked = None;
        if self.mode != BarMode::Hide {
            (0..self.wins.len()).for_each(|i| self.reveal(c, i));
        }
    }

    /// Explorer was restarted.
    pub fn renew(&mut self, c: &Ctx) {
        self.tray = None;
        self.away.renew();
        let _ = self.build(c);
    }

    /// Takes a new look at the desktop behind the bar.
    pub fn renew_glass(&mut self, c: &Ctx) {
        for i in 0..self.wins.len() {
            let w = &mut self.wins[i];
            if let Some(canvas) = &mut w.canvas {
                let y = if self.top { w.area.top } else { w.area.bottom - canvas.h };
                let g = behind(w.hwnd, || Glass::capture(w.area.left, y, canvas.w, canvas.h));
                canvas.set_glass(&g);
            }
            self.paint_one(c, i);
        }
    }
    /// Windows moved something at the edge of the screen.
    pub fn on_appbar(&mut self, hwnd: HWND, code: u32) {
        if let (ABN_POSCHANGED, Some(i)) = (code, self.owns(hwnd)) {
            self.wins[i].register(self.top, self.mode);
        }
    }

    // ---- mouse ----

    fn layout(&self, c: &Ctx, w: &Win) -> Layout {
        let width = (w.area.right - w.area.left) as f32 / w.scale;
        let y = if self.top { GAP } else { GAP * 2.0 };
        let mut l = Layout { islands: vec![], spots: vec![] };
        // left: Zack, hub, timer, music
        let mut x = 8.0;
        let mut put = |x: &mut f32, h: Hot, w: f32| {
            l.spots.push((h, rect(*x, y, w, ISLAND)));
            *x += w;
        };
        put(&mut x, Hot::Zack, 48.0);
        put(&mut x, Hot::Hub, 42.0);
        if c.timer.get().active {
            put(&mut x, Hot::Timer, 78.0);
        }
        if let Some(m) = &self.state.media {
            let title = c.gfx.measure(&m.title, 13.0, 600).min(150.0);
            put(&mut x, Hot::Media, 46.0 + title);
            put(&mut x, Hot::Play, 40.0);
        }
        x += 4.0;
        l.islands.push(rect(8.0, y, x - 8.0, ISLAND));
        let left_end = x;
        // right: other icons, status, clock, notifications
        let status = 72.0 + if self.state.battery.is_some() { 30.0 } else { 0.0 };
        // SAFETY: no arguments.
        let now = unsafe { GetLocalTime() };
        let clock = 26.0 * 2.5 + 38.0 + c.gfx.measure(&short_date(&now), 13.0, 500);
        let from = width - 8.0 - (34.0 + status + clock + 42.0);
        let mut x = from;
        put(&mut x, Hot::Icons, 34.0);
        put(&mut x, Hot::Status, status);
        put(&mut x, Hot::Clock, clock);
        put(&mut x, Hot::Bell, 42.0);
        l.islands.push(rect(from, y, width - 8.0 - from, ISLAND));
        // middle: apps
        let n = self.groups.len();
        if n > 0 {
            let room = from - left_end - 28.0;
            let slot = (room / n as f32).clamp(34.0, SLOT);
            let n = n.min((room / slot).max(1.0) as usize);
            let all = n as f32 * slot;
            let x = ((width - all) / 2.0).clamp(left_end + 14.0, (from - 14.0 - all).max(left_end + 14.0));
            l.islands.push(rect(x - 5.0, y, all + 10.0, ISLAND));
            l.spots.extend((0..n).map(|i| (Hot::App(i), rect(x + i as f32 * slot, y, slot, ISLAND))));
        }
        l
    }

    fn hit(&self, c: &Ctx, i: usize, l: LPARAM) -> Option<(Hot, Rect)> {
        let w = &self.wins[i];
        let (x, y) = ((l.0 & 0xffff) as i16 as f32 / w.scale, (l.0 >> 16 & 0xffff) as i16 as f32 / w.scale);
        self.layout(c, w).spots.into_iter().find(|s| s.1.contains(x, y))
    }
    /// Where a popup belonging to `r` starts, in pixels.
    fn anchor(&self, i: usize, r: Rect) -> Place {
        let w = &self.wins[i];
        let x = w.area.left + ((r.x + r.w / 2.0) * w.scale) as i32;
        let d = ((STRIP + 2.0) * w.scale) as i32;
        if self.top { Place::Point(x, w.area.top + d, false) } else { Place::Point(x, w.area.bottom - d, true) }
    }

    /// Returns whether to repaint, and the name to show for what the mouse points at.
    pub fn on_move(&mut self, c: &Ctx, i: usize, l: Option<LPARAM>) -> (bool, Option<(String, Place)>) {
        let hit = l.and_then(|l| self.hit(c, i, l));
        let hot = hit.map(|h| h.0);
        if std::mem::replace(&mut self.wins[i].hot, hot) == hot {
            return (false, None);
        }
        let tip = hit.and_then(|(h, r)| {
            let text = match h {
                Hot::Zack => t("Search").to_owned(),
                Hot::Hub => t("Hub").to_owned(),
                Hot::App(n) if self.groups[n].windows.is_empty() => self.groups[n].name.clone(),
                Hot::App(_) => return None, // its windows are shown instead
                Hot::Icons if self.tray.is_some() => return None,
                Hot::Icons => t("Icons of other programs").to_owned(),
                Hot::Status => t("Quick settings").to_owned(),
                Hot::Clock => t("Week planner").to_owned(),
                Hot::Bell => t("Notifications").to_owned(),
                Hot::Media => self.state.media.as_ref().map(|m| format!("{} · {}", m.title, m.artist))?,
                Hot::Timer | Hot::Play => return None,
            };
            Some((text, self.anchor(i, r)))
        });
        (true, tip.filter(|t| !t.0.is_empty()))
    }

    pub fn on_click(&mut self, c: &Ctx, i: usize, l: LPARAM) -> Do {
        let Some((hot, r)) = self.hit(c, i, l) else { return Do::Nothing };
        match hot {
            Hot::Zack => Do::Open(Which::Search),
            Hot::Hub => Do::Open(Which::Hub),
            Hot::Media => Do::Open(Which::Page(Page::Music)),
            Hot::Timer => Do::Open(Which::Page(Page::Timer)),
            Hot::Play => {
                c.system.send(Cmd::PlayPause);
                Do::Nothing
            }
            Hot::Status => Do::Open(Which::Panel),
            Hot::Clock => Do::Open(Which::Planner),
            Hot::Bell => {
                let groups = &self.groups;
                self.calls.seen(|n| !groups.iter().any(|g| g.sent(n)));
                Do::Act(Act::Notifications)
            }
            Hot::Icons => Do::Act(Act::Icons(self.anchor(i, r))),
            Hot::App(n) => {
                let g = &self.groups[n];
                let at = g.windows.iter().position(|w| w.hwnd == self.front);
                match (g.windows.len(), at) {
                    (0, _) => Do::Act(Act::Start(g.open.clone())),
                    (1, Some(_)) => Do::Act(Act::Minimize(g.windows[0].hwnd)),
                    // In front already: on to the next window of the same app.
                    (many, Some(at)) => Do::Act(Act::Front(g.windows[(at + 1) % many].hwnd)),
                    (_, None) => {
                        let last = self.recent.get(&g.key).filter(|r| g.windows.iter().any(|w| w.hwnd == **r));
                        Do::Act(Act::Front(last.copied().unwrap_or(g.windows[0].hwnd)))
                    }
                }
            }
        }
    }

    /// The middle button starts another window.
    pub fn on_middle(&self, c: &Ctx, i: usize, l: LPARAM) -> Do {
        match self.hit(c, i, l) {
            Some((Hot::App(n), _)) => Do::Act(Act::Start(self.groups[n].open.clone())),
            _ => Do::Nothing,
        }
    }

    pub fn on_right(&self, c: &Ctx, i: usize, l: LPARAM) -> Do {
        let Some((hot, r)) = self.hit(c, i, l) else { return Do::Nothing };
        let mut v: Vec<Item> = Vec::new();
        if let Hot::App(n) = hot {
            let g = &self.groups[n];
            let short = |s: &str| if s.chars().count() > 44 { s.chars().take(43).chain(['…']).collect() } else { s.to_owned() };
            v.extend(g.windows.iter().map(|w| item('\u{E737}', short(&w.title), Act::Front(w.hwnd))));
            if !v.is_empty() {
                v.push(SEPARATOR);
            }
            if !g.open.is_empty() {
                v.push(item('\u{E8A7}', if g.windows.is_empty() { t("Open") } else { t("New window") }, Act::Start(g.open.clone())));
            }
            if g.pinned {
                v.push(item('\u{E77A}', t("Unpin"), Act::Unpin(g.key.clone())));
            } else if !g.open.is_empty() {
                let exe = if g.key.contains('\\') { g.key.clone() } else { String::new() };
                let pin = Pin { key: g.key.clone(), open: g.open.clone(), name: g.name.clone(), exe };
                v.push(item('\u{E718}', t("Pin"), Act::Pin(pin)));
            }
            if !g.windows.is_empty() {
                let label = if g.windows.len() > 1 { t("Close all windows") } else { t("Close window") };
                v.push(item('\u{E8BB}', label, Act::Close(g.windows.iter().map(|w| w.hwnd).collect())));
            }
        } else {
            v.push(item('\u{E713}', t("Settings"), Act::Open(Which::Settings)));
            v.push(item('\u{E9D9}', t("Task Manager"), Act::Start("taskmgr.exe".into())));
            v.push(item('\u{E70E}', t("Show the Windows taskbar"), Act::Peek));
            v.push(SEPARATOR);
            v.push(item('\u{E7E8}', t("Quit Zack"), Act::Quit));
        }
        Do::Menu(v, self.anchor(i, r))
    }

    pub fn on_wheel(&mut self, c: &Ctx, i: usize, up: bool) -> bool {
        let Some(Hot::Status) = self.wins[i].hot else { return false };
        let Some(o) = &mut self.state.out else { return false };
        o.value = (o.value + if up { 0.04 } else { -0.04 }).clamp(0.0, 1.0);
        c.system.send(Cmd::Output(o.value));
        true
    }

    // ---- drawing ----

    pub fn paint(&mut self, c: &Ctx) {
        (0..self.wins.len()).for_each(|i| self.paint_one(c, i));
    }

    fn paint_one(&mut self, x: &Ctx, i: usize) {
        self.upload(i);
        let w = &self.wins[i];
        if let Some(c) = &w.canvas {
            self.draw(x, c, w);
            w.present(self.top);
        }
    }

    fn upload(&mut self, i: usize) {
        let w = &mut self.wins[i];
        let Some(c) = &w.canvas else { return };
        for (k, info) in &self.infos {
            if let (Some(img), false) = (&info.icon, w.icons.contains_key(k))
                && let Some(b) = c.upload(img.width, img.height, &img.pixels)
            {
                w.icons.insert(k.clone(), b);
            }
        }
        let art = self.state.media.as_ref().and_then(|m| m.art.as_ref());
        let key = art.map(|a| Arc::as_ptr(a) as usize);
        if key != w.art.as_ref().map(|a| a.0) {
            w.art = art.and_then(|a| Some((key?, c.upload(a.width, a.height, &a.pixels)?)));
        }
    }

    fn draw(&self, x: &Ctx, c: &Canvas, w: &Win) {
        let g = &x.gfx;
        let l = self.layout(x, w);
        let all = rect(0.0, 0.0, c.w as f32 / c.scale, c.h as f32 / c.scale);
        c.begin(0.0);
        for r in &l.islands {
            c.panel(*r, ISLAND / 2.0, all);
        }
        for (hot, r) in &l.spots {
            let hover = w.hot == Some(*hot);
            let mid = rect(r.x + 3.0, r.y + 4.0, r.w - 6.0, r.h - 8.0);
            if hover && !matches!(hot, Hot::App(_)) {
                c.fill(mid, 18.0, white(0.13));
            }
            match *hot {
                Hot::Zack => {
                    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                    let z = [(cx - 6.5, cy - 7.0), (cx + 6.5, cy - 7.0), (cx - 6.5, cy + 7.0), (cx + 6.5, cy + 7.0)];
                    c.line(g, &z, 3.6, white(0.98));
                }
                Hot::Hub => c.icon(g, '\u{F0E2}', *r, 16.0, white(0.85)),
                Hot::Timer => {
                    let now = x.timer.get();
                    c.dot_text(&now.text(), r.x + 7.0, r.y + 13.0, 2.5, if now.running() { c.accent } else { white(0.8) });
                }
                Hot::Media => {
                    let Some(m) = &self.state.media else { continue };
                    let pic = rect(r.x + 6.0, r.y + 8.0, 28.0, 28.0);
                    match &w.art {
                        Some((_, b)) => c.picture(b, pic, 8.0, 1.0, true),
                        None => {
                            c.fill(pic, 8.0, white(0.12));
                            c.icon(g, '\u{EC4F}', pic, 13.0, white(0.85));
                        }
                    }
                    c.text(g, &m.title, rect(r.x + 42.0, r.y, r.w - 44.0, r.h), 13.0, 600, white(0.95), Align::Left);
                }
                Hot::Play => {
                    let playing = self.state.media.as_ref().is_some_and(|m| m.playing);
                    c.icon(g, if playing { '\u{F8AE}' } else { '\u{F5B0}' }, *r, 14.0, white(0.92));
                }
                Hot::App(i) => self.draw_app(g, c, w, &self.groups[i], *r, hover),
                Hot::Icons => c.icon(g, if self.top { '\u{E70D}' } else { '\u{E70E}' }, *r, 11.0, white(0.8)),
                Hot::Status => {
                    let wifi = match self.state.wifi {
                        Some(true) => '\u{E701}',
                        Some(false) => '\u{EB5E}',
                        None => '\u{E839}',
                    };
                    let sound = match &self.state.out {
                        Some(o) if o.muted || o.value == 0.0 => '\u{E74F}',
                        Some(o) if o.value < 0.34 => '\u{E993}',
                        Some(o) if o.value < 0.67 => '\u{E994}',
                        Some(_) => '\u{E995}',
                        None => '\u{E74F}',
                    };
                    c.icon(g, wifi, rect(r.x + 8.0, r.y, 28.0, r.h), 15.0, white(0.92));
                    c.icon(g, sound, rect(r.x + 36.0, r.y, 28.0, r.h), 15.0, white(0.92));
                    if let Some((p, charging)) = self.state.battery {
                        c.icon(g, battery(p, charging), rect(r.x + 65.0, r.y, 28.0, r.h), 16.0, white(0.92));
                    }
                }
                Hot::Clock => {
                    // SAFETY: no arguments.
                    let now = unsafe { GetLocalTime() };
                    let s = format!("{:02}:{:02}", now.wHour, now.wMinute);
                    let used = c.dot_text(&s, r.x + 14.0, r.y + 13.3, 2.5, white(1.0));
                    let d = rect(r.x + 14.0 + used + 10.0, r.y, r.w - used - 24.0, r.h);
                    c.text(g, &short_date(&now), d, 13.0, 500, white(0.72), Align::Left);
                }
                Hot::Bell => {
                    c.icon(g, '\u{EA8F}', rect(r.x - 2.0, r.y, r.w, r.h), 15.0, white(0.85));
                    if self.others() > 0 {
                        c.dot(r.x + r.w / 2.0 + 4.0, r.y + 15.5, 4.0, c.accent);
                    }
                }
            }
        }
        c.finish();
    }

    fn draw_app(&self, gfx: &Gfx, c: &Canvas, w: &Win, g: &Group, r: Rect, hover: bool) {
        let active = g.windows.iter().any(|w| w.hwnd == self.front);
        let calls = g.windows.iter().any(|w| self.flashing.contains(&w.hwnd));
        let sent = self.calls.count(|n| g.sent(n));
        let back = rect(r.x + (r.w - 38.0) / 2.0, r.y + 3.0, 38.0, 38.0);
        if calls {
            c.fill(back, 12.0, rgba(c.accent.r, c.accent.g, c.accent.b, 0.35));
        } else if active || hover {
            c.fill(back, 12.0, white(if active { 0.17 } else { 0.10 } + if hover && active { 0.05 } else { 0.0 }));
        }
        // Two little jumps, the second one lower.
        let t = self.hops.get(&g.key).map_or(1.0, |t| (t.elapsed().as_secs_f32() / HOP).min(1.0));
        let lift = (t * std::f32::consts::TAU).sin().abs() * (1.0 - t) * 9.0;
        let pic = rect(r.x + (r.w - 25.0) / 2.0, r.y + 7.5 - lift, 25.0, 25.0);
        match w.icons.get(&g.key) {
            Some(b) => c.icon_picture(b, pic),
            None => c.icon(gfx, '\u{ECAA}', pic, 18.0, white(0.6)),
        }
        if sent > 0 {
            let text = if sent > 9 { "9+".to_owned() } else { sent.to_string() };
            let w = if sent > 9 { 21.0 } else { 16.0 };
            let m = rect(pic.right() + 6.0 - w, pic.y - 4.0, w, 16.0);
            c.fill(m.inset(-2.0), 10.0, INK);
            c.fill(m, 8.0, c.accent);
            c.text(gfx, &text, m, 10.5, 700, INK, Align::Center);
        } else if calls {
            let (x, y) = (pic.right() - 1.0, pic.y + 2.0);
            c.dot(x, y, 6.5, INK);
            c.dot(x, y, 4.5, c.accent);
        }
        // One mark per window, a longer one for the app in front.
        let n = g.windows.len().min(3);
        let long = if active { 12.0 } else { 4.0 };
        let mut x = r.x + r.w / 2.0 - (long + (n.max(1) - 1) as f32 * 6.0) / 2.0;
        for i in 0..n {
            let len = if i == 0 { long } else { 4.0 };
            c.fill(rect(x, r.y + 36.5, len, 3.0), 1.5, if active { c.accent } else { white(0.6) });
            x += len + 2.0;
        }
    }

    /// Made-up content for screenshots: draws the bar into `c`.
    pub(super) fn demo(x: &Ctx, c: &Canvas, state: State, apps: &[(&str, usize, usize)], icons: &dyn Fn(&str) -> Option<ID2D1Bitmap>) {
        let window = |key: &str, n: usize| Window { hwnd: n as isize, title: key.into(), key: key.into(), exe: String::new() };
        let groups = apps.iter().enumerate().map(|(i, (key, n, _))| Group {
            key: key.to_string(),
            name: key.to_string(),
            open: String::new(),
            pinned: true,
            windows: (0..*n).map(|w| window(key, i * 10 + w + 1)).collect(),
        });
        let groups: Vec<Group> = groups.collect();
        let w = Win {
            hwnd: HWND::default(),
            edge: HWND::default(),
            monitor: 0,
            area: RECT { left: 0, top: 0, right: c.w, bottom: c.h },
            scale: c.scale,
            canvas: None,
            icons: apps.iter().filter_map(|a| Some((a.0.to_owned(), icons(a.0)?))).collect(),
            art: None,
            hot: None,
            shown: 1.0,
            want: true,
            left: None,
            registered: false,
        };
        let note = |a: &(&str, usize, usize), i: usize| Note {
            id: a.0.as_bytes()[0] as u32 * 100 + i as u32,
            app: a.0.into(),
            name: String::new(),
        };
        let mut calls = Calls::default();
        calls.update(vec![], Instant::now());
        calls.update(apps.iter().flat_map(|a| (0..a.2).map(move |i| note(a, i))).collect(), Instant::now());
        let b = std::mem::ManuallyDrop::new(Bar {
            wins: vec![],
            tray: None,
            away: Away::nothing(),
            top: false,
            mode: BarMode::Reserve,
            windows: Windows::default(),
            groups,
            order: vec![],
            seen: vec![],
            recent: HashMap::new(),
            flashing: HashSet::new(),
            notes: None,
            calls,
            hops: HashMap::new(),
            front: 1,
            infos: HashMap::new(),
            asked: HashSet::new(),
            ask: channel().0,
            answers: Answers::default(),
            state,
            peeked: None,
        });
        b.draw(x, c, &w);
        std::mem::forget(w); // it has no real windows to destroy
    }
}

fn battery(percent: u8, charging: bool) -> char {
    let n = (percent as u32 / 10).min(10);
    let code = match (charging, n) {
        (false, 10) => 0xE83F,
        (false, n) => 0xE850 + n,
        (true, 10) => 0xEA93,
        (true, 9) => 0xE83E,
        (true, n) => 0xE85A + n,
    };
    char::from_u32(code).unwrap_or('\u{E83F}')
}

impl Win {
    /// Tells Windows about the bar, and in `Reserve` mode asks for space of its own.
    fn register(&mut self, top: bool, mode: BarMode) {
        let mut d = appbar(self.hwnd, top, self.area);
        // SAFETY: valid structure and our own window.
        unsafe {
            if !self.registered {
                SHAppBarMessage(ABM_NEW, &mut d);
                self.registered = true;
            }
            if mode == BarMode::Reserve {
                let h = (STRIP * self.scale).round() as i32;
                if top {
                    d.rc.bottom = d.rc.top + h
                } else {
                    d.rc.top = d.rc.bottom - h
                }
                SHAppBarMessage(ABM_SETPOS, &mut d);
            }
        }
    }

    fn present(&self, top: bool) {
        let Some(c) = &self.canvas else { return };
        let away = ((1.0 - self.shown) * STRIP * c.scale) as i32;
        let y = if top { self.area.top - away } else { self.area.bottom - c.h + away };
        c.present(self.hwnd, self.area.left, y, self.shown);
    }
}

impl Drop for Win {
    fn drop(&mut self) {
        // SAFETY: our own windows, created on this thread.
        unsafe {
            if self.registered {
                SHAppBarMessage(ABM_REMOVE, &mut appbar(self.hwnd, false, self.area));
            }
            let _ = DestroyWindow(self.hwnd);
            let _ = DestroyWindow(self.edge);
        }
    }
}
