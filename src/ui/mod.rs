//! Windows, input and the tray icon. Everything here runs on one thread and never blocks.

pub mod gfx;
pub mod panel;
pub mod preview;
pub mod search;

use crate::config::{self, Config};
use crate::engine::{Engine, MSG_IMAGES, MSG_RESULTS, MSG_STATUS, MSG_SYSTEM, Notify};
use crate::sys::{self, Cmd, System};
use crate::text::{t, wide};
use gfx::*;
use panel::Panel;
use search::{Do, Search};
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const MSG_TRAY: u32 = WM_APP + 10;
const MSG_DEACTIVATED: u32 = WM_APP + 11;
/// Sent by a second copy of the program: wParam 0 search, 1 quick settings, 2 quit.
pub const MSG_COMMAND: u32 = WM_APP + 12;
pub const MAIN_CLASS: PCWSTR = w!("ZackMain");
const POP_CLASS: PCWSTR = w!("ZackWindow");

const TIMER_ANIMATE: usize = 1;
const TIMER_BLINK: usize = 2;
const TIMER_PANEL: usize = 3;

pub struct Ctx<'a> {
    pub gfx: &'a Gfx,
    pub engine: &'a Engine,
    pub system: &'a System,
    pub config: &'a Config,
}

/// A window that pops up, animates and goes away again.
pub struct Pop {
    pub hwnd: HWND,
    pub canvas: Option<Canvas>,
    width: f32,
    max_height: f32,
    /// Grows upwards from the bottom edge instead of downwards.
    from_bottom: bool,
    at: (i32, i32),
    opened: Instant,
    closed: Instant,
    height: f32,
}

impl Pop {
    fn new(hwnd: HWND, width: f32, max_height: f32, from_bottom: bool) -> Pop {
        let now = Instant::now();
        Pop {
            hwnd,
            canvas: None,
            width,
            max_height,
            from_bottom,
            at: (0, 0),
            opened: now,
            closed: now - Duration::from_secs(9),
            height: 0.0,
        }
    }
    pub fn is_open(&self) -> bool {
        self.canvas.is_some()
    }

    fn open(&mut self, g: &Gfx, height: f32) {
        // SAFETY: plain queries with valid out pointers.
        let (area, scale) = unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let m = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
            let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(m, &mut i);
            let (mut dx, mut dy) = (96, 96);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            (i.rcWork, dx as f32 / 96.0)
        };
        let px = |v: f32| (v * scale).round() as i32;
        let (w, h) = (px(self.width), px(self.max_height));
        let (x, y) = if self.from_bottom {
            (area.right - w - px(12.0), area.bottom - h - px(12.0))
        } else {
            let free = (area.bottom - area.top - h).max(0);
            ((area.left + area.right - w) / 2, area.top + free * 2 / 5)
        };
        let glass = Glass::capture(x, y, w, h);
        let m = px(MARGIN);
        self.at = (x - m, y - m);
        self.canvas = Canvas::new(g, w + 2 * m, h + 2 * m, scale, &glass).ok();
        self.height = height;
        self.opened = Instant::now();
    }

    fn close(&mut self) {
        self.canvas = None; // frees the bitmaps while nothing is shown
        self.closed = Instant::now();
        // SAFETY: our own window.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn top(&self) -> f32 {
        if self.from_bottom { self.max_height - self.height } else { 0.0 }
    }

    /// Window pixels to layout units.
    fn point(&self, l: LPARAM) -> (f32, f32) {
        let k = self.canvas.as_ref().map_or(1.0, |c| c.scale);
        let (x, y) = ((l.0 & 0xffff) as i16 as f32, (l.0 >> 16 & 0xffff) as i16 as f32);
        (x / k - MARGIN, y / k - MARGIN - self.top())
    }

    fn present(&self) {
        let Some(c) = &self.canvas else { return };
        let k = (self.opened.elapsed().as_secs_f32() / 0.13).min(1.0);
        let ease = 1.0 - (1.0 - k).powi(3);
        let slide = (1.0 - ease) * 10.0 * c.scale * if self.from_bottom { 1.0 } else { -1.0 };
        c.present(self.hwnd, self.at.0, self.at.1 + slide as i32, ease);
    }

    /// Moves the height towards `target`. Returns true while something still moves.
    fn step(&mut self, target: f32) -> (bool, bool) {
        let d = target - self.height;
        self.height = if d.abs() < 1.0 { target } else { self.height + d * 0.42 };
        (d != 0.0, d != 0.0 || self.opened.elapsed() < Duration::from_millis(150))
    }
}

struct App {
    main: HWND,
    gfx: Gfx,
    engine: Arc<Engine>,
    system: System,
    config: Config,
    search: Search,
    panel: Panel,
    tracking: bool,
    last_mouse: LPARAM,
    high_surrogate: u16,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

impl App {
    fn ctx(&self) -> Ctx<'_> {
        Ctx { gfx: &self.gfx, engine: &self.engine, system: &self.system, config: &self.config }
    }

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

    fn paint_search(&self) {
        let s = &self.search;
        if let Some(c) = &s.pop.canvas {
            c.begin(0.0);
            s.draw(&self.ctx(), s.pop.height);
            c.finish();
            s.pop.present();
        }
    }
    fn paint_panel(&self) {
        let p = &self.panel;
        if let Some(c) = &p.pop.canvas {
            c.begin(p.pop.top());
            p.draw(&self.ctx(), p.pop.height);
            c.finish();
            p.pop.present();
        }
    }

    fn open_search(&mut self) {
        self.close_panel();
        self.search.reset();
        let h = self.search.height();
        self.search.pop.open(&self.gfx, h);
        self.engine.set_visible(true);
        self.paint_search();
        show(self.search.pop.hwnd);
        self.timer(TIMER_ANIMATE, Some(10));
        self.timer(TIMER_BLINK, Some(530));
    }
    fn close_search(&mut self) {
        if self.search.pop.is_open() {
            self.search.pop.close();
            self.search.reset();
            self.engine.set_visible(false);
            self.timer(TIMER_BLINK, None);
        }
    }
    fn open_panel(&mut self) {
        self.close_search();
        self.panel.reset();
        self.system.send(Cmd::Refresh);
        self.system.brightness(None);
        let s = self.system.state.lock().unwrap().clone();
        let h = {
            self.panel.state = s.clone();
            self.panel.height()
        };
        self.panel.pop.open(&self.gfx, h);
        self.panel.on_state(s);
        self.paint_panel();
        show(self.panel.pop.hwnd);
        self.timer(TIMER_ANIMATE, Some(10));
        self.timer(TIMER_PANEL, Some(1000));
    }
    fn close_panel(&mut self) {
        if self.panel.pop.is_open() {
            self.panel.reset();
            self.panel.pop.close();
            self.timer(TIMER_PANEL, None);
        }
    }

    fn toggle_search(&mut self) {
        if self.search.pop.is_open() { self.close_search() } else { self.open_search() }
    }
    fn toggle_panel(&mut self) {
        // A click on the tray icon first takes the focus away, which already closed the panel.
        if self.panel.pop.is_open() {
            self.close_panel()
        } else if self.panel.pop.closed.elapsed() > Duration::from_millis(300) {
            self.open_panel()
        }
    }

    fn animate(&mut self) {
        let mut busy = false;
        if self.search.pop.is_open() {
            let (grew, more) = self.search.pop.step(self.search.height());
            if grew {
                self.paint_search()
            } else {
                self.search.pop.present()
            }
            busy |= more;
        }
        if self.panel.pop.is_open() {
            let (grew, more) = self.panel.pop.step(self.panel.height());
            if grew {
                self.paint_panel()
            } else {
                self.panel.pop.present()
            }
            busy |= more;
        }
        if !busy {
            self.timer(TIMER_ANIMATE, None);
        }
    }

    fn after_search(&mut self, d: Do) {
        match d {
            Do::Nothing => {}
            Do::Paint => {
                self.timer(TIMER_ANIMATE, Some(10));
                self.paint_search();
            }
            Do::Close => self.close_search(),
            Do::OpenPanel => self.open_panel(),
        }
    }
    fn after_panel(&mut self, d: Do) {
        match d {
            Do::Paint => {
                self.timer(TIMER_ANIMATE, Some(10));
                self.paint_panel();
            }
            Do::Close => self.close_panel(),
            _ => {}
        }
    }

    /// Runs `f` on the search window together with the shared context.
    fn with_search(&mut self, f: impl FnOnce(&mut Search, &Ctx) -> Do) {
        let c = Ctx { gfx: &self.gfx, engine: &self.engine, system: &self.system, config: &self.config };
        let d = f(&mut self.search, &c);
        self.after_search(d);
    }
    fn with_panel(&mut self, f: impl FnOnce(&mut Panel, &Ctx) -> Do) {
        let c = Ctx { gfx: &self.gfx, engine: &self.engine, system: &self.system, config: &self.config };
        let d = f(&mut self.panel, &c);
        self.after_panel(d);
    }

    fn message(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let on_search = hwnd == self.search.pop.hwnd;
        match msg {
            WM_HOTKEY if w.0 == 1 => self.toggle_search(),
            WM_HOTKEY => self.toggle_panel(),
            MSG_COMMAND if w.0 == 0 => self.open_search(),
            MSG_COMMAND if w.0 == 1 => self.open_panel(),
            MSG_TRAY if l.0 as u32 & 0xffff == WM_LBUTTONUP => self.toggle_panel(),
            MSG_DEACTIVATED => {
                // SAFETY: plain query.
                if unsafe { GetForegroundWindow() }.0 as usize != w.0 {
                    if w.0 == self.search.pop.hwnd.0 as usize { self.close_search() } else { self.close_panel() }
                }
            }
            MSG_RESULTS => {
                if let Some(r) = self.engine.take_results() {
                    self.with_search(|s, c| {
                        s.on_results(c, r);
                        Do::Paint
                    })
                }
            }
            MSG_IMAGES if self.search.pop.is_open() => self.with_search(|s, c| {
                s.on_images(c);
                Do::Paint
            }),
            MSG_STATUS if self.search.pop.is_open() => self.with_search(|s, c| {
                s.refresh(c);
                Do::Paint
            }),
            MSG_SYSTEM if self.panel.pop.is_open() => {
                let s = self.system.state.lock().unwrap().clone();
                self.panel.on_state(s);
                self.after_panel(Do::Paint);
            }
            WM_TIMER => match w.0 {
                TIMER_ANIMATE => self.animate(),
                TIMER_BLINK => {
                    self.search.blink();
                    self.paint_search();
                }
                TIMER_PANEL => {
                    self.system.send(Cmd::Refresh);
                    self.paint_panel();
                }
                _ => return false,
            },
            WM_CHAR if on_search => {
                let unit = w.0 as u16;
                let high = std::mem::take(&mut self.high_surrogate);
                match char::decode_utf16([high, unit].into_iter().skip((high == 0) as usize)).next() {
                    Some(Ok(ch)) => self.with_search(|s, c| s.on_char(c, ch)),
                    _ => self.high_surrogate = unit,
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
                if down(VK_MENU) && !down(VK_CONTROL) {
                    return false; // Alt+F4 and friends
                }
                if on_search {
                    let altgr = down(VK_MENU);
                    self.with_search(|s, c| s.on_key(c, w.0 as u32, down(VK_CONTROL) && !altgr, down(VK_SHIFT)));
                } else if w.0 as u16 == VK_ESCAPE.0 {
                    self.close_panel();
                }
            }
            WM_MOUSEMOVE => {
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: valid structure.
                    self.tracking = unsafe { TrackMouseEvent(&mut t) }.is_ok();
                }
                if l == self.last_mouse {
                    return true; // Windows repeats this when the content below the cursor changes
                }
                self.last_mouse = l;
                if on_search {
                    let (x, y) = self.search.pop.point(l);
                    self.with_search(|s, c| s.on_move(c.gfx, x, y));
                } else {
                    let (x, y) = self.panel.pop.point(l);
                    self.with_panel(|p, c| p.on_move(c, x, y));
                }
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                if on_search {
                    self.with_search(|s, c| s.on_move(c.gfx, -99.0, -99.0));
                } else {
                    self.with_panel(|p, c| p.on_move(c, -99.0, -99.0));
                }
            }
            WM_LBUTTONDOWN if on_search => {
                let (x, y) = self.search.pop.point(l);
                self.with_search(|s, c| s.on_click(c, x, y));
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = self.panel.pop.point(l);
                self.with_panel(|p, c| p.on_click(c, x, y));
                if self.panel.dragging() {
                    // SAFETY: our own window; released on button up.
                    unsafe { SetCapture(hwnd) };
                }
            }
            WM_LBUTTONUP if self.panel.dragging() => {
                self.panel.on_release();
                // SAFETY: matches SetCapture above.
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            WM_MOUSEWHEEL => {
                let up = (w.0 >> 16) as i16 > 0;
                if on_search {
                    self.with_search(|s, c| s.on_wheel(c, up));
                } else {
                    let (x, y) = self.panel.pop.point(self.last_mouse);
                    self.with_panel(|p, c| p.on_wheel(c, x, y, up));
                }
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                self.close_search();
                self.close_panel();
                return false;
            }
            _ => return false,
        }
        true
    }
}

fn show(hwnd: HWND) {
    // SAFETY: our own window.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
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
            MSG_COMMAND if w.0 == 2 => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            WM_ENDSESSION if w.0 != 0 => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            WM_CLOSE => return LRESULT(0),
            _ => {}
        }
        if msg == *TASKBAR_CREATED.get_or_init(|| RegisterWindowMessageW(w!("TaskbarCreated"))) {
            tray_icon(hwnd, NIM_ADD, None);
        }
        let done = APP.with(|a| match a.try_borrow_mut() {
            Ok(mut a) => a.as_mut().is_some_and(|a| a.message(hwnd, msg, w, l)),
            Err(_) => false,
        });
        if done { LRESULT(0) } else { DefWindowProcW(hwnd, msg, w, l) }
    }
}

fn copy_into(to: &mut [u16], s: &str) {
    let w = wide(s);
    let n = w.len().min(to.len());
    to[..n].copy_from_slice(&w[..n]);
    to[to.len() - 1] = 0;
}

fn tray_icon(hwnd: HWND, action: NOTIFY_ICON_MESSAGE, balloon: Option<&str>) {
    // SAFETY: the structure is fully initialised; the icon comes from our own resources.
    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        let mut d = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: MSG_TRAY,
            hIcon: LoadIconW(Some(module.into()), PCWSTR(std::ptr::without_provenance(1))).unwrap_or_default(),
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
    let items = [
        (1, t("Suchen", "Search")),
        (2, t("Schnelleinstellungen", "Quick settings")),
        (0, ""),
        (3, t("Mit Windows starten", "Start with Windows")),
        (4, t("Tasten und Optionen …", "Keys and options …")),
        (5, t("Index neu aufbauen", "Rebuild index")),
        (0, ""),
        (6, t("Beenden", "Quit")),
    ];
    // SAFETY: the menu is destroyed after use; no borrow of APP is held while it is open.
    let choice = unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        for (id, label) in items {
            let l = wide(label);
            let checked = if id == 3 && sys::autostart() { MF_CHECKED } else { MF_UNCHECKED };
            let kind = if id == 0 { MF_SEPARATOR } else { MF_STRING | checked };
            let _ = AppendMenuW(m, kind, id, PCWSTR(l.as_ptr()));
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(hwnd);
        let r = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None);
        let _ = DestroyMenu(m);
        r.0
    };
    match choice {
        3 => sys::set_autostart(!sys::autostart()),
        4 => sys::shell::open(&crate::engine::Target::File(config::file().to_string_lossy().into_owned())),
        6 => unsafe { PostQuitMessage(0) },
        _ => APP.with(|a| {
            if let Some(a) = a.borrow_mut().as_mut() {
                match choice {
                    1 => a.open_search(),
                    2 => a.open_panel(),
                    5 => a.engine.request_rebuild(),
                    _ => {}
                }
            }
        }),
    }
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

/// "ctrl+alt+space" -> "Strg+Alt+Leertaste"
fn key_name(k: &str) -> String {
    let names = k.split('+').map(|p| match p.trim() {
        "ctrl" => t("Strg", "Ctrl").to_owned(),
        "shift" => t("Umschalt", "Shift").to_owned(),
        "space" => t("Leertaste", "Space").to_owned(),
        p => p[..1].to_uppercase() + &p[1..],
    });
    names.collect::<Vec<_>>().join("+")
}

pub enum Start {
    Quiet,
    Search,
    Panel,
}

/// Runs until the user quits.
pub fn run(start: Start) -> Result<()> {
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
                lpszClassName: name,
                ..Default::default()
            });
        }
        let main = CreateWindowExW(Default::default(), MAIN_CLASS, w!("Zack"), WS_POPUP, 0, 0, 0, 0, None, None, Some(module), None)?;
        let pop = |title| {
            let ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
            CreateWindowExW(ex, POP_CLASS, title, WS_POPUP, 0, 0, 10, 10, None, None, Some(module), None)
        };
        let search = Search::new(Pop::new(pop(w!("Zack Search"))?, search::WIDTH, search::HEIGHT, false));
        let panel = Panel::new(Pop::new(pop(w!("Zack Panel"))?, panel::WIDTH, panel::MAX_HEIGHT, true));
        let config = config::load();
        let (engine, keeper) = Engine::start(main, config::data_dir());
        let system = System::start(Notify::new(main));

        let s = register_hotkey(main, 1, &config.search_hotkey, "ctrl+shift+space");
        let p = register_hotkey(main, 2, &config.panel_hotkey, "ctrl+shift+f12");
        let first_run = !config::data_dir().join("welcomed").exists();
        let moved = s.as_deref() != Some(&config.search_hotkey) || p.as_deref() != Some(&config.panel_hotkey);
        let hello = (first_run || moved).then(|| match (&s, &p) {
            (Some(s), Some(p)) => {
                format!("{}: {}\n{}: {}", t("Suche", "Search"), key_name(s), t("Schnelleinstellungen", "Quick settings"), key_name(p))
            }
            (Some(s), None) => format!("{}: {}", t("Suche", "Search"), key_name(s)),
            _ => t(
                "Die Tasten sind schon belegt. Ändere sie im Menü am Symbol.",
                "The shortcuts are taken. Change them from this icon's menu.",
            )
            .to_owned(),
        });
        tray_icon(main, NIM_ADD, hello.as_deref());
        if first_run {
            let _ = std::fs::create_dir_all(config::data_dir());
            let _ = std::fs::write(config::data_dir().join("welcomed"), b"");
        }

        let mut app = App {
            main,
            gfx: Gfx::new()?,
            engine: engine.clone(),
            system,
            config,
            search,
            panel,
            tracking: false,
            last_mouse: LPARAM(0),
            high_surrogate: 0,
        };
        match start {
            Start::Quiet => {}
            Start::Search => app.open_search(),
            Start::Panel => app.open_panel(),
        }
        APP.with(|a| *a.borrow_mut() = Some(app));

        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        tray_icon(main, NIM_DELETE, None);
        // Release windows and drawing objects now. Left to the end of the thread, they would be
        // torn down while Windows is already unloading the libraries behind them.
        drop(APP.with(|a| a.borrow_mut().take()));
        engine.quit();
        let _ = keeper.join();
    }
    Ok(())
}
