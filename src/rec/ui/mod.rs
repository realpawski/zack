//! The recorder's windows. All of them stay out of the recording.

pub mod form;
pub mod live;
pub mod pick;

use super::arrange::{self, Lines, Pane};
use super::camera::Seen;
use super::gpu::{H, Part, W};
use super::layer::{self, Why};
use super::screen::Source;
use super::session::{Cmd, Session};
use super::setup::{MOST, NONE, Over, Setup, new_file};
use crate::config;
use crate::engine::{Image, Notify, Target};
use crate::install;
use crate::sys::shell;
use crate::text::{t, wide};
use crate::ui::gfx::*;
use crate::ui::pop::{Place, Pop, Space, monitor_at_mouse, scale_of};
use crate::ui::{MSG_COMMAND, held, own_icon};
use form::{Form, Wish};
use live::{Item, Live, Note};
use pick::{Picked, Picker, Ring, monitor_at, program_in};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{FillRect, HBRUSH, HDC};
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryPoint, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

pub const CLASS: PCWSTR = w!("ZackRecorder");
const WINDOW: PCWSTR = w!("ZackRecorderWindow");

/// What another process can ask for, as the number in [`MSG_COMMAND`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ask {
    /// Choose an area and get ready.
    Area = 0,
    /// Finish what is running and quit.
    Quit = 2,
    Setup = 3,
}

const MSG_PICTURE: u32 = WM_APP + 1;
const MSG_NEWS: u32 = WM_APP + 2;
/// A dialog was answered.
const MSG_ANSWER: u32 = WM_APP + 3;
/// A native list has to open, which must not happen while `APP` is in use.
const MSG_LIST: u32 = WM_APP + 4;

const TIMER_OPENING: usize = 1;
const TIMER_LOOK: usize = 2;
const HOT_RECORD: i32 = 1;

/// Never takes the keyboard away from a game.
const QUIET: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_LAYERED.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0 | WS_EX_NOACTIVATE.0);

/// Sends a wish to the recorder and starts it if necessary.
pub fn open(a: Ask) {
    if !tell(a)
        && let Ok(exe) = std::env::current_exe()
    {
        let _ = std::process::Command::new(exe).args(["--recorder", if a == Ask::Setup { "setup" } else { "area" }]).spawn();
    }
}

/// Returns `false` if the recorder is not running.
pub fn tell(a: Ask) -> bool {
    // SAFETY: plain window lookup and message.
    unsafe {
        let Ok(h) = FindWindowW(CLASS, None) else { return false };
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        PostMessageW(Some(h), MSG_COMMAND, WPARAM(a as usize), LPARAM(0)).is_ok()
    }
}

enum Answer {
    Folder(PathBuf),
    /// Where the video has ended up.
    Saved(PathBuf),
    Failed(String),
    /// Files for the overlays.
    Files(Vec<String>),
    Read(Box<Read>),
}

/// A file was looked at, either to show it in the setup or to add it, perhaps at a certain place.
struct Read {
    file: String,
    new: bool,
    at: Option<(f32, f32)>,
    got: std::result::Result<(Image, (u32, u32)), Why>,
}

/// What the mouse is holding on to on the preview, with everything as it was in the beginning.
struct Pull {
    from: (f32, f32),
    act: Act,
    /// A click alone moves nothing.
    moved: bool,
}
#[derive(Clone, Copy)]
enum Act {
    /// The picture inside of its frame.
    Shift(Item, Pane),
    Move(Item, Part),
    /// By which edge or corner.
    Size(Item, (i8, i8), Part),
}

struct App {
    main: HWND,
    gfx: Gfx,
    setup: Setup,
    session: Option<Session>,
    live: Live,
    form: Form,
    ring: Ring,
    picker: Option<Picker>,
    /// The chosen part of the screen, in pixels of the whole desktop.
    area: Option<RECT>,
    /// Choosing the area comes right after the first setup.
    then_pick: bool,
    pull: Option<Pull>,
    /// Where the mouse was last seen on the preview.
    mouse: (f32, f32),
    /// What the frame on the screen surrounds.
    ringed: RECT,
    /// Cameras (`true`) or microphones, for the next list.
    list: bool,
    answers: Arc<Mutex<Vec<Answer>>>,
    tracking: Option<HWND>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn window(title: &str, ex: WINDOW_EX_STYLE) -> Result<HWND> {
    let title = wide(title);
    // SAFETY: the class is registered before the first call.
    unsafe {
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        let h = CreateWindowExW(ex, WINDOW, PCWSTR(title.as_ptr()), WS_POPUP, 0, 0, 10, 10, None, None, Some(module), None)?;
        stay_out(h);
        Ok(h)
    }
}

/// Keeps a window out of every recording. Before version 2004 of Windows 10 this does nothing.
fn stay_out(h: HWND) {
    #[cfg(debug_assertions)]
    if std::env::var_os("ZACK_TEST_VISIBLE").is_some() {
        return;
    }
    // SAFETY: our own window.
    unsafe {
        let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
    }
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

    fn command(&mut self, a: usize) {
        match a {
            a if a == Ask::Setup as usize => self.open_form(),
            _ if !self.setup.done => {
                self.then_pick = true;
                self.open_form();
            }
            _ => self.pick(),
        }
    }

    // ---- choosing the area ----

    fn pick(&mut self) {
        if self.picker.is_none() {
            self.ring.hide();
            self.picker = Picker::open(&self.gfx, self.setup.screen.aspect()).ok();
            self.timer(TIMER_LOOK, Some(60)); // windows may come and go below a mouse that stands still
        }
    }
    fn picked(&mut self, area: Option<RECT>) {
        self.timer(TIMER_LOOK, None);
        self.picker = None;
        if let Some(a) = area {
            self.area = Some(a);
            self.setup.screen = Pane::new(self.setup.screen.frame); // all of what was just chosen
            self.open_live();
            self.changed();
            let _ = self.setup.save();
        }
        if !self.live.pop.is_open() {
            return quit(); // cancelled before anything was there
        }
        self.aim();
    }
    /// Tells the session what to record, and draws the frame around it.
    fn aim(&mut self) {
        let Some(a) = self.area else { return };
        let (m, all) = monitor_at((a.left + a.right) / 2, (a.top + a.bottom) / 2);
        let on_screen = a.left >= all.left && a.top >= all.top && a.right <= all.right && a.bottom <= all.bottom;
        self.live.chosen = on_screen;
        if !on_screen {
            // A monitor was unplugged or has a new resolution.
            self.area = None;
            self.ring.hide();
            self.send(Cmd::Area(None, None));
            return self.paint_live(true);
        }
        let program = program_in(&self.seen(a));
        let here = RECT { left: a.left - all.left, top: a.top - all.top, right: a.right - all.left, bottom: a.bottom - all.top };
        let source = Source::Monitor(m.0 as isize, here);
        // Tests record a window of their own instead of the real screen.
        #[cfg(debug_assertions)]
        let source = std::env::var("ZACK_TEST_WINDOW").ok().and_then(|h| h.parse().ok()).map_or(source, Source::Window);
        self.send(Cmd::Area(Some(source), program.as_ref().map(|p| p.0)));
        self.live.program = program.map(|p| p.1).unwrap_or_default();
        self.draw_ring();
        self.paint_live(true);
    }

    /// The part of the area that can be seen in the video.
    fn seen(&self, a: RECT) -> RECT {
        let p = self.setup.screen.view(((a.right - a.left) as f32, (a.bottom - a.top) as f32));
        let (x, y) = (a.left + p.x.round() as i32, a.top + p.y.round() as i32);
        RECT { left: x, top: y, right: x + p.w.round() as i32, bottom: y + p.h.round() as i32 }
    }
    fn draw_ring(&mut self) {
        if let Some(a) = self.area {
            self.ringed = self.seen(a);
            self.ring.show(&self.ringed, if self.live.recording() { 0x3F3BFF } else { 0xFFFFFF });
        }
    }

    fn send(&self, c: Cmd) {
        if let Some(s) = &self.session {
            s.send(c);
        }
    }

    // ---- windows ----

    fn open_live(&mut self) {
        if self.live.pop.is_open() {
            return;
        }
        // At the right edge of the screen on which the action is.
        let (m, all) = self.area.map_or_else(|| (monitor_at_mouse().0, monitor_at_mouse().1), |a| monitor_at(a.left, a.top));
        let scale = scale_of(m);
        let px = |v: f32| (v * scale) as i32;
        let (w, h) = (self.live.pop.width, self.live.pop.max_height);
        let x = all.right - px(w + MARGIN + 20.0);
        let y = (all.top + all.bottom - px(h + 2.0 * MARGIN)) / 2;
        self.live.pop.moved_to(x, y);
        self.live.pop.open(&self.gfx, h, Space::default());
        if !self.live.pop.is_open() {
            return;
        }
        self.session = Some(Session::start(self.setup.clone(), Notify::new(self.main), MSG_PICTURE, MSG_NEWS));
        self.send_size();
        self.take_key();
        self.paint_live(true);
        // SAFETY: our own window.
        unsafe {
            let _ = ShowWindow(self.live.pop.hwnd, SW_SHOWNOACTIVATE);
        }
        self.timer(TIMER_OPENING, Some(10));
    }

    /// The preview comes in the size in which it is shown.
    fn send_size(&self) {
        if let Some(c) = &self.live.pop.canvas {
            let v = self.live.video();
            self.send(Cmd::Preview((v.w * c.scale) as u32, (v.h * c.scale) as u32));
        }
    }

    /// Makes the preview large, so that everything in it can be moved, or small again.
    fn arrange(&mut self, on: bool) {
        if self.live.editing == on {
            return;
        }
        self.let_go();
        (self.live.editing, self.live.picked) = (on, on.then_some(Item::Camera));
        (self.live.mark, self.live.hot) = (None, None);
        let (w, h) = Live::size(on);
        let p = &mut self.live.pop;
        (p.width, p.max_height) = (w, h);
        let Some((old_w, old_h)) = p.canvas.as_ref().map(|c| (c.w, c.h)) else { return };
        // The right edge stays where it is, and so does the middle.
        let (area, scale) = p.room(Space::default());
        let px = |v: f32| (v * scale).round() as i32;
        let (w, h, m) = (px(w) + 2 * px(MARGIN), px(h) + 2 * px(MARGIN), px(MARGIN));
        let inside = |v: i32, low: i32, high: i32| v.min(high + m).max(low - m);
        let x = inside(p.at.0 + old_w - w, area.left, area.right - w);
        let y = inside(p.at.1 + (old_h - h) / 2, area.top, area.bottom - h);
        p.moved_to(x, y);
        p.open(&self.gfx, Live::size(on).1, Space::default());
        p.opened = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or(p.opened); // it was there all the time
        p.renew_glass();
        stay_out(p.hwnd);
        self.live.picture = None;
        self.send_size();
        self.paint_live(true);
    }

    fn open_form(&mut self) {
        if self.live.recording() {
            return; // a new device in the middle of a take would be heard and seen
        }
        self.live.with_form = true;
        self.arrange(true);
        self.open_live();
        if !self.form.pop.is_open() {
            self.form.opened();
            let new = |f: &String| self.form.thumbs.iter().all(|t| t.0 != *f);
            let files = self.setup.over.iter().map(|o| o.file.clone()).filter(new).collect();
            self.read(files, false, None);
            self.form.pop.open(&self.gfx, form::HEIGHT, Space::default());
            self.paint_form();
            self.timer(TIMER_OPENING, Some(10));
        }
        let h = self.form.pop.hwnd;
        // SAFETY: our own window.
        unsafe {
            let _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(h);
            let _ = SetFocus(Some(h));
        }
    }
    fn close_form(&mut self) {
        if self.form.listening.take().is_some() {
            self.keys(false);
        }
        self.form.pop.close();
        self.live.with_form = false;
        self.arrange(false);
        self.setup.done = true;
        let _ = self.setup.save();
        if std::mem::take(&mut self.then_pick) {
            self.pick();
        }
    }

    fn paint_live(&self, all: bool) {
        self.live.draw(&self.gfx, &self.setup, all);
        self.live.pop.present();
    }
    fn paint_form(&self) {
        self.form.draw(&self.gfx, &self.setup);
        self.form.pop.present();
    }

    // ---- shortcuts ----

    fn take_key(&mut self) {
        // SAFETY: shortcuts of our own window.
        unsafe {
            let _ = UnregisterHotKey(Some(self.main), HOT_RECORD);
            let k = config::any_key(&self.setup.record_key);
            let ok = k.is_some_and(|(m, vk)| RegisterHotKey(Some(self.main), HOT_RECORD, HOT_KEY_MODIFIERS(m) | MOD_NOREPEAT, vk).is_ok());
            self.live.taken = !ok;
            self.form.taken = (!ok).then_some(1);
        }
    }
    /// While a new shortcut is pressed, the old ones must not react. Zack itself has the one for the area.
    fn keys(&mut self, listening: bool) {
        install::tell_running(if listening { install::KEYS_OFF } else { install::KEYS_ON });
        if listening {
            // SAFETY: as above.
            unsafe {
                let _ = UnregisterHotKey(Some(self.main), HOT_RECORD);
            }
        } else {
            let _ = self.setup.save(); // Zack reads it from there
            self.take_key();
        }
    }

    // ---- recording ----

    fn record(&mut self) {
        if self.live.busy || (self.picker.is_some() && !self.live.recording()) {
            return;
        }
        if self.live.recording() {
            self.send(Cmd::Stop);
            (self.live.started, self.live.busy) = (None, true);
            self.draw_ring();
            return self.paint_live(true);
        }
        if self.area.is_none() {
            return self.pick();
        }
        if self.form.pop.is_open() {
            self.then_pick = false;
            self.close_form();
        }
        self.arrange(false);
        self.live.note = None;
        self.live.started = Some(Instant::now());
        self.aim(); // another program may be there by now
        let folder = if self.setup.folder.is_empty() { shell::videos().join("Zack") } else { PathBuf::from(&self.setup.folder) };
        self.send(Cmd::Record(new_file(&folder)));
    }

    fn news(&mut self) {
        let Some(s) = &self.session else { return };
        let (status, saved) = {
            let mut s = s.shared.status.lock().unwrap();
            let saved = s.saved.take();
            (s.clone(), saved)
        };
        self.live.heard(status.mic, status.sound);
        self.form.levels = self.live.levels;
        self.form.status = status.clone();
        self.live.status = status;
        if let Some(r) = saved {
            (self.live.started, self.live.busy) = (None, false);
            self.draw_ring();
            match r {
                Ok(p) if self.setup.folder.is_empty() => self.ask(self.live.pop.hwnd, move |h| save_as(h, &p)),
                Ok(p) => self.live.note = Some(Note::Saved(p)),
                Err(e) => self.live.note = Some(Note::Failed(e)),
            }
        }
        self.paint_live(true);
        if self.form.pop.is_open() {
            self.paint_form();
        }
    }

    /// Shows a dialog on a thread of its own, so that everything else keeps running.
    /// It belongs to one of our windows and so stays in front of whatever is being recorded.
    fn ask(&self, owner: HWND, dialog: impl FnOnce(HWND) -> Option<Answer> + Send + 'static) {
        let (answers, n, owner) = (self.answers.clone(), Notify::new(self.main), owner.0 as isize);
        std::thread::spawn(move || {
            shell::init_com();
            if let Some(a) = dialog(HWND(owner as *mut _)) {
                answers.lock().unwrap().push(a);
                n.send(MSG_ANSWER);
            }
        });
    }
    /// Looks at files for the overlays, one after the other, so that they arrive in this order.
    fn read(&self, files: Vec<String>, new: bool, at: Option<(f32, f32)>) {
        if files.is_empty() {
            return;
        }
        let (answers, n) = (self.answers.clone(), Notify::new(self.main));
        std::thread::spawn(move || {
            shell::init_mta();
            // SAFETY: counted by Media Foundation, and everything opened in between is gone by then.
            unsafe {
                let ready = MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok();
                for file in files {
                    let got = layer::thumb(&file, 104);
                    answers.lock().unwrap().push(Answer::Read(Box::new(Read { file, new, at, got })));
                    n.send(MSG_ANSWER);
                }
                if ready {
                    let _ = MFShutdown();
                }
            }
        });
    }
    fn has_read(&mut self, r: Read) {
        let got = match r.got {
            Ok((small, size)) => {
                if r.new && self.setup.over.len() < MOST {
                    self.setup.put_over(r.file.clone(), size, r.at);
                    self.changed();
                    let _ = self.setup.save();
                }
                Ok(small)
            }
            Err(w) => {
                if r.new {
                    self.form.problem = Some(format!("{}: {}", form::why(w), form::file_name(&r.file)));
                }
                Err(w)
            }
        };
        self.form.thumbs.retain(|t| t.0 != r.file);
        self.form.thumbs.push((r.file, got));
    }
    /// Files were dropped on one of the windows.
    fn dropped(&mut self, hwnd: HWND, d: HDROP) {
        let mut p = POINT::default();
        // SAFETY: the handle comes with the message and is released here.
        let files = unsafe {
            let _ = DragQueryPoint(d, &mut p);
            let f = shell::dropped_files(d);
            DragFinish(d);
            f
        };
        if self.live.recording() || self.live.busy {
            return;
        }
        let (x, y) = self.live.pop.point(LPARAM((p.y as isize) << 16 | (p.x as isize & 0xffff)));
        let (v, step) = (self.live.video(), self.live.step());
        let at = (hwnd == self.live.pop.hwnd && v.contains(x, y)).then_some(((x - v.x) * step, (y - v.y) * step));
        self.open_form();
        self.form.problem = None;
        self.read(files.into_iter().take(MOST).collect(), true, at);
    }

    fn answered(&mut self) {
        let answers = std::mem::take(&mut *self.answers.lock().unwrap());
        for a in answers {
            match a {
                Answer::Folder(p) => {
                    self.setup.folder = p.display().to_string();
                    self.changed();
                }
                Answer::Saved(p) => self.live.note = Some(Note::Saved(p)),
                Answer::Failed(e) => self.live.note = Some(Note::Failed(e)),
                Answer::Files(f) => self.read(f, true, None),
                Answer::Read(r) => self.has_read(*r),
            }
        }
        self.paint_live(true);
        if self.form.pop.is_open() {
            self.paint_form();
        }
    }

    /// The user has changed something in the setup.
    fn changed(&mut self) {
        self.send(Cmd::Setup(Box::new(self.setup.clone())));
        if matches!(self.live.picked, Some(Item::Over(i)) if i >= self.setup.over.len()) {
            self.live.picked = None;
        }
        if self.picker.is_none() && self.area.is_some_and(|a| self.seen(a) != self.ringed) {
            self.draw_ring();
        }
        if self.form.pop.is_open() {
            self.paint_form();
        }
    }

    // ---- mouse and keyboard ----

    fn wish(&mut self, w: Wish) {
        match w {
            Wish::Nothing => {}
            Wish::Paint => self.paint_form(),
            Wish::Changed => {
                let before = self.ringed;
                self.changed();
                if before != self.ringed {
                    self.aim(); // perhaps another program now
                }
                self.paint_live(true);
            }
            Wish::Nudge(dx, dy) => {
                if let Some((i, f)) = self.live.picked.and_then(|i| Some((i, self.live.frame(&self.setup, i)?))) {
                    self.put(i, arrange::inside(Part { x: f.x + dx, y: f.y + dy, ..f }));
                    self.changed();
                    self.paint_live(true);
                    let _ = self.setup.save();
                }
            }
            Wish::Listen(on) => {
                self.keys(on);
                self.paint_form();
            }
            Wish::Devices(cameras) => {
                self.list = cameras;
                // SAFETY: our own window.
                unsafe {
                    let _ = PostMessageW(Some(self.main), MSG_LIST, WPARAM(0), LPARAM(0));
                }
            }
            Wish::Folder => {
                let from = self.setup.folder.clone();
                self.ask(self.form.pop.hwnd, move |h| choose_folder(h, &from).map(Answer::Folder));
            }
            Wish::Add => self.ask(self.form.pop.hwnd, |h| dialog::choose_files(h).map(Answer::Files)),
            Wish::Close => self.close_form(),
        }
        self.live.mark = self.form.over().filter(|_| self.live.editing);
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

    fn form_message(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let (x, y) = self.form.pop.point(l);
        let wish = match msg {
            WM_MOUSEMOVE => {
                self.track(self.form.pop.hwnd);
                self.form.on_move(&self.gfx, &mut self.setup, x, y)
            }
            WM_MOUSELEAVE => {
                self.tracking = None;
                self.form.on_move(&self.gfx, &mut self.setup, -99.0, -99.0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if Form::draggable(x, y) => return drag_window(self.form.pop.hwnd),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                // SAFETY: our own window; released on button up.
                unsafe { SetCapture(self.form.pop.hwnd) };
                self.form.on_click(&self.gfx, &mut self.setup, x, y)
            }
            WM_LBUTTONUP => {
                self.form.on_release();
                let _ = self.setup.save();
                // SAFETY: matches SetCapture above.
                unsafe {
                    let _ = ReleaseCapture();
                }
                Wish::Nothing
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => self.form.on_key(&mut self.setup, w.0 as u32),
            WM_MOVE => {
                self.form.pop.moved_to((l.0 & 0xffff) as i16 as i32, (l.0 >> 16 & 0xffff) as i16 as i32);
                Wish::Nothing
            }
            WM_EXITSIZEMOVE => {
                self.form.pop.renew_glass();
                stay_out(self.form.pop.hwnd);
                Wish::Paint
            }
            WM_CLOSE => Wish::Close,
            _ => return false,
        };
        self.wish(wish);
        true
    }

    fn pane(&mut self, i: Item) -> Option<&mut Pane> {
        match i {
            Item::Camera => Some(&mut self.setup.cam),
            Item::Screen => Some(&mut self.setup.screen),
            Item::Over(_) => None,
        }
    }
    /// The size of what a pane shows.
    fn source(&self, i: Item) -> (f32, f32) {
        match (i, &self.live.status.camera, self.area) {
            (Item::Camera, Seen::On(w, h, _), _) => (*w as f32, *h as f32),
            (Item::Screen, _, Some(a)) => ((a.right - a.left) as f32, (a.bottom - a.top) as f32),
            (Item::Screen, ..) => (self.setup.screen.frame.w, self.setup.screen.frame.h),
            _ => (1920.0, 1080.0),
        }
    }
    /// Gives an item this place in the video.
    fn put(&mut self, i: Item, f: Part) {
        if let Item::Over(i) = i {
            if let Some(o) = self.setup.over.get_mut(i) {
                (o.x, o.y, o.w) = (f.x + f.w / 2.0, f.y + f.h / 2.0, f.w);
            }
        } else if let Some(p) = self.pane(i) {
            p.frame = arrange::whole_pixels(f);
        }
    }

    /// Like a sticker: what was touched last lies on top.
    fn raise(&mut self, i: Item) -> Item {
        use live::Hot;
        let Item::Over(i) = i else { return i };
        let last = self.setup.over.len() - 1;
        if i != last {
            let o = self.setup.over.remove(i);
            self.setup.over.push(o);
            if i < self.live.status.looks.len() {
                let l = self.live.status.looks.remove(i);
                self.live.status.looks.push(l);
            }
            self.live.picked = Some(Item::Over(last));
            if let Some(Hot::Item(h)) = &mut self.live.hot {
                *h = Item::Over(last);
            }
        }
        Item::Over(last)
    }

    /// Where an item snaps while it is moved or resized.
    fn lines(&self, item: Item) -> Lines {
        if held(VK_CONTROL.0 as i32) {
            return Lines::default();
        }
        let (w, h) = (W as f32, H as f32);
        let mut l = Lines { middles: [vec![w / 2.0], vec![h / 2.0]], edges: [vec![0.0, w], vec![0.0, h]] };
        for (i, p) in [(Item::Camera, self.setup.cam), (Item::Screen, self.setup.screen)] {
            let f = p.frame;
            if i != item {
                l.edges[0].extend([f.x, f.x + f.w]);
                l.edges[1].extend([f.y, f.y + f.h]);
            }
            if let Item::Over(_) = item {
                l.middles[0].push(f.x + f.w / 2.0);
                l.middles[1].extend([f.y + f.h / 2.0, f.y + f.h]); // also on the seam
            }
        }
        l
    }

    /// The mouse has moved by this many pixels of the video since it took hold of something.
    fn pulled(&mut self, act: Act, dx: f32, dy: f32) {
        match act {
            Act::Shift(i, from) => {
                let size = self.source(i);
                if let Some(p) = self.pane(i) {
                    *p = from.pan(size, dx, dy);
                }
            }
            Act::Move(i, from) => {
                let i = self.raise(i);
                if let Some(p) = &mut self.pull {
                    p.act = Act::Move(i, from);
                }
                let (to, guides) = arrange::moved(from, dx, dy, &self.lines(i));
                self.live.guides = guides;
                self.put(i, to);
            }
            Act::Size(i, grip, from) => {
                let pane = self.pane(i).is_some();
                let free = pane && held(VK_SHIFT.0 as i32);
                let limits = if pane { (arrange::LEAST, arrange::MOST) } else { Over::WIDTHS };
                let (to, guides) = arrange::sized(from, grip, (dx, dy), free, limits, &self.lines(i));
                self.live.guides = guides;
                self.put(i, to);
            }
        }
        self.changed();
        self.paint_live(false);
    }

    /// Ends a pull. Returns what it was, and whether anything moved.
    fn let_go(&mut self) -> Option<(Act, bool)> {
        let p = self.pull.take()?;
        (self.live.pulling, self.live.guides) = (false, (None, None));
        // SAFETY: matches SetCapture when it began.
        unsafe {
            let _ = ReleaseCapture();
        }
        let _ = self.setup.save();
        Some((p.act, p.moved))
    }

    fn take_hold(&mut self, x: f32, y: f32, act: Act) {
        self.pull = Some(Pull { from: (x, y), act, moved: false });
        // SAFETY: our own window; released when the button goes up.
        unsafe { SetCapture(self.live.pop.hwnd) };
        self.paint_live(true);
    }

    /// The pointer shows what would happen.
    fn cursor(&self) {
        use live::Hot;
        let c = match self.live.hot {
            Some(Hot::Grip(0, _)) => IDC_SIZENS,
            Some(Hot::Grip(_, 0)) => IDC_SIZEWE,
            Some(Hot::Grip(x, y)) => {
                if x == y {
                    IDC_SIZENWSE
                } else {
                    IDC_SIZENESW
                }
            }
            Some(Hot::Item(_)) => IDC_SIZEALL,
            _ => IDC_ARROW,
        };
        // SAFETY: a pointer that belongs to Windows.
        unsafe {
            SetCursor(LoadCursorW(None, c).ok());
        }
    }

    fn live_message(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        use live::Hot;
        let (x, y) = self.live.pop.point(l);
        match msg {
            WM_MOUSEMOVE | WM_MOUSELEAVE => {
                if let Some(p) = &mut self.pull {
                    let (dx, dy) = (x - p.from.0, y - p.from.1);
                    if msg == WM_MOUSEMOVE && (p.moved || dx.abs().max(dy.abs()) > 2.0) {
                        p.moved = true;
                        let (act, step) = (p.act, self.live.step());
                        self.live.pulling = !matches!(act, Act::Shift(..));
                        self.pulled(act, dx * step, dy * step);
                    }
                    return true;
                }
                self.mouse = (x, y);
                if msg == WM_MOUSEMOVE {
                    self.track(self.live.pop.hwnd);
                } else {
                    self.tracking = None;
                }
                let hot = if msg == WM_MOUSEMOVE { self.live.at(&self.gfx, &self.setup, x, y) } else { None };
                if std::mem::replace(&mut self.live.hot, hot) != hot {
                    self.cursor();
                    self.paint_live(true);
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let hit = self.live.at(&self.gfx, &self.setup, x, y);
                match hit {
                    None if self.live.editing && self.live.video().contains(x, y) => {
                        self.live.picked = None;
                        self.paint_live(true);
                    }
                    None => return drag_window(self.live.pop.hwnd),
                    Some(Hot::Arrange) => self.arrange(!self.live.editing),
                    Some(Hot::Close) if self.live.recording() => self.record(), // stops; nothing gets lost
                    Some(Hot::Close) if self.live.busy => {}
                    Some(Hot::Close) => quit(),
                    Some(Hot::Area) => self.pick(),
                    Some(Hot::Record) => self.record(),
                    Some(Hot::Setup) => self.open_form(),
                    Some(Hot::Item(i)) if self.live.editing => {
                        self.live.picked = Some(i);
                        let size = self.source(i);
                        if msg == WM_LBUTTONDBLCLK
                            && let Some(p) = self.pane(i)
                        {
                            *p = p.whole(size);
                            self.changed();
                            let _ = self.setup.save();
                            self.paint_live(true);
                        } else if let Some(f) = self.live.frame(&self.setup, i) {
                            self.take_hold(x, y, Act::Move(i, f));
                        }
                    }
                    Some(Hot::Item(i)) => {
                        if let Some(p) = self.pane(i).copied() {
                            self.take_hold(x, y, Act::Shift(i, p));
                        }
                    }
                    Some(Hot::Grip(gx, gy)) => {
                        if let Some((i, f)) = self.live.picked.and_then(|i| Some((i, self.live.frame(&self.setup, i)?))) {
                            self.take_hold(x, y, Act::Size(i, (gx, gy), f));
                        }
                    }
                    Some(h @ (Hot::Play | Hot::Folder)) => {
                        if let Some(Note::Saved(p)) = &self.live.note {
                            let p = p.display().to_string();
                            if h == Hot::Play { shell::open(&Target::File(p)) } else { shell::show_in_folder(&p) }
                        }
                    }
                    Some(Hot::Hide) => {
                        self.live.note = None;
                        self.paint_live(true);
                    }
                }
            }
            WM_RBUTTONDOWN if self.live.editing && self.pull.is_none() => {
                if let Some(Hot::Item(i)) = self.live.at(&self.gfx, &self.setup, x, y)
                    && let Some(p) = self.pane(i).copied()
                {
                    self.live.picked = Some(i);
                    self.take_hold(x, y, Act::Shift(i, p));
                }
            }
            WM_LBUTTONUP | WM_RBUTTONUP if self.pull.is_some() => {
                let screen = match self.let_go() {
                    Some((Act::Move(Item::Screen, _), false)) if self.area.is_none() => {
                        self.pick(); // nothing there yet that could be arranged
                        return true;
                    }
                    Some((Act::Shift(i, _) | Act::Move(i, _) | Act::Size(i, ..), true)) => i == Item::Screen,
                    _ => false,
                };
                if screen && self.area.is_some() {
                    self.aim(); // perhaps another program now
                }
                self.paint_live(true);
            }
            WM_CAPTURECHANGED if self.pull.is_some() && l.0 != self.live.pop.hwnd.0 as isize => {
                self.let_go();
                self.paint_live(true);
            }
            WM_SETCURSOR if l.0 & 0xffff == HTCLIENT as isize => self.cursor(),
            WM_MOUSEWHEEL if self.pull.is_none() => {
                let item = match self.live.hot {
                    Some(Hot::Item(i)) => i,
                    Some(Hot::Grip(..)) => self.live.picked.unwrap_or(Item::Camera),
                    _ => return true,
                };
                let closer = (w.0 >> 16) as i16 > 0;
                if let Item::Over(i) = item {
                    let Some(o) = self.setup.over.get_mut(i) else { return true };
                    let w = o.w * if closer { 1.06 } else { 1.0 / 1.06 };
                    // Exactly as wide as the video, if it is nearly that.
                    o.w = if (w / W as f32 - 1.0).abs() < 0.025 { W as f32 } else { w.clamp(Over::WIDTHS.0, Over::WIDTHS.1) };
                } else {
                    let (v, step, size) = (self.live.video(), self.live.step(), self.source(item));
                    let (x, y) = ((self.mouse.0 - v.x) * step, (self.mouse.1 - v.y) * step);
                    if let Some(p) = self.pane(item) {
                        let (u, v) = ((x - p.frame.x) / p.frame.w, (y - p.frame.y) / p.frame.h);
                        *p = p.zoomed(size, if closer { 1.08 } else { 1.0 / 1.08 }, u.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
                    }
                }
                self.changed();
                self.paint_live(false);
                let _ = self.setup.save();
            }
            WM_MOVE => self.live.pop.moved_to((l.0 & 0xffff) as i16 as i32, (l.0 >> 16 & 0xffff) as i16 as i32),
            WM_MOUSEACTIVATE => return false,
            WM_EXITSIZEMOVE => {
                self.live.pop.renew_glass();
                stay_out(self.live.pop.hwnd);
                self.paint_live(true);
            }
            _ => return false,
        }
        true
    }

    fn message(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        if msg == WM_DROPFILES {
            self.dropped(hwnd, HDROP(w.0 as *mut _));
            return true;
        }
        if hwnd == self.live.pop.hwnd && self.live.pop.is_open() {
            return self.live_message(msg, w, l);
        }
        if hwnd == self.form.pop.hwnd && self.form.pop.is_open() {
            return self.form_message(msg, w, l);
        }
        if let Some(p) = &mut self.picker
            && p.hwnd == hwnd
        {
            let cancel = matches!(msg, WM_RBUTTONDOWN | WM_CLOSE) || (msg == WM_KEYDOWN && w.0 == VK_ESCAPE.0 as usize);
            if cancel {
                self.picked(None);
                return true;
            }
            return match p.on_message(&self.gfx, msg, l) {
                Picked::Nothing => false,
                Picked::Moved => true,
                Picked::Done => {
                    let a = p.area;
                    self.picked(Some(a));
                    true
                }
            };
        }
        match msg {
            MSG_COMMAND if w.0 == Ask::Quit as usize => quit(),
            MSG_COMMAND => self.command(w.0),
            WM_HOTKEY => self.record(),
            MSG_NEWS => self.news(),
            MSG_ANSWER => self.answered(),
            MSG_PICTURE => {
                let i = self.session.as_ref().and_then(|s| s.shared.preview.lock().unwrap().take());
                if let Some(i) = i {
                    self.live.show_picture(&i);
                    self.paint_live(false);
                }
            }
            WM_TIMER if w.0 == TIMER_LOOK => {
                if let Some(p) = &mut self.picker {
                    p.look(&self.gfx);
                }
            }
            WM_TIMER => {
                let mut busy = false;
                for p in [&self.live.pop, &self.form.pop] {
                    if p.is_open() {
                        p.present();
                        busy |= p.opened.elapsed() < Duration::from_millis(160);
                    }
                }
                if !busy {
                    self.timer(TIMER_OPENING, None);
                }
            }
            WM_DISPLAYCHANGE => {
                if self.picker.is_some() {
                    self.picked(None);
                }
                self.aim();
                return false;
            }
            _ => return false,
        }
        true
    }

    fn chosen(&mut self, i: usize) {
        let list = if self.list { &self.form.cameras } else { &self.form.mics };
        // First the one that Windows would take, then all by name, then none.
        let id = match i.checked_sub(1 + !self.list as usize) {
            None => String::new(),
            Some(i) => list.get(i).map_or(NONE.to_owned(), |d| d.id.clone()),
        };
        *(if self.list { &mut self.setup.camera } else { &mut self.setup.mic }) = id;
        self.changed();
        let _ = self.setup.save();
    }
}

fn quit() {
    // SAFETY: ends our message loop; the recording is finished on the way out.
    unsafe { PostQuitMessage(0) };
}

fn drag_window(h: HWND) -> bool {
    const MOVE: usize = 0xF012; // SC_MOVE with the mouse
    // SAFETY: Windows moves our own window until the button is released.
    unsafe {
        let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(MOVE), LPARAM(0));
    }
    true
}

/// The native list of devices. It runs its own message loop, so nobody may hold `APP` meanwhile.
fn show_list(main: HWND) {
    let asked = APP.with(|a| {
        let a = a.borrow();
        let a = a.as_ref()?;
        let (list, hot, now) =
            if a.list { (&a.form.cameras, form::Hot::Camera, &a.setup.camera) } else { (&a.form.mics, form::Hot::Mic, &a.setup.mic) };
        let mut items: Vec<(String, bool)> = vec![];
        if !a.list {
            items.push((t("The one Windows uses").to_owned(), now.is_empty()));
        }
        items.extend(list.iter().enumerate().map(|(i, d)| (d.name.clone(), d.id == *now || (a.list && now.is_empty() && i == 0))));
        items.push((if a.list { t("No camera") } else { t("No microphone") }.to_owned(), now == NONE));
        let r = a.form.place_of(&a.gfx, &a.setup, hot);
        let c = a.form.pop.canvas.as_ref()?;
        let at = |v: f32| ((v + MARGIN) * c.scale) as i32;
        Some((items, a.form.pop.at.0 + at(r.x), a.form.pop.at.1 + at(r.bottom() + 4.0), a.form.pop.hwnd))
    });
    let Some((items, x, y, owner)) = asked else { return };
    // SAFETY: the menu is destroyed after use.
    let n = unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        for (i, (name, on)) in items.iter().enumerate() {
            let l = wide(&name.replace('&', "&&"));
            let _ = AppendMenuW(m, if *on { MF_STRING | MF_CHECKED } else { MF_STRING }, i + 1, PCWSTR(l.as_ptr()));
        }
        let _ = SetForegroundWindow(owner);
        let r = TrackPopupMenu(m, TPM_RETURNCMD, x, y, None, main, None);
        let _ = DestroyMenu(m);
        r.0
    };
    if n > 0 {
        // Numbered from 1, so that 0 is "the one Windows uses", which only microphones have.
        APP.with(|a| {
            if let Some(a) = a.borrow_mut().as_mut() {
                a.chosen(n as usize);
            }
        });
    }
}

mod dialog {
    use super::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;

    fn folder(p: &Path) -> Option<IShellItem> {
        let p = wide(&p.to_string_lossy());
        // SAFETY: NUL-terminated string.
        unsafe { SHCreateItemFromParsingName(PCWSTR(p.as_ptr()), None) }.ok()
    }
    fn path(i: &IShellItem) -> Option<PathBuf> {
        // SAFETY: the string is freed after copying.
        unsafe {
            let p = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            s.map(PathBuf::from)
        }
    }

    pub fn save(owner: HWND, p: &Path) -> Option<PathBuf> {
        // SAFETY: plain COM calls; the strings live until the dialog is closed.
        unsafe {
            let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("MP4"), pszSpec: w!("*.mp4") }]).ok()?;
            d.SetDefaultExtension(w!("mp4")).ok()?;
            let name = wide(&p.file_name()?.to_string_lossy());
            d.SetFileName(PCWSTR(name.as_ptr())).ok()?;
            if let Some(f) = folder(&shell::videos()) {
                let _ = d.SetDefaultFolder(&f);
            }
            d.Show(Some(owner)).ok()?;
            path(&d.GetResult().ok()?)
        }
    }
    pub fn choose_files(owner: HWND) -> Option<Vec<String>> {
        let kinds = wide(&layer::KINDS.map(|k| format!("*.{k}")).join(";"));
        // SAFETY: as above.
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            d.SetOptions(d.GetOptions().ok()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST).ok()?;
            let all = [(w!("PNG, GIF, WebM, MOV …"), PCWSTR(kinds.as_ptr())), (w!("*.*"), w!("*.*"))];
            d.SetFileTypes(&all.map(|(n, s)| COMDLG_FILTERSPEC { pszName: n, pszSpec: s })).ok()?;
            d.Show(Some(owner)).ok()?;
            let l = d.GetResults().ok()?;
            let one = |i| Some(path(&l.GetItemAt(i).ok()?)?.to_string_lossy().into_owned());
            Some((0..l.GetCount().ok()?).filter_map(one).take(MOST).collect())
        }
    }
    pub fn choose_folder(owner: HWND, from: &str) -> Option<PathBuf> {
        // SAFETY: as above.
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            d.SetOptions(d.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
            if let Some(f) = folder(Path::new(from)).filter(|_| !from.is_empty()).or_else(|| folder(&shell::videos())) {
                let _ = d.SetFolder(&f);
            }
            d.Show(Some(owner)).ok()?;
            path(&d.GetResult().ok()?)
        }
    }
}
use dialog::choose_folder;

/// Asks where the finished video should go. If the user cancels, it stays where it is: a take is never deleted.
fn save_as(owner: HWND, p: &Path) -> Option<Answer> {
    let Some(to) = dialog::save(owner, p) else { return Some(Answer::Saved(p.to_owned())) };
    Some(match move_file(p, &to) {
        Ok(()) => {
            // The folder was only made for this video; if there are others in it, it stays.
            let _ = p.parent().map(std::fs::remove_dir);
            Answer::Saved(to)
        }
        Err(e) => Answer::Failed(format!("{e} {}", p.display())),
    })
}

/// Also works from one drive to another.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if from == to || std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)?;
    std::fs::remove_file(from)
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: standard window procedure; every pointer comes from Windows.
    unsafe {
        match msg {
            MSG_LIST => {
                show_list(hwnd);
                return LRESULT(0);
            }
            WM_ERASEBKGND => {
                // The plain windows carry the brush they are filled with.
                let b = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                let mut r = RECT::default();
                if b != 0 && GetClientRect(hwnd, &mut r).is_ok() {
                    FillRect(HDC(w.0 as *mut _), &r, HBRUSH(b as *mut _));
                }
                return LRESULT(1);
            }
            // The PC shuts down: Windows waits for the answer, and until then the file is finished.
            WM_ENDSESSION if w.0 != 0 => {
                drop(APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.take())));
                return LRESULT(0);
            }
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

/// Media Foundation is missing in the "N" editions of Windows until the user adds it.
fn can_record() -> bool {
    // SAFETY: constant names of system libraries.
    unsafe { [w!("mfplat.dll"), w!("mf.dll"), w!("mfreadwrite.dll")].iter().all(|l| LoadLibraryW(*l).is_ok()) }
}

/// Runs until the preview is closed.
pub fn run(a: Ask) -> Result<()> {
    if tell(a) {
        return Ok(());
    }
    if !can_record() {
        let e = t("Windows is missing its media features. Add the Media Feature Pack under Settings, Apps, Optional features.");
        install::report(&e);
        return Ok(());
    }
    // SAFETY: standard window creation and message loop.
    unsafe {
        shell::init_com();
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        for (name, cursor) in [(CLASS, IDC_ARROW), (WINDOW, IDC_ARROW)] {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: module,
                hCursor: LoadCursorW(None, cursor)?,
                hIcon: own_icon(),
                lpszClassName: name,
                ..Default::default()
            });
        }
        let main = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!("Zack Recorder"), WS_POPUP, 0, 0, 0, 0, None, None, Some(module), None)?;
        let live = Pop::new(window("Zack Recorder Preview", QUIET)?, Live::size(false).0, Live::size(false).1, Place::Middle).sticky();
        let form = window("Zack Recorder Setup", WS_EX_LAYERED | WS_EX_APPWINDOW)?;
        let form = Pop::new(form, form::WIDTH, form::HEIGHT, Place::Middle).sticky();
        for h in [live.hwnd, form.hwnd] {
            DragAcceptFiles(h, true);
        }
        let app = App {
            main,
            gfx: Gfx::new()?,
            setup: Setup::load(),
            session: None,
            live: Live::new(live),
            form: Form::new(form),
            ring: Ring::new()?,
            picker: None,
            area: None,
            then_pick: false,
            pull: None,
            mouse: (0.0, 0.0),
            ringed: RECT::default(),
            list: false,
            answers: Arc::default(),
            tracking: None,
        };
        APP.with(|x| *x.borrow_mut() = Some(app));
        let _ = PostMessageW(Some(main), MSG_COMMAND, WPARAM(a as usize), LPARAM(0));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        drop(APP.with(|a| a.borrow_mut().take()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_video_can_be_moved() {
        let d = std::env::temp_dir().join(format!("zack-rec-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (a, b) = (d.join("a.mp4"), d.join("b.mp4"));
        std::fs::write(&a, b"new").unwrap();
        std::fs::write(&b, b"old").unwrap();
        move_file(&a, &b).unwrap();
        assert!(!a.exists() && std::fs::read(&b).unwrap() == b"new");
        move_file(&b, &b).unwrap();
        assert!(b.exists());
        std::fs::remove_dir_all(d).unwrap();
    }
}
