//! Windows, input and the tray icon. Everything here runs on one thread and never blocks.

pub mod banner;
pub mod bar;
pub mod board;
pub mod field;
pub mod gfx;
pub mod hub;
pub mod loader;
pub mod menu;
pub mod news;
pub mod panel;
pub mod peek;
mod pictures;
pub mod planner;
pub mod pop;
pub mod preview;
pub mod search;
pub mod settings;

use crate::config::{self, Config, Pin};
use crate::discord::Discord;
use crate::engine::{Engine, MSG_HEARD, MSG_IMAGES, MSG_NEWS, MSG_RESULTS, MSG_STATUS, MSG_SYSTEM, MSG_UPDATE, Notify, Target};
use crate::rec::setup::Setup;
use crate::rec::ui as rec;
use crate::sys::clipboard::Clipboard;
use crate::sys::drag::{self, Dropped};
use crate::sys::notes::{Heard, Note};
use crate::sys::winkey::WinKey;
use crate::sys::{self, State, System, taskbar};
use crate::text::{set_lang, t, wide};
use crate::update;
use banner::Banner;
use bar::Bar;
use board::Board;
use gfx::*;
use hub::{Countdown, Hub, Page};
use loader::Loader;
use menu::{Item, Menu, Tip};
use news::News;
use panel::Panel;
use peek::Peek;
use planner::Planner;
use pop::{Place, Pop, Space};
use search::Search;
use settings::Settings;
use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const MSG_TRAY: u32 = WM_APP + 10;
const MSG_DEACTIVATED: u32 = WM_APP + 11;
const MSG_DRAG: u32 = WM_APP + 14;
/// Files were dragged to the edge of the screen.
const MSG_FILES: u32 = WM_APP + 15;
/// Sent by a second copy of the program: wParam 0 search, 1 quick settings, 2 quit, 3 settings.
pub const MSG_COMMAND: u32 = WM_APP + 12;
pub const MSG_APPBAR: u32 = WM_APP + 13;
pub const MAIN_CLASS: PCWSTR = w!("ZackMain");
const POP_CLASS: PCWSTR = w!("ZackWindow");

const TIMER_ANIMATE: usize = 1;
const TIMER_BLINK: usize = 2;
const TIMER_SECOND: usize = 3;
/// Watches where the mouse is while something waits to slide away.
const TIMER_WATCH: usize = 4;
const TIMER_MINUTE: usize = 5;
const TIMER_GLASS: usize = 6;
const TIMER_WINDOWS: usize = 7;
const TIMER_SOUND: usize = 8;
const TIMER_UPDATE: usize = 9;
/// The next line of the lyrics is due.
const TIMER_LINE: usize = 10;
/// The mouse has rested on an icon in the bar.
const TIMER_PEEK: usize = 11;

const HOT_SEARCH: i32 = 1;
const HOT_PANEL: i32 = 2;
/// Win and a key that no keyboard has, sent by the keyboard hook in place of the Windows key.
const HOT_WIN: i32 = 3;
/// Choosing an area for the recorder.
const HOT_AREA: i32 = 4;

/// What all windows share.
pub struct Ctx {
    pub gfx: Gfx,
    pub engine: Arc<Engine>,
    pub system: System,
    pub config: Config,
    /// `None` while the user does not want it.
    pub clipboard: Option<Clipboard>,
    /// `None` until the user wants it and has an application for it.
    pub discord: Option<Discord>,
    pub timer: Cell<Countdown>,
    pub caret_on: Cell<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Which {
    Search,
    Panel,
    Settings,
    Hub,
    /// The hub with this page in front.
    Page(Page),
    Planner,
    Loader,
    Board,
    /// A program of its own: a camera driver that crashes must not take the taskbar with it.
    Recorder,
    Menu,
    Tip,
    /// The open windows of an app in the bar.
    Peek,
    /// A newer version is there.
    News,
    /// What a program has just said.
    Banner,
}
impl Which {
    const WINDOWS: [Which; 12] = [
        Which::Search,
        Which::Panel,
        Which::Settings,
        Which::Hub,
        Which::Planner,
        Which::Loader,
        Which::Board,
        Which::Menu,
        Which::Tip,
        Which::Peek,
        Which::News,
        Which::Banner,
    ];
    pub fn icon(self) -> char {
        match self {
            Which::Panel => '\u{E9E9}',
            Which::Settings => '\u{E713}',
            Which::Hub => Page::Music.icon(),
            Which::Page(p) => p.icon(),
            Which::Planner => '\u{E787}',
            Which::Loader => '\u{E896}',
            Which::Board => '\u{EE56}',
            Which::Recorder => '\u{E714}',
            _ => '\u{E721}',
        }
    }
}

/// Something a menu entry or a click in the bar does.
#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Front(isize),
    Minimize(isize),
    Close(Vec<isize>),
    /// `app:<id>`, a file, or a program Windows knows by name.
    Start(String),
    Pin(Pin),
    Unpin(String),
    Open(Which),
    Peek,
    /// The program that sent this to the front.
    Sender(Note),
    /// The icons of other programs, over or under this point.
    Icons(Place),
    Notifications,
    Quit,
}

/// What a window wants the program to do after an input.
#[derive(PartialEq)]
pub enum Do {
    Nothing,
    Paint,
    Close,
    Open(Which),
    Settings(Box<Config>),
    /// Shortcuts pause while a new one is being recorded.
    Record(bool),
    Rebuild,
    Uninstall,
    /// The timer has changed.
    Timer,
    Menu(Vec<Item>, Place),
    Act(Act),
    /// The user pulls this file out of the window.
    Drag(String),
    /// Installer only: the choices, and whether to start with Windows.
    Install(Box<Config>, bool),
}

pub trait View {
    fn pop(&self) -> &Pop;
    fn pop_mut(&mut self) -> &mut Pop;
    fn height(&self) -> f32;
    fn draw(&self, c: &Ctx, height: f32);
    fn opened(&mut self, _: &Ctx) {}
    fn closed(&mut self) {}
    fn on_key(&mut self, _: &Ctx, vk: u32, _ctrl: bool, _shift: bool) -> Do {
        if vk == VK_ESCAPE.0 as u32 { Do::Close } else { Do::Nothing }
    }
    fn on_char(&mut self, _: &Ctx, _: char) -> Do {
        Do::Nothing
    }
    fn on_move(&mut self, c: &Ctx, x: f32, y: f32) -> Do;
    fn on_click(&mut self, c: &Ctx, x: f32, y: f32) -> Do;
    fn on_release(&mut self, _: &Ctx, _x: f32, _y: f32) -> Do {
        Do::Nothing
    }
    fn on_wheel(&mut self, _: &Ctx, _x: f32, _y: f32, _up: bool) -> Do {
        Do::Nothing
    }
    fn on_drop(&mut self, _: &Ctx, _: Vec<String>, _x: f32, _y: f32) -> Do {
        Do::Nothing
    }
    fn on_state(&mut self, _: &Ctx, _: State) -> Do {
        Do::Nothing
    }
    /// Work done in the background has finished.
    fn on_news(&mut self, _: &Ctx) -> Do {
        Do::Nothing
    }
    /// Once a second while the window is open.
    fn on_tick(&mut self, _: &Ctx) -> Do {
        Do::Nothing
    }
    /// A text field is active, so the caret blinks.
    fn typing(&self) -> bool {
        false
    }
    /// The next key press is a new shortcut.
    fn recording(&self) -> bool {
        false
    }
    /// Pressing here moves the window.
    fn draggable(&self, _x: f32, _y: f32) -> bool {
        false
    }
}

struct Views {
    search: Search,
    panel: Panel,
    settings: Settings,
    hub: Hub,
    planner: Planner,
    loader: Loader,
    board: Board,
    menu: Menu,
    tip: Tip,
    peek: Peek,
    news: News,
    banner: Banner,
}
impl Views {
    fn get(&mut self, w: Which) -> &mut dyn View {
        match w {
            // The recorder never gets here, see `App::open`.
            Which::Search | Which::Recorder => &mut self.search,
            Which::Panel => &mut self.panel,
            Which::Settings => &mut self.settings,
            Which::Hub | Which::Page(_) => &mut self.hub,
            Which::Planner => &mut self.planner,
            Which::Loader => &mut self.loader,
            Which::Board => &mut self.board,
            Which::Menu => &mut self.menu,
            Which::Tip => &mut self.tip,
            Which::Peek => &mut self.peek,
            Which::News => &mut self.news,
            Which::Banner => &mut self.banner,
        }
    }
    fn find(&mut self, h: HWND) -> Option<Which> {
        Which::WINDOWS.into_iter().find(|w| self.get(*w).pop().hwnd == h)
    }
    fn open(&mut self) -> Vec<Which> {
        Which::WINDOWS.into_iter().filter(|w| self.get(*w).pop().is_open()).collect()
    }
}

struct App {
    main: HWND,
    ctx: Ctx,
    views: Views,
    bar: Option<Bar>,
    win_key: Option<WinKey>,
    /// Strips at the top middle of each monitor that open the hub.
    notch: Vec<HWND>,
    tracking: Option<HWND>,
    last_mouse: LPARAM,
    high_surrogate: u16,
    hub_left: Option<Instant>,
    /// Only while the user wants to see what notifications say.
    heard: Option<Heard>,
    /// Where the banner is without the hub: its middle and upper edge in pixels.
    banner_home: (i32, i32),
    /// Dropped right on the edge of the screen.
    dropped: Dropped,
    /// The file that is being pulled out of the shelf.
    dragged: Option<String>,
    outcome: Option<(Config, bool)>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

impl App {
    fn timer(&self, id: usize, ms: Option<u32>) {
        // SAFETY: timers of our own window.
        unsafe {
            match ms {
                Some(ms) => {
                    SetTimer(Some(self.main), id, ms, None);
                }
                None => {
                    let _ = KillTimer(Some(self.main), id);
                }
            }
        }
    }

    fn paint(&mut self, w: Which) {
        let v = self.views.get(w);
        let p = v.pop();
        if let Some(c) = &p.canvas {
            c.begin(p.top());
            v.draw(&self.ctx, p.height);
            c.finish();
            p.present();
        }
        if w == Which::Hub {
            self.timer(TIMER_LINE, self.views.hub.next_line(&self.ctx));
        }
    }
    fn paint_bar(&mut self) {
        if let Some(b) = &mut self.bar {
            b.paint(&self.ctx);
        }
    }

    fn space(&self) -> Space {
        self.bar.as_ref().map(|b| b.space()).unwrap_or_default()
    }

    fn open(&mut self, w: Which) {
        let page = match w {
            Which::Page(p) => Some(p),
            Which::Hub if self.ctx.timer.get().active => Some(Page::Timer),
            _ => None, // the hub stays where it was
        };
        let w = if page.is_some() { Which::Hub } else { w };
        if let Some(p) = page {
            self.views.hub.turn_to(&self.ctx, p);
        }
        // Popups replace each other; ordinary windows stay, and news disturb nobody.
        for o in self.views.open() {
            if o != w && w != Which::News && !self.views.get(o).pop().sticky {
                self.close(o);
            }
        }
        if w == Which::Recorder {
            return rec::open(rec::Ask::Area);
        }
        let space = self.space();
        let v = self.views.get(w);
        if !v.pop().is_open() {
            let h = v.height();
            v.pop_mut().open(&self.ctx.gfx, h, space);
            v.opened(&self.ctx);
            let h = v.height();
            v.pop_mut().height = h;
        }
        let hwnd = v.pop().hwnd;
        let quiet = matches!(w, Which::Tip | Which::News) || (w == Which::Hub && self.views.hub.hovering);
        self.paint(w);
        show(hwnd, !quiet);
        self.ctx.caret_on.set(true);
        self.timer(TIMER_ANIMATE, Some(10));
        self.schedule();
    }

    /// Starts and stops the timers that depend on what is open.
    fn schedule(&mut self) {
        let open = self.views.open();
        let typing = open.iter().any(|w| self.views.get(*w).typing());
        self.timer(TIMER_BLINK, typing.then_some(530));
        let ticking = open.iter().any(|w| {
            use Which::*;
            !matches!(w, Search | Menu | Tip | Peek | Settings | Board | Planner | News)
        });
        self.timer(TIMER_SECOND, (ticking || self.ctx.timer.get().running()).then_some(1000));
        let watch = self.bar.as_ref().is_some_and(|b| b.needs_watching())
            || (self.views.hub.hovering && self.views.hub.pop.is_open())
            || self.views.peek.pop.is_open();
        self.timer(TIMER_WATCH, watch.then_some(120));
    }

    fn close(&mut self, w: Which) {
        let v = self.views.get(w);
        if v.pop().is_open() {
            let recording = v.recording();
            v.closed();
            v.pop_mut().close();
            if w == Which::Search {
                self.ctx.engine.set_visible(false);
            }
            if recording {
                self.register_keys();
            }
            if w == Which::Settings && self.views.settings.setup {
                // SAFETY: ends the message loop of the installer.
                unsafe { PostQuitMessage(0) };
            }
            if w == Which::Hub && self.views.banner.pop.is_open() {
                self.timer(TIMER_ANIMATE, Some(10)); // the banner moves up
            }
            self.schedule();
        }
    }

    fn toggle(&mut self, w: Which) {
        let p = self.views.get(w).pop();
        // A click on the bar first takes the focus away, which already closed the popup.
        if p.is_open() && !p.sticky {
            self.close(w)
        } else if p.closed.elapsed() > Duration::from_millis(250) {
            self.open(w)
        }
    }

    fn animate(&mut self) {
        let mut busy = false;
        for w in self.views.open() {
            let v = self.views.get(w);
            let to = v.height();
            let (grew, more) = v.pop_mut().step(to);
            if grew {
                self.paint(w)
            } else if more || !v.pop().sticky {
                v.pop().present()
            }
            busy |= more;
        }
        busy |= self.move_banner();
        if let Some(b) = &mut self.bar {
            busy |= b.animate();
            if b.hopping() {
                b.paint(&self.ctx);
                busy = true;
            }
        }
        if !busy {
            self.views.peek.settle();
            self.timer(TIMER_ANIMATE, None);
        }
    }

    /// Runs `f` on a window and does what it asks for.
    fn with(&mut self, w: Which, f: impl FnOnce(&mut dyn View, &Ctx) -> Do) {
        let d = f(self.views.get(w), &self.ctx);
        self.carry_out(w, d);
    }

    fn carry_out(&mut self, w: Which, d: Do) {
        match d {
            Do::Nothing => {}
            Do::Paint => {
                self.ctx.caret_on.set(true);
                self.timer(TIMER_ANIMATE, Some(10));
                self.paint(w);
                self.schedule();
            }
            Do::Close => self.close(w),
            Do::Open(o) => self.open(o),
            Do::Record(on) => {
                self.release_keys();
                if !on {
                    self.register_keys();
                }
                self.paint(w);
            }
            Do::Uninstall => {
                self.close(w);
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).arg("--uninstall").spawn();
                }
            }
            Do::Rebuild => {
                self.ctx.engine.request_rebuild();
                self.close(w);
            }
            Do::Timer => {
                self.schedule();
                self.paint(w);
                self.paint_bar();
            }
            Do::Settings(c) => {
                self.apply(*c);
                self.timer(TIMER_ANIMATE, Some(10));
                self.paint(w);
            }
            Do::Menu(items, at) => {
                self.close(Which::Menu);
                self.close(Which::Tip);
                self.views.menu.fill(&self.ctx.gfx, items, at);
                self.open(Which::Menu);
            }
            Do::Act(a) => {
                if matches!(w, Which::Menu | Which::Banner) || (w == Which::Peek && matches!(a, Act::Front(_))) {
                    self.close(w);
                }
                self.act(a);
            }
            Do::Drag(file) => {
                self.dragged = Some(file);
                // Windows takes over the mouse until the button is released, so this has to wait
                // until nobody is using `APP`.
                // SAFETY: our own window.
                unsafe {
                    let _ = PostMessageW(Some(self.main), MSG_DRAG, WPARAM(0), LPARAM(0));
                }
            }
            Do::Install(c, autostart) => {
                self.outcome = Some((*c, autostart));
                self.close(w);
            }
        }
    }

    fn act(&mut self, a: Act) {
        use sys::windows::{activate, close, minimize};
        match a {
            Act::Front(h) => activate(h),
            Act::Minimize(h) => minimize(h),
            Act::Close(list) => list.into_iter().for_each(close),
            Act::Start(s) => {
                let target =
                    s.strip_prefix("app:").map_or_else(|| Target::File(sys::windows::current(&s)), |id| Target::App(id.to_owned()));
                sys::shell::open(&target);
            }
            Act::Open(w) => self.open(w),
            Act::Sender(n) => {
                if let Some(h) = sys::windows::window_of(&n) {
                    activate(h);
                } else {
                    sys::shell::open(&Target::App(n.app));
                }
            }
            Act::Notifications => taskbar::press(&[VK_LWIN, VK_N]),
            Act::Peek => {
                if let Some(b) = &mut self.bar {
                    b.peek();
                    self.timer(TIMER_ANIMATE, Some(10));
                    self.schedule();
                }
            }
            Act::Icons(at) => {
                if let Some(b) = &mut self.bar {
                    b.icons(at);
                    self.schedule();
                }
            }
            // SAFETY: ends our message loop.
            Act::Quit => unsafe { PostQuitMessage(0) },
            Act::Pin(p) => {
                self.ctx.config.pins.get_or_insert_default().push(p);
                self.pins_changed();
            }
            Act::Unpin(key) => {
                self.ctx.config.pins.get_or_insert_default().retain(|p| p.key != key);
                self.pins_changed();
            }
        }
    }

    fn pins_changed(&mut self) {
        self.views.settings.draft.pins = self.ctx.config.pins.clone();
        let _ = config::save(&self.ctx.config);
        self.refresh_bar();
    }

    fn refresh_bar(&mut self) {
        if let Some(b) = &mut self.bar
            && b.refresh(&self.ctx)
        {
            b.paint(&self.ctx);
        }
        self.renew_peek();
    }

    // ---- preview of open windows ----

    /// Shows the windows of the app that the mouse points at.
    fn peek(&mut self) {
        self.timer(TIMER_PEEK, None);
        let busy = |w: &Which| !matches!(w, Which::Tip | Which::Peek);
        if self.views.open().into_iter().any(|w| busy(&w) && !self.views.get(w).pop().sticky) {
            return;
        }
        let Some((key, at)) = self.bar.as_ref().and_then(|b| b.pointed(&self.ctx)) else { return };
        if !self.views.peek.pop.is_open() || self.views.peek.key != key {
            self.fill_peek(&key, at);
        }
    }
    fn fill_peek(&mut self, key: &str, at: Place) {
        let Some(b) = &self.bar else { return };
        let (cards, icon, space) = (b.cards(key), b.icon_of(key), b.space());
        if cards.is_empty() {
            return self.close(Which::Peek);
        }
        self.views.peek.show(&self.ctx.gfx, key, cards, icon, at, space);
        let hwnd = self.views.peek.pop.hwnd;
        self.paint(Which::Peek);
        show(hwnd, false);
        self.timer(TIMER_ANIMATE, Some(10));
        self.schedule();
    }
    /// Windows were opened, closed or renamed while their preview is on screen.
    fn renew_peek(&mut self) {
        let Some(b) = self.bar.as_ref().filter(|_| self.views.peek.pop.is_open()) else { return };
        let key = self.views.peek.key.clone();
        let cards = b.cards(&key);
        match self.views.peek.renew(&cards) {
            Some(true) => self.paint(Which::Peek),
            Some(false) => {}
            None => {
                let peek = &self.views.peek;
                // The icon may have moved as well.
                let over = || b.pointed(&self.ctx).filter(|p| p.0 == key).map(|p| p.1);
                let at = peek.place_for(cards.len()).or_else(over).unwrap_or(peek.pop.place);
                self.fill_peek(&key, at);
                self.views.peek.hold();
            }
        }
    }

    fn apply_discord(&mut self, old: Option<&Config>) {
        let c = &self.ctx.config;
        if old.is_none_or(|o| (o.discord, &o.discord_id) != (c.discord, &c.discord_id)) {
            let id = Some(&c.discord_id).filter(|i| c.discord && !i.is_empty());
            self.ctx.discord = id.and_then(|i| Discord::start(i, Notify::new(self.main)));
        }
    }

    // ---- banner ----

    fn apply_banner(&mut self) {
        let on = self.ctx.config.banner;
        if on != self.heard.is_some() {
            self.heard = on.then(|| Heard::start(Notify::new(self.main))).flatten();
        }
        if !on {
            self.close(Which::Banner);
        }
    }

    /// Shows what has come in, but never in front of a game or a film.
    fn announce(&mut self) {
        let new = self.heard.as_ref().map(Heard::take).unwrap_or_default();
        if new.is_empty() || sys::windows::fullscreen_monitor().is_some() {
            return;
        }
        self.views.banner.add(&self.ctx.gfx, new);
        if !self.views.banner.pop.is_open() {
            let space = self.space();
            let (area, scale) = self.views.banner.pop.room(space);
            self.banner_home = ((area.left + area.right) / 2, area.top + ((space.top + 10.0) * scale) as i32);
            let (x, y) = self.below_hub().unwrap_or(self.banner_home);
            let b = &mut self.views.banner;
            let h = b.height();
            b.pop.place = Place::Point(x, y, false);
            b.pop.open(&self.ctx.gfx, h, space);
            show(b.pop.hwnd, false);
        }
        self.paint(Which::Banner);
        self.timer(TIMER_ANIMATE, Some(10));
        self.schedule();
    }

    /// The middle of the lower edge of the open hub, and a little room.
    fn below_hub(&self) -> Option<(i32, i32)> {
        let p = &self.views.hub.pop;
        let c = p.canvas.as_ref()?;
        Some((p.at.0 + c.w / 2, p.at.1 + ((MARGIN + p.height + 10.0) * c.scale) as i32))
    }

    /// Makes room for the hub or takes the room back. True while there is some way left.
    fn move_banner(&mut self) -> bool {
        let (x, y) = self.below_hub().unwrap_or(self.banner_home);
        let b = &mut self.views.banner;
        let Some(c) = b.pop.canvas.as_ref().filter(|_| !b.held) else { return false };
        let to = (x - c.w / 2, y - (MARGIN * c.scale).round() as i32);
        let way = |from: i32, to: i32| if (to - from).abs() < 3 { to } else { from + ((to - from) as f32 * 0.42) as i32 };
        let at = (way(b.pop.at.0, to.0), way(b.pop.at.1, to.1));
        if at == b.pop.at {
            return false;
        }
        b.pop.at = at;
        if at == to {
            b.pop.renew_glass();
            self.paint(Which::Banner);
        } else {
            b.pop.present();
        }
        at != to
    }

    // ---- settings ----

    /// Registers the shortcuts and returns what they ended up as.
    fn register_keys(&mut self) -> (Option<String>, Option<String>) {
        self.release_keys();
        let c = &self.ctx.config;
        let s = register_hotkey(self.main, HOT_SEARCH, &c.search_hotkey, "ctrl+shift+space");
        let p = register_hotkey(self.main, HOT_PANEL, &c.panel_hotkey, "ctrl+shift+f12");
        let taken = if s.as_deref() != Some(&c.search_hotkey) { Some(0) } else { (p.as_deref() != Some(&c.panel_hotkey)).then_some(1) };
        self.views.settings.set_taken(taken);
        if self.ctx.config.recorder {
            let k = Setup::load().pick_key;
            self.views.settings.area_key = register_hotkey(self.main, HOT_AREA, &k, &k);
        }
        (s, p)
    }
    fn release_keys(&self) {
        // SAFETY: shortcuts of our own window.
        unsafe {
            let _ = UnregisterHotKey(Some(self.main), HOT_SEARCH);
            let _ = UnregisterHotKey(Some(self.main), HOT_PANEL);
            let _ = UnregisterHotKey(Some(self.main), HOT_AREA);
        }
    }

    fn apply_win_key(&mut self) {
        self.win_key = None;
        // SAFETY: a shortcut of our own window.
        unsafe {
            let _ = UnregisterHotKey(Some(self.main), HOT_WIN);
            if !self.ctx.config.win_key {
                return;
            }
            // Keys no keyboard has. Other programs use some of them for the same trick.
            let mut keys = (VK_F13.0..=VK_F24.0).rev().map(VIRTUAL_KEY);
            let free = keys.find(|k| RegisterHotKey(Some(self.main), HOT_WIN, MOD_WIN | MOD_NOREPEAT, k.0 as u32).is_ok());
            self.win_key = free.and_then(WinKey::new);
        }
    }

    fn apply_bar(&mut self) {
        self.bar = None; // brings the Windows taskbar back
        if self.ctx.config.bar {
            if self.ctx.config.pins.is_none() {
                self.ctx.config.pins = Some(sys::windows::windows_pins());
                let _ = config::save(&self.ctx.config);
            }
            self.bar = Bar::new(&self.ctx, self.main).ok();
        }
        // SAFETY: asks Windows to tell the main window about other windows, or to stop.
        unsafe {
            if self.bar.is_some() {
                let _ = RegisterShellHookWindow(self.main);
                self.timer(TIMER_ANIMATE, Some(10));
                self.timer(TIMER_GLASS, Some(700)); // other windows need a moment to make room
                self.timer(TIMER_MINUTE, Some(ms_to_next_minute()));
            } else {
                let _ = DeregisterShellHookWindow(self.main);
                self.timer(TIMER_MINUTE, None);
            }
        }
        self.apply_notch();
        self.schedule();
    }

    /// Switching it off forgets everything.
    fn apply_clipboard(&mut self) {
        let on = self.ctx.config.clipboard;
        if on != self.ctx.clipboard.is_some() {
            self.ctx.clipboard = on.then(|| Clipboard::start(Notify::new(self.main)));
        }
    }

    fn apply_notch(&mut self) {
        // SAFETY: windows of this thread.
        unsafe {
            self.notch.drain(..).for_each(|h| {
                drag::unwatch(h);
                let _ = DestroyWindow(h);
            });
            let c = &self.ctx.config;
            if !c.notch || (c.bar && c.bar_top) {
                return;
            }
            for (m, r) in bar::monitors() {
                let ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
                let Ok(h) = create_window("Zack Edge", ex) else { continue };
                let w = (320.0 * pop::scale_of(windows::Win32::Graphics::Gdi::HMONITOR(m as *mut _))) as i32;
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), 1, LWA_ALPHA);
                let x = (r.left + r.right - w) / 2;
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, r.top, w, 2, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                drag::watch(h, Notify::new(self.main), MSG_FILES, self.dropped.clone());
                self.notch.push(h);
            }
        }
    }

    fn apply(&mut self, new: Config) {
        let old = std::mem::replace(&mut self.ctx.config, new);
        let new = self.ctx.config.clone();
        set_lang(new.lang);
        let _ = config::save(&new);
        self.views.settings.draft = new.clone();
        self.apply_clipboard();
        self.apply_banner();
        self.apply_discord(Some(&old));
        self.ctx.engine.recorder.store(new.recorder, Relaxed);
        if old.recorder && !new.recorder {
            rec::tell(rec::Ask::Quit);
        }
        if self.views.hub.pop.is_open() {
            self.views.hub.refresh(&self.ctx);
        }
        self.register_keys();
        if !old.updates && new.updates {
            update::forget_skipped();
            self.look_for_updates();
        }
        if old.win_key != new.win_key {
            self.apply_win_key();
        }
        if (old.bar, old.bar_top, old.bar_mode) != (new.bar, new.bar_top, new.bar_mode) {
            self.apply_bar();
            self.views.settings.draft.pins = self.ctx.config.pins.clone();
        } else {
            self.apply_notch();
            if let Some(b) = &mut self.bar {
                b.watch_notes(&self.ctx, self.main);
            }
            self.paint_bar();
        }
    }

    // ---- once in a while ----

    fn look_for_updates(&mut self) {
        self.timer(TIMER_UPDATE, Some(update::EVERY.as_millis() as u32));
        if self.ctx.config.updates && !self.views.news.busy() {
            update::look(self.views.news.found.clone(), Notify::new(self.main), MSG_UPDATE);
        }
    }
    /// There is a new version. Says so above the bar, but never in front of a game, a film or the quick settings.
    fn offer_update(&mut self) {
        if sys::windows::fullscreen_monitor().is_some() || self.views.panel.pop.is_open() {
            return self.timer(TIMER_UPDATE, Some(update::SOON.as_millis() as u32));
        }
        self.open(Which::News);
    }

    fn second(&mut self) {
        for w in self.views.open() {
            match self.views.get(w).on_tick(&self.ctx) {
                Do::Paint => {
                    self.timer(TIMER_ANIMATE, Some(10));
                    self.paint(w);
                }
                Do::Close => self.close(w),
                _ => {}
            }
        }
        let timer = self.ctx.timer.get();
        if timer.over() {
            self.ctx.timer.set(Countdown::default());
            tray_icon(self.main, NIM_MODIFY, Some(t("Time is up")));
            // SAFETY: plays the sound the user has chosen for alarms.
            unsafe {
                let _ = PlaySoundW(w!("Notification.Looping.Alarm"), None, SND_ALIAS | SND_ASYNC);
            }
            self.timer(TIMER_SOUND, Some(6000)); // ends the sound
            self.open(Which::Page(Page::Timer));
        }
        if timer.active {
            self.paint_bar();
        }
        self.schedule();
    }

    fn watch(&mut self) {
        let keep = self.views.open().iter().any(|w| !self.views.get(*w).pop().sticky && *w != Which::Tip);
        if let Some(b) = &mut self.bar {
            b.watch(&self.ctx, keep);
            self.timer(TIMER_ANIMATE, Some(10));
        }
        if self.views.hub.hovering && self.views.hub.pop.is_open() {
            let mut p = POINT::default();
            let mut r = RECT::default();
            // SAFETY: valid out pointers.
            unsafe {
                let _ = GetCursorPos(&mut p);
                let _ = GetWindowRect(self.views.hub.pop.hwnd, &mut r);
            }
            let hub = &self.views.hub.pop;
            let tall = hub.canvas.as_ref().map_or(0.0, |c| (hub.height + 2.0 * MARGIN) * c.scale) as i32;
            let inside = p.x > r.left && p.x < r.right && p.y < r.top + tall && p.y >= r.top;
            if inside {
                self.hub_left = None;
            } else if self.hub_left.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(350) {
                self.close(Which::Hub);
            }
        }
        if self.views.peek.pop.is_open() {
            let mut p = POINT::default();
            let mut r = RECT::default();
            // SAFETY: valid out pointers.
            unsafe {
                let _ = GetCursorPos(&mut p);
                let _ = GetWindowRect(self.views.peek.pop.hwnd, &mut r);
            }
            let inside = p.x > r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
            let peek = &mut self.views.peek;
            let on_icon = self.bar.as_ref().and_then(|b| b.pointed(&self.ctx)).is_some_and(|b| b.0 == peek.key);
            if peek.is_over(inside || on_icon) {
                self.close(Which::Peek);
            }
        }
        self.schedule();
    }

    /// Another program opened, closed or activated a window.
    fn on_shell(&mut self, code: u32, hwnd: isize) {
        const FLASH: u32 = HSHELL_REDRAW | HSHELL_HIGHBIT;
        let Some(b) = &mut self.bar else { return };
        match code {
            FLASH => {
                if b.flash(hwnd) {
                    b.paint(&self.ctx);
                    self.timer(TIMER_ANIMATE, Some(10));
                    self.renew_peek();
                }
            }
            HSHELL_WINDOWCREATED
            | HSHELL_WINDOWDESTROYED
            | HSHELL_WINDOWACTIVATED
            | HSHELL_REDRAW
            | HSHELL_WINDOWREPLACED
            | HSHELL_MONITORCHANGED
            | 0x8004
            | 0x35
            | 0x36 => {
                if code == HSHELL_WINDOWCREATED {
                    b.forget(hwnd);
                }
                // A burst of messages leads to one refresh.
                self.timer(TIMER_WINDOWS, Some(40));
            }
            _ => {}
        }
    }

    // ---- messages ----

    fn message(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        if let Some(on) = self.views.find(hwnd) {
            return self.view_message(on, hwnd, msg, w, l);
        }
        if self.notch.contains(&hwnd) {
            if msg == WM_MOUSEMOVE && !self.views.hub.pop.is_open() && sys::windows::fullscreen_monitor().is_none() {
                self.views.hub.hovering = true;
                self.hub_left = None;
                self.open(Which::Hub);
            }
            return false;
        }
        if let Some(i) = self.bar.as_ref().and_then(|b| b.owns(hwnd)) {
            return self.bar_message(i, hwnd, msg, w, l);
        }
        match msg {
            WM_HOTKEY if w.0 as i32 == HOT_PANEL => self.toggle(Which::Panel),
            WM_HOTKEY if w.0 as i32 == HOT_AREA => self.open(Which::Recorder),
            WM_HOTKEY => self.toggle(Which::Search),
            MSG_COMMAND if w.0 == 0 => self.open(Which::Search),
            MSG_COMMAND if w.0 == 1 => self.open(Which::Panel),
            MSG_COMMAND if w.0 == 3 => self.open(Which::Settings),
            MSG_COMMAND if w.0 == crate::install::KEYS_OFF => self.release_keys(),
            MSG_COMMAND if w.0 == crate::install::KEYS_ON => {
                self.register_keys();
            }
            MSG_TRAY if l.0 as u32 & 0xffff == WM_LBUTTONUP => self.toggle(Which::Panel),
            MSG_DEACTIVATED => {
                // SAFETY: plain query.
                if unsafe { GetForegroundWindow() }.0 as usize != w.0
                    && let Some(v) = self.views.find(HWND(w.0 as *mut _))
                    && !self.views.get(v).pop().sticky
                    && v != Which::Peek
                // goes away with the mouse
                {
                    self.close(v);
                }
            }
            MSG_RESULTS => {
                if let Some(r) = self.ctx.engine.take_results()
                    && self.views.search.pop.is_open()
                {
                    self.views.search.on_results(&self.ctx, r);
                    self.timer(TIMER_ANIMATE, Some(10));
                    self.paint(Which::Search);
                }
            }
            MSG_IMAGES if self.views.search.pop.is_open() => {
                self.views.search.on_images(&self.ctx);
                self.paint(Which::Search);
            }
            MSG_STATUS if self.views.search.pop.is_open() => {
                self.views.search.refresh(&self.ctx);
                self.paint(Which::Search);
            }
            MSG_SYSTEM => {
                let s = self.ctx.system.state.lock().unwrap().clone();
                for v in self.views.open() {
                    if self.views.get(v).on_state(&self.ctx, s.clone()) == Do::Paint {
                        self.timer(TIMER_ANIMATE, Some(10));
                        self.paint(v);
                    }
                }
                if let Some(b) = &mut self.bar {
                    b.on_state(s);
                    b.paint(&self.ctx);
                }
            }
            MSG_FILES => {
                let files = std::mem::take(&mut *self.dropped.lock().unwrap());
                if !self.views.hub.pop.is_open() {
                    self.views.hub.hovering = true;
                    self.hub_left = None;
                    self.open(Which::Page(Page::Files));
                }
                self.with(Which::Hub, |v, c| v.on_drop(c, files, 0.0, 0.0));
            }
            MSG_UPDATE => self.offer_update(),
            MSG_HEARD => self.announce(),
            MSG_NEWS => {
                for v in self.views.open() {
                    if self.views.get(v).on_news(&self.ctx) == Do::Paint {
                        self.timer(TIMER_ANIMATE, Some(10));
                        self.paint(v);
                    }
                }
                if let Some(b) = &mut self.bar
                    && b.on_news(&self.ctx)
                {
                    b.paint(&self.ctx);
                    self.timer(TIMER_ANIMATE, Some(10));
                }
            }
            WM_TIMER => match w.0 {
                TIMER_ANIMATE => self.animate(),
                TIMER_BLINK => {
                    self.ctx.caret_on.set(!self.ctx.caret_on.get());
                    for v in self.views.open() {
                        if self.views.get(v).typing() {
                            self.paint(v);
                        }
                    }
                }
                TIMER_SECOND => self.second(),
                TIMER_WATCH => self.watch(),
                TIMER_MINUTE => {
                    self.timer(TIMER_MINUTE, Some(ms_to_next_minute()));
                    self.ctx.system.send(sys::Cmd::Refresh); // ends in MSG_SYSTEM, which paints
                }
                TIMER_GLASS => {
                    self.timer(TIMER_GLASS, None);
                    if let Some(b) = &mut self.bar {
                        b.renew_glass(&self.ctx);
                    }
                }
                TIMER_UPDATE => self.look_for_updates(),
                TIMER_LINE => self.paint(Which::Hub), // which sets the timer for the next one
                TIMER_PEEK => self.peek(),
                TIMER_WINDOWS => {
                    self.timer(TIMER_WINDOWS, None);
                    self.refresh_bar();
                    self.watch();
                }
                _ => {
                    self.timer(w.0, None);
                    // SAFETY: stops our own sound.
                    unsafe {
                        let _ = PlaySoundW(PCWSTR::null(), None, Default::default());
                    }
                }
            },
            WM_DISPLAYCHANGE => {
                for v in self.views.open() {
                    if !self.views.get(v).pop().sticky {
                        self.close(v);
                    }
                }
                if let Some(b) = &mut self.bar {
                    let _ = b.build(&self.ctx);
                    self.timer(TIMER_ANIMATE, Some(10));
                    self.timer(TIMER_GLASS, Some(900));
                }
                self.apply_notch();
                return false;
            }
            WM_SETTINGCHANGE if w.0 as u32 == SPI_SETDESKWALLPAPER.0 => {
                self.timer(TIMER_GLASS, Some(1200)); // wallpapers fade in
                return false;
            }
            _ if msg == shell_hook() => self.on_shell(w.0 as u32, l.0),
            _ if msg == taskbar_created() => {
                tray_icon(self.main, NIM_ADD, None);
                if let Some(b) = &mut self.bar {
                    b.renew(&self.ctx);
                    self.timer(TIMER_ANIMATE, Some(10));
                }
            }
            _ => return false,
        }
        true
    }

    fn track(&mut self, hwnd: HWND) {
        if self.tracking != Some(hwnd) {
            let mut t =
                TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            // SAFETY: valid structure.
            if unsafe { TrackMouseEvent(&mut t) }.is_ok() {
                self.tracking = Some(hwnd);
            }
        }
    }

    fn bar_message(&mut self, i: usize, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let Some(b) = &mut self.bar else { return false };
        let d = match msg {
            WM_MOUSEMOVE if b.is_edge(hwnd) => {
                b.reveal(&self.ctx, i);
                self.timer(TIMER_ANIMATE, Some(10));
                self.schedule();
                return true;
            }
            WM_MOUSEMOVE | WM_MOUSELEAVE => {
                let at = (msg == WM_MOUSEMOVE).then_some(l);
                let (paint, tip) = b.on_move(&self.ctx, i, at);
                let on_windows = b.pointed(&self.ctx).is_some();
                if at.is_some() {
                    self.track(hwnd)
                } else {
                    self.tracking = None
                }
                if paint {
                    self.close(Which::Tip);
                    // From one icon to the next there is no wait.
                    match on_windows {
                        true if self.views.peek.pop.is_open() => self.peek(),
                        true => self.timer(TIMER_PEEK, Some(300)),
                        false => self.timer(TIMER_PEEK, None),
                    }
                    if tip.is_some() {
                        self.close(Which::Peek);
                    }
                    if let Some((text, at)) = tip.filter(|_| !self.views.menu.pop.is_open()) {
                        let space = self.space();
                        let tip = &mut self.views.tip;
                        tip.fill(&self.ctx.gfx, &text, at);
                        let h = tip.pop.max_height;
                        tip.pop.open(&self.ctx.gfx, h, space);
                        let tip = tip.pop.hwnd;
                        self.paint(Which::Tip);
                        show(tip, false);
                        self.timer(TIMER_ANIMATE, Some(10));
                    }
                    self.paint_bar();
                }
                return true;
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => b.on_click(&self.ctx, i, l),
            WM_MBUTTONDOWN => b.on_middle(&self.ctx, i, l),
            WM_RBUTTONUP => b.on_right(&self.ctx, i, l),
            WM_MOUSEWHEEL => {
                if b.on_wheel(&self.ctx, i, (w.0 >> 16) as i16 > 0) {
                    self.paint_bar();
                }
                return true;
            }
            MSG_APPBAR => {
                b.on_appbar(hwnd, w.0 as u32);
                self.timer(TIMER_WINDOWS, Some(60));
                return true;
            }
            _ => return false,
        };
        self.close(Which::Tip);
        self.close(Which::Peek);
        self.timer(TIMER_PEEK, None);
        match d {
            Do::Open(o) if o != Which::Menu => {
                let sticky = self.views.get(o).pop().sticky;
                self.views.hub.hovering = false;
                if sticky { self.open(o) } else { self.toggle(o) }
            }
            // Which window belongs to the click does not matter here.
            d => self.carry_out(Which::Tip, d),
        }
        true
    }

    fn view_message(&mut self, on: Which, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        if !self.views.get(on).pop().is_open() {
            return false;
        }
        match msg {
            WM_CHAR if self.views.get(on).recording() => {}
            WM_CHAR => {
                let unit = w.0 as u16;
                let high = std::mem::take(&mut self.high_surrogate);
                match char::decode_utf16([high, unit].into_iter().skip((high == 0) as usize)).next() {
                    Some(Ok(ch)) => self.with(on, |v, c| v.on_char(c, ch)),
                    _ => self.high_surrogate = unit,
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
                if down(VK_MENU) && !down(VK_CONTROL) && !self.views.get(on).recording() {
                    return false; // Alt+F4 and friends
                }
                let ctrl = down(VK_CONTROL) && !down(VK_MENU); // both together is AltGr
                self.with(on, |v, c| v.on_key(c, w.0 as u32, ctrl, down(VK_SHIFT)));
            }
            WM_MOUSEMOVE => {
                self.track(hwnd);
                if l == self.last_mouse {
                    return true; // Windows repeats this when the content below the cursor changes
                }
                self.last_mouse = l;
                let (x, y) = self.views.get(on).pop().point(l);
                self.with(on, |v, c| v.on_move(c, x, y));
            }
            WM_MOUSELEAVE => {
                self.tracking = None;
                self.with(on, |v, c| v.on_move(c, -99.0, -99.0));
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let v = self.views.get(on);
                let (x, y) = v.pop().point(l);
                if v.draggable(x, y) {
                    const MOVE: usize = 0xF012; // SC_MOVE with the mouse
                    // SAFETY: Windows moves our own window until the button is released.
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(MOVE), LPARAM(0));
                    }
                    return true;
                }
                self.with(on, |v, c| v.on_click(c, x, y));
                if self.views.get(on).pop().is_open() {
                    // SAFETY: our own window; released on button up.
                    unsafe { SetCapture(hwnd) };
                }
            }
            WM_LBUTTONUP => {
                // SAFETY: matches SetCapture above.
                unsafe {
                    let _ = ReleaseCapture();
                }
                let (x, y) = self.views.get(on).pop().point(l);
                self.with(on, |v, c| v.on_release(c, x, y));
            }
            WM_MOUSEWHEEL => {
                let up = (w.0 >> 16) as i16 > 0;
                let (x, y) = self.views.get(on).pop().point(self.last_mouse);
                self.with(on, |v, c| v.on_wheel(c, x, y, up));
            }
            WM_DROPFILES => {
                let d = HDROP(w.0 as *mut _);
                let mut p = POINT::default();
                // SAFETY: the handle comes with the message and is released here.
                let files = unsafe {
                    let _ = DragQueryPoint(d, &mut p);
                    let f = sys::shell::dropped_files(d);
                    DragFinish(d);
                    f
                };
                let (x, y) = self.views.get(on).pop().point(LPARAM((p.y as isize) << 16 | (p.x as isize & 0xffff)));
                self.with(on, |v, c| v.on_drop(c, files, x, y));
            }
            WM_MOVE if on != Which::Banner && self.views.get(on).pop().sticky && !unsafe { IsIconic(hwnd) }.as_bool() => {
                let (x, y) = ((l.0 & 0xffff) as i16 as i32, (l.0 >> 16 & 0xffff) as i16 as i32);
                self.views.get(on).pop_mut().moved_to(x, y);
            }
            WM_EXITSIZEMOVE => {
                self.views.get(on).pop_mut().renew_glass();
                self.paint(on);
            }
            WM_CLOSE => self.close(on),
            _ => return false,
        }
        true
    }
}

fn show(hwnd: HWND, focus: bool) {
    // SAFETY: our own window.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = ShowWindow(hwnd, if focus { SW_SHOW } else { SW_SHOWNOACTIVATE });
        if focus {
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
    }
}

fn shell_hook() -> u32 {
    static M: OnceLock<u32> = OnceLock::new();
    // SAFETY: constant string.
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) })
}
fn taskbar_created() -> u32 {
    static M: OnceLock<u32> = OnceLock::new();
    // SAFETY: constant string.
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

fn ms_to_next_minute() -> u32 {
    // SAFETY: no arguments.
    let n = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    60_050 - (n.wSecond as u32 * 1000 + n.wMilliseconds as u32).min(60_000)
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: standard window procedure; every pointer comes from Windows.
    unsafe {
        match msg {
            WM_ACTIVATE if w.0 & 0xffff == 0 => {
                // Handled a moment later: this may arrive in the middle of our own calls.
                let main = FindWindowW(MAIN_CLASS, None).unwrap_or(hwnd);
                let _ = PostMessageW(Some(main), MSG_DEACTIVATED, WPARAM(hwnd.0 as usize), LPARAM(0));
                return LRESULT(0);
            }
            MSG_TRAY if matches!(l.0 as u32 & 0xffff, WM_RBUTTONUP | WM_CONTEXTMENU) => {
                tray_menu(hwnd);
                return LRESULT(0);
            }
            MSG_DRAG => {
                let file = APP.with(|a| a.try_borrow_mut().ok()?.as_mut()?.dragged.take());
                if let Some(f) = file {
                    let _ = ReleaseCapture();
                    drag::drag_out(&f);
                }
                return LRESULT(0);
            }
            MSG_COMMAND if w.0 == 2 => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            WM_ENDSESSION if w.0 != 0 => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            // Alt+Space must not open the window menu.
            WM_SYSCOMMAND if w.0 as u32 & 0xFFF0 == SC_KEYMENU => return LRESULT(0),
            WM_SYSCHAR => return LRESULT(0),
            _ => {}
        }
        let done = APP.with(|a| match a.try_borrow_mut() {
            Ok(mut a) => a.as_mut().is_some_and(|a| a.message(hwnd, msg, w, l)),
            Err(_) => false,
        });
        if done || msg == WM_CLOSE { LRESULT(0) } else { DefWindowProcW(hwnd, msg, w, l) }
    }
}

fn copy_into(to: &mut [u16], s: &str) {
    let w = wide(s);
    let n = w.len().min(to.len());
    to[..n].copy_from_slice(&w[..n]);
    to[to.len() - 1] = 0;
}

pub(crate) fn own_icon() -> HICON {
    // SAFETY: the icon comes from our own resources.
    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        LoadIconW(Some(module.into()), PCWSTR(std::ptr::without_provenance(1))).unwrap_or_default()
    }
}

fn tray_icon(hwnd: HWND, action: NOTIFY_ICON_MESSAGE, balloon: Option<&str>) {
    // SAFETY: the structure is fully initialised.
    unsafe {
        let mut d = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: MSG_TRAY,
            hIcon: own_icon(),
            ..Default::default()
        };
        copy_into(&mut d.szTip, "Zack");
        if let Some(b) = balloon {
            d.uFlags |= NIF_INFO;
            copy_into(&mut d.szInfoTitle, "Zack");
            copy_into(&mut d.szInfo, b);
        }
        let _ = Shell_NotifyIconW(action, &d);
    }
}

fn tray_menu(hwnd: HWND) {
    let mut items =
        vec![(1, t("Search")), (2, t("Quick settings")), (3, t("Hub")), (0, ""), (4, t("Settings")), (0, ""), (5, t("Quit Zack"))];
    if APP.with(|a| a.borrow().as_ref().is_some_and(|a| a.ctx.config.recorder)) {
        items.insert(3, (6, t("Recorder")));
    }
    // SAFETY: the menu is destroyed after use; no borrow of APP is held while it is open.
    let choice = unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        for (id, label) in items {
            let l = wide(label);
            let _ = AppendMenuW(m, if id == 0 { MF_SEPARATOR } else { MF_STRING }, id, PCWSTR(l.as_ptr()));
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(hwnd);
        let r = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None);
        let _ = DestroyMenu(m);
        r.0
    };
    let which = match choice {
        1 => Which::Search,
        2 => Which::Panel,
        3 => Which::Hub,
        4 => Which::Settings,
        6 => Which::Recorder,
        // SAFETY: ends our message loop.
        5 => return unsafe { PostQuitMessage(0) },
        _ => return,
    };
    APP.with(|a| {
        if let Some(a) = a.borrow_mut().as_mut() {
            a.views.hub.hovering = false;
            a.open(which);
        }
    });
}

/// Registers the first shortcut that is still free and returns it.
fn register_hotkey(hwnd: HWND, id: i32, wanted: &str, fallback: &str) -> Option<String> {
    [wanted, fallback].into_iter().find_map(|k| {
        let (mods, vk) = config::hotkey(k)?;
        // SAFETY: our own window.
        unsafe { RegisterHotKey(Some(hwnd), id, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, vk) }.ok()?;
        Some(k.to_owned())
    })
}

/// Alt, Ctrl, Shift and Win as bits, the way shortcuts are registered.
/// Whether a key is down right now, also while another program has the keyboard.
pub(crate) fn held(vk: i32) -> bool {
    // SAFETY: plain query.
    unsafe { GetAsyncKeyState(vk) < 0 }
}

pub(crate) fn keys_down() -> u32 {
    // SAFETY: plain query.
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
    let mods = [(1, VK_MENU), (2, VK_CONTROL), (4, VK_SHIFT), (8, VK_LWIN), (8, VK_RWIN)];
    mods.iter().filter(|m| down(m.1)).fold(0, |a, m| a | m.0)
}

pub(crate) fn hotkey_is_free(k: &str) -> bool {
    const TEST: i32 = 77;
    let Some((mods, vk)) = config::any_key(k) else { return false };
    // SAFETY: registered for this thread and released at once.
    unsafe {
        let ok = RegisterHotKey(None, TEST, HOT_KEY_MODIFIERS(mods), vk).is_ok();
        if ok {
            let _ = UnregisterHotKey(None, TEST);
        }
        ok
    }
}

/// "ctrl+alt+space" -> "Strg + Alt + Leertaste"
pub(crate) fn key_name(k: &str) -> String {
    let names = k.split('+').map(|p| match p.trim() {
        "ctrl" => t("Ctrl").to_owned(),
        "shift" => t("Shift").to_owned(),
        "space" => t("Space").to_owned(),
        "" => String::new(),
        p => p[..1].to_uppercase() + &p[1..],
    });
    names.collect::<Vec<_>>().join(" + ")
}

fn create_window(title: &str, ex: WINDOW_EX_STYLE) -> Result<HWND> {
    let title = wide(title);
    // SAFETY: the class is registered before the first call.
    unsafe {
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        CreateWindowExW(ex, POP_CLASS, PCWSTR(title.as_ptr()), WS_POPUP, 0, 0, 10, 10, None, None, Some(module), None)
    }
}

fn make_views(main: HWND, config: &Config, setup: bool, window: &dyn Fn(&str, bool) -> Result<HWND>) -> Result<Views> {
    let n = Notify::new(main);
    let popup = |title: &str, w, h, place| Ok::<_, windows::core::Error>(Pop::new(window(title, false)?, w, h, place));
    let normal = |title: &str, w, h| Ok::<_, windows::core::Error>(Pop::new(window(title, true)?, w, h, Place::Middle).sticky());
    Ok(Views {
        search: Search::new(popup("Zack Search", search::WIDTH, search::HEIGHT, Place::Middle)?),
        panel: Panel::new(popup("Zack Panel", panel::WIDTH, panel::MAX_HEIGHT, Place::Corner)?),
        settings: Settings::new(normal("Zack Settings", settings::WIDTH, settings::HEIGHT)?, config.clone(), setup),
        hub: Hub::new(popup("Zack Hub", hub::WIDTH, hub::HEIGHT, Place::Top)?, n),
        planner: Planner::new(normal("Zack Planner", planner::WIDTH, planner::HEIGHT)?, n),
        loader: Loader::new(normal("Zack Downloader", loader::WIDTH, loader::HEIGHT)?, n),
        board: Board::new(normal("Zack Board", board::WIDTH, board::HEIGHT)?, n),
        menu: Menu::new(popup("Zack Menu", 200.0, 200.0, Place::Middle)?),
        tip: Tip::new(popup("Zack Tip", 200.0, 32.0, Place::Middle)?),
        peek: Peek::new(popup("Zack Windows", 236.0, 186.0, Place::Middle)?),
        news: News::new(popup("Zack Update", news::WIDTH, news::HEIGHT, Place::Corner)?.sticky(), n),
        banner: Banner::new(popup("Zack Banner", banner::WIDTH, banner::HEIGHT, Place::Top)?.sticky(), n),
    })
}

#[derive(Clone, Copy, PartialEq)]
pub enum Start {
    Quiet,
    /// Right after an update.
    Updated,
    Search,
    Panel,
    Settings,
    /// Only the settings window, as an installer.
    Setup,
}

/// Runs until the user quits. The installer returns what was chosen, or `None` if it was closed.
pub fn run(start: Start) -> Result<Option<(Config, bool)>> {
    let setup = start == Start::Setup;
    // SAFETY: standard window creation and message loop.
    unsafe {
        sys::shell::init_com(); // the shell needs it to open files and folders
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        for (name, style) in [(MAIN_CLASS, Default::default()), (POP_CLASS, CS_DBLCLKS)] {
            RegisterClassW(&WNDCLASSW {
                style,
                lpfnWndProc: Some(wndproc),
                hInstance: module,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hIcon: own_icon(),
                lpszClassName: name,
                ..Default::default()
            });
        }
        peek::register(module);
        // The installer must not be mistaken for the running program.
        let class = if setup { POP_CLASS } else { MAIN_CLASS };
        let main = CreateWindowExW(WS_EX_TOOLWINDOW, class, w!("Zack"), WS_POPUP, 0, 0, 0, 0, None, None, Some(module), None)?;
        let saved = config::load();
        let first_run = saved.is_none();
        let config = saved.unwrap_or_default();
        set_lang(config.lang);
        if !setup {
            taskbar::restore(); // in case the last run ended without a chance to do so
            let _ = config::save(&config);
        }
        let (engine, keeper) = if setup {
            (Engine::idle(main), None)
        } else {
            let (e, k) = Engine::start(main, config::data_dir());
            (e, Some(k))
        };
        let views = make_views(main, &config, setup, &|title, normal| {
            let kind = if normal { WS_EX_APPWINDOW } else { WS_EX_TOOLWINDOW | WS_EX_TOPMOST };
            create_window(title, WS_EX_LAYERED | kind)
        })?;
        // A click on a preview or a banner must not take the focus from what the user is doing.
        for h in [views.peek.pop.hwnd, views.banner.pop.hwnd] {
            SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) | WS_EX_NOACTIVATE.0 as isize);
        }
        for h in [views.planner.pop.hwnd, views.board.pop.hwnd, views.hub.pop.hwnd] {
            DragAcceptFiles(h, true);
        }
        let mut app = App {
            main,
            ctx: Ctx {
                gfx: Gfx::new()?,
                engine: engine.clone(),
                system: System::start(Notify::new(main)),
                config,
                clipboard: None,
                discord: None,
                timer: Cell::default(),
                caret_on: Cell::new(true),
            },
            views,
            bar: None,
            win_key: None,
            notch: vec![],
            tracking: None,
            last_mouse: LPARAM(0),
            high_surrogate: 0,
            hub_left: None,
            heard: None,
            banner_home: (0, 0),
            dropped: Dropped::default(),
            dragged: None,
            outcome: None,
        };

        if !setup {
            drag::init();
            app.apply_clipboard();
            app.apply_banner();
            app.apply_discord(None);
            engine.recorder.store(app.ctx.config.recorder, Relaxed);
            let (s, p) = app.register_keys();
            app.apply_win_key();
            app.apply_bar();
            let c = &app.ctx.config;
            let moved = s.as_deref() != Some(&c.search_hotkey) || p.as_deref() != Some(&c.panel_hotkey);
            let marker = config::data_dir().join("welcomed");
            let hello = (moved || !marker.exists()).then(|| match (&s, &p) {
                (Some(s), Some(p)) => format!("{}: {}\n{}: {}", t("Search"), key_name(s), t("Quick settings"), key_name(p)),
                (Some(s), None) => format!("{}: {}", t("Search"), key_name(s)),
                _ => t("The shortcuts are taken. Choose others in the settings.").to_owned(),
            });
            let news = (start == Start::Updated).then(|| format!("{} {}", t("Zack is up to date:"), update::Version::own()));
            tray_icon(main, NIM_ADD, news.or(hello).as_deref());
            update::clean_up();
            app.timer(TIMER_UPDATE, Some(update::FIRST_LOOK.as_millis() as u32));
            let _ = std::fs::create_dir_all(config::data_dir());
            let _ = std::fs::write(marker, b"");
        }
        match start {
            // Started without the installer for the first time: let the user choose.
            Start::Search if first_run => app.open(Which::Settings),
            Start::Quiet | Start::Updated => {}
            Start::Search => app.open(Which::Search),
            Start::Panel => app.open(Which::Panel),
            Start::Settings | Start::Setup => app.open(Which::Settings),
        }
        APP.with(|a| *a.borrow_mut() = Some(app));

        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if !setup {
            tray_icon(main, NIM_DELETE, None);
        }
        // Release windows and drawing objects now. Left to the end of the thread, they would be
        // torn down while Windows is already unloading the libraries behind them.
        let mut app = APP.with(|a| a.borrow_mut().take());
        let outcome = app.as_mut().and_then(|a| {
            for v in a.views.open() {
                a.close(v); // saves what is being typed
            }
            a.outcome.take()
        });
        drop(app);
        engine.quit();
        if let Some(k) = keeper {
            let _ = k.join();
        }
        Ok(outcome)
    }
}
