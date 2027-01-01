//! The recorder's windows. All of them stay out of the recording.

pub mod form;
pub mod live;
pub mod pick;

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
use crate::ui::{MSG_COMMAND, own_icon};
use form::{Form, Wish};
use live::{Live, Note};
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

/// What the mouse is holding on to, and where that was in the beginning.
#[derive(Clone, Copy)]
enum Pull {
    Camera((f32, f32)),
    Over(usize, (f32, f32)),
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
    /// Where the mouse took hold of something on the preview.
    pull: Option<(f32, f32, Pull)>,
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

/// How far the camera picture is shifted after it was pulled by `dx`, `dy` on the preview.
fn pulled(s: &Setup, from: (f32, f32), camera: (u32, u32), dx: f32, dy: f32) -> (f32, f32) {
    let (w, h) = (camera.0 as f32, camera.1 as f32);
    let p = Part::crop(w, h, W as f32 / s.split() as f32, s.zoom, 0.0, 0.0);
    let k = p.w / live::VIDEO.w; // camera pixels for each step on the preview
    let one = |from: f32, d: f32, spare: f32| if spare < 1.0 { from } else { (from - 2.0 * d * k / spare).clamp(-1.0, 1.0) };
    (one(from.0, dx, w - p.w), one(from.1, dy, h - p.h))
}

/// Moves the middle of something onto a line of `middles`, or an edge of it onto one of `edges`, if one is near.
fn snapped(at: f32, half: f32, middles: &[f32], edges: &[f32]) -> (f32, Option<f32>) {
    let edges = edges.iter().flat_map(|&l| [(l + half, l), (l - half, l)]);
    let all = middles.iter().map(|&l| (l, l)).chain(edges);
    let best = all.min_by(|a, b| (a.0 - at).abs().total_cmp(&(b.0 - at).abs()));
    best.filter(|b| (b.0 - at).abs() < 14.0).map_or((at, None), |b| (b.0, Some(b.1)))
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
            self.picker = Picker::open(&self.gfx, self.setup.aspect()).ok();
            self.timer(TIMER_LOOK, Some(60)); // windows may come and go below a mouse that stands still
        }
    }
    fn picked(&mut self, area: Option<RECT>) {
        self.timer(TIMER_LOOK, None);
        self.picker = None;
        if let Some(a) = area {
            self.area = Some(a);
            self.open_live();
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
        let program = program_in(&a);
        let here = RECT { left: a.left - all.left, top: a.top - all.top, right: a.right - all.left, bottom: a.bottom - all.top };
        let source = Source::Monitor(m.0 as isize, here);
        // Tests record a window of their own instead of the real screen.
        #[cfg(debug_assertions)]
        let source = std::env::var("ZACK_TEST_WINDOW").ok().and_then(|h| h.parse().ok()).map_or(source, Source::Window);
        self.send(Cmd::Area(Some(source), program.as_ref().map(|p| p.0)));
        self.live.program = program.map(|p| p.1).unwrap_or_default();
        self.ring.show(&a, if self.live.recording() { 0x3F3BFF } else { 0xFFFFFF });
        self.paint_live(true);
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
        let x = all.right - px(live::WIDTH + MARGIN + 20.0);
        let y = (all.top + all.bottom - px(live::HEIGHT + 2.0 * MARGIN)) / 2;
        self.live.pop.moved_to(x, y);
        self.live.pop.open(&self.gfx, live::HEIGHT, Space::default());
        let Some(c) = &self.live.pop.canvas else { return };
        let (w, h) = ((live::VIDEO.w * c.scale) as u32, (live::VIDEO.h * c.scale) as u32);
        let s = Session::start(self.setup.clone(), Notify::new(self.main), MSG_PICTURE, MSG_NEWS);
        s.send(Cmd::Preview(w, h));
        self.session = Some(s);
        self.take_key();
        self.paint_live(true);
        // SAFETY: our own window.
        unsafe {
            let _ = ShowWindow(self.live.pop.hwnd, SW_SHOWNOACTIVATE);
        }
        self.timer(TIMER_OPENING, Some(10));
    }

    fn open_form(&mut self) {
        if self.live.recording() {
            return; // a new device in the middle of a take would be heard and seen
        }
        self.open_live();
        if !self.form.pop.is_open() {
            self.form.opened();
            self.live.editing = true;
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
        (self.live.editing, self.live.mark, self.live.hot) = (false, None, None);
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
            if let Some(a) = self.area {
                self.ring.show(&a, 0xFFFFFF);
            }
            return self.paint_live(true);
        }
        if self.area.is_none() {
            return self.pick();
        }
        if self.form.pop.is_open() {
            self.then_pick = false;
            self.close_form();
        }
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
            if let Some(a) = self.area {
                self.ring.show(&a, 0xFFFFFF);
            }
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
                    self.changed(false);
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
        let v = live::VIDEO;
        let at = (hwnd == self.live.pop.hwnd && v.contains(x, y)).then_some(((x - v.x) * live::STEP, (y - v.y) * live::STEP));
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
                    self.changed(false);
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
    fn changed(&mut self, shape: bool) {
        self.send(Cmd::Setup(Box::new(self.setup.clone())));
        if shape && let Some(a) = self.area {
            // The same place in the new shape.
            self.area = Some(pick::inside(&a, self.setup.aspect(), &a));
            self.aim();
        }
        if self.form.pop.is_open() {
            self.paint_form();
        }
    }

    // ---- mouse and keyboard ----

    fn wish(&mut self, w: Wish, half: bool) {
        match w {
            Wish::Nothing => {}
            Wish::Paint => self.paint_form(),
            Wish::Changed => self.changed(half != self.setup.half),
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
        let half = self.setup.half;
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
        self.wish(wish, half);
        true
    }

    fn move_over(&mut self, i: usize, to: (f32, f32)) {
        let Some(o) = self.setup.over.get(i) else { return };
        if to == (o.x, o.y) {
            return;
        }
        let size = self.live.status.looks.get(i).filter(|l| l.file == o.file).map_or((1, 1), |l| l.size);
        let (p, w, h, split) = (o.part(size), W as f32, H as f32, self.setup.split() as f32);
        let (x, gx) = snapped(to.0.clamp(0.0, w), p.w / 2.0, &[w / 2.0], &[0.0, w]);
        let (y, gy) = snapped(to.1.clamp(0.0, h), p.h / 2.0, &[split / 2.0, split, (split + h) / 2.0], &[0.0, split, h]);
        // Like a sticker: what was touched last lies on top.
        let mut o = self.setup.over.remove(i);
        (o.x, o.y, self.live.guides) = (x, y, (gx, gy));
        self.setup.over.push(o);
        let last = self.setup.over.len() - 1;
        if i != last {
            if i < self.live.status.looks.len() {
                let l = self.live.status.looks.remove(i);
                self.live.status.looks.push(l);
            }
            self.live.hot = Some(live::Hot::Over(last));
            if let Some((_, _, Pull::Over(n, _))) = &mut self.pull {
                *n = last;
            }
        }
        self.changed(false);
    }

    fn live_message(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        use live::Hot;
        let (x, y) = self.live.pop.point(l);
        match msg {
            WM_MOUSEMOVE | WM_MOUSELEAVE => {
                if let Some((x0, y0, pull)) = self.pull {
                    match (pull, &self.live.status.camera) {
                        (Pull::Camera(from), Seen::On(cw, ch, _)) => {
                            self.setup.shift = pulled(&self.setup, from, (*cw, *ch), x - x0, y - y0);
                            self.changed(false);
                        }
                        (Pull::Over(i, from), _) => self.move_over(i, (from.0 + (x - x0) * live::STEP, from.1 + (y - y0) * live::STEP)),
                        _ => {}
                    }
                    return true;
                }
                if msg == WM_MOUSEMOVE {
                    self.track(self.live.pop.hwnd);
                } else {
                    self.tracking = None;
                }
                let hot = if msg == WM_MOUSEMOVE { self.live.at(&self.gfx, &self.setup, x, y) } else { None };
                if std::mem::replace(&mut self.live.hot, hot) != hot {
                    self.paint_live(true);
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let hit = self.live.at(&self.gfx, &self.setup, x, y);
                match hit {
                    None => return drag_window(self.live.pop.hwnd),
                    Some(Hot::Close) if self.live.recording() => self.record(), // stops; nothing gets lost
                    Some(Hot::Close) if self.live.busy => {}
                    Some(Hot::Close) => quit(),
                    Some(Hot::Area) => self.pick(),
                    Some(Hot::Record) => self.record(),
                    Some(Hot::Setup) => self.open_form(),
                    Some(h @ (Hot::Camera | Hot::Over(_))) => {
                        let o = if let Hot::Over(i) = h { self.setup.over.get(i).map(|o| Pull::Over(i, (o.x, o.y))) } else { None };
                        self.pull = Some((x, y, o.unwrap_or(Pull::Camera(self.setup.shift))));
                        // SAFETY: our own window; released on button up.
                        unsafe { SetCapture(self.live.pop.hwnd) };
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
            WM_LBUTTONUP if self.pull.take().is_some() => {
                self.live.guides = (None, None);
                let _ = self.setup.save();
                // SAFETY: matches SetCapture above.
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            WM_MOUSEWHEEL if self.live.hot == Some(Hot::Camera) => {
                let k = if (w.0 >> 16) as i16 > 0 { 1.08 } else { 1.0 / 1.08 };
                self.setup.zoom = (self.setup.zoom * k).clamp(1.0, 4.0);
                self.changed(false);
                let _ = self.setup.save();
            }
            WM_MOUSEWHEEL => {
                let Some(Hot::Over(i)) = self.live.hot else { return true };
                let Some(o) = self.setup.over.get_mut(i) else { return true };
                let w = o.w * if (w.0 >> 16) as i16 > 0 { 1.06 } else { 1.0 / 1.06 };
                // Exactly as wide as the video, if it is nearly that.
                o.w = if (w / W as f32 - 1.0).abs() < 0.025 { W as f32 } else { w.clamp(Over::WIDTHS.0, Over::WIDTHS.1) };
                self.changed(false);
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
        self.changed(false);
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
        let live = Pop::new(window("Zack Recorder Preview", QUIET)?, live::WIDTH, live::HEIGHT, Place::Middle).sticky();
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
    fn the_camera_picture_follows_the_mouse() {
        let s = Setup::default();
        let hd = (1920, 1080);
        // Pulling the picture to the right shows more of its left side.
        let (x, y) = pulled(&s, (0.0, 0.0), hd, 20.0, 50.0);
        assert!(x < 0.0 && y == 0.0, "nothing to move up or down without zoom: {x} {y}");
        // One step of the mouse is one step of the picture.
        let p = Part::crop(1920.0, 1080.0, W as f32 / s.split() as f32, 1.0, x, 0.0);
        let middle = Part::crop(1920.0, 1080.0, W as f32 / s.split() as f32, 1.0, 0.0, 0.0);
        assert!(((middle.x - p.x) / p.w * live::VIDEO.w - 20.0).abs() < 0.01);
        assert_eq!(pulled(&s, (0.0, 0.0), hd, -9000.0, 0.0).0, 1.0);
        let close = Setup { zoom: 2.0, ..s };
        assert!(pulled(&close, (0.0, 0.0), hd, 0.0, 10.0).1 < 0.0);
    }
    #[test]
    fn overlays_snap_to_the_edges_and_the_middle() {
        let snapped = |at| snapped(at, 100.0, &[540.0], &[0.0, 1080.0]);
        assert_eq!(snapped(545.0), (540.0, Some(540.0)));
        assert_eq!(snapped(110.0), (100.0, Some(0.0)));
        assert_eq!(snapped(970.0), (980.0, Some(1080.0)));
        assert_eq!(snapped(440.0), (440.0, None), "an edge in the middle means nothing");
    }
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
