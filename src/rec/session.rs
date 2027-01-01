//! The thread that keeps everything together: fetches pictures, composes them, feeds the preview
//! and writes the file.

use super::arrange::{self, Pane};
use super::camera::{Camera, Seen};
use super::file::File;
use super::gpu::{Gpu, H, Part, W};
use super::layer::{Layer, Look};
use super::now;
use super::screen::{Screen, Source};
use super::setup::{NONE, Setup, Sound};
use super::sound::{self, From, Listener, RATE};
use crate::engine::{Image, Notify};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup};
use windows::Win32::System::Threading::*;
use windows::core::{Interface, PCWSTR, Result};

/// Sound that arrives later than this is lost. In units of 100 ns.
const PATIENCE: i64 = 1_500_000;
const SECOND: i64 = 10_000_000;

pub enum Cmd {
    Setup(Box<Setup>),
    /// What to record, and the process whose sound goes with it.
    Area(Option<Source>, Option<u32>),
    /// Size of the preview in pixels.
    Preview(u32, u32),
    Record(PathBuf),
    Stop,
}

#[derive(Clone, Default, Debug)]
pub struct Status {
    /// Seconds since the recording began.
    pub recording: Option<u32>,
    pub camera: Seen,
    /// Loudest moment of the last tenth of a second, 0 to 1.
    pub mic: f32,
    pub sound: f32,
    pub mic_failed: bool,
    /// The last finished recording, or why there is none. Whoever reads it takes it.
    pub saved: Option<std::result::Result<PathBuf, String>>,
    /// Pictures that the encoder did not manage in time.
    pub skipped: u32,
    /// Nothing works, for example because there is no usable graphics driver.
    pub broken: Option<String>,
    /// One for each overlay in the setup.
    pub looks: Vec<Look>,
}

#[derive(Default)]
pub struct Shared {
    pub status: Mutex<Status>,
    pub preview: Mutex<Option<Image>>,
}

pub struct Session {
    pub shared: Arc<Shared>,
    tx: Option<Sender<Cmd>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Session {
    /// Sends `picture` when there is a new preview and `news` when the status has changed.
    pub fn start(setup: Setup, n: Notify, picture: u32, news: u32) -> Session {
        let shared = Arc::new(Shared::default());
        let (tx, rx) = channel();
        let s = shared.clone();
        let thread = std::thread::spawn(move || {
            crate::sys::shell::init_mta();
            // SAFETY: paired with MFShutdown below.
            let r = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }
                .and_then(|_| Worker::new(setup, s.clone(), n, picture, news))
                .and_then(|w| w.run(&rx));
            if let Err(e) = r {
                s.status.lock().unwrap().broken = Some(e.message());
                n.send(news);
            }
            // SAFETY: everything that uses it is gone.
            unsafe {
                let _ = MFShutdown();
            }
        });
        Session { shared, tx: Some(tx), thread: Some(thread) }
    }
    pub fn send(&self, c: Cmd) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(c);
        }
    }
}

impl Drop for Session {
    /// Finishes a recording that is still running.
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Recording {
    file: File,
    path: PathBuf,
    fps: u32,
    start: i64,
    /// How many pictures and frames of sound are in the file.
    pictures: i64,
    frames: i64,
}

struct Worker {
    gpu: Gpu,
    setup: Setup,
    shared: Arc<Shared>,
    notify: Notify,
    messages: (u32, u32),
    source: Option<Source>,
    pid: Option<u32>,
    screen: Option<Screen>,
    /// When to try again after the screen could not be captured.
    retry: i64,
    camera: Option<Camera>,
    face: Option<ID2D1Bitmap1>,
    /// The overlays of the setup, in the same order; nothing for those that are hidden.
    over: Vec<Option<(Layer, Option<ID2D1Bitmap1>)>>,
    mic: Option<Listener>,
    sound: Option<Listener>,
    size: (u32, u32),
    recording: Option<Recording>,
    told: i64,
}

impl Worker {
    fn new(setup: Setup, shared: Arc<Shared>, notify: Notify, picture: u32, news: u32) -> Result<Worker> {
        let gpu = Gpu::new()?;
        // SAFETY: plain COM calls. A game must not starve the recording.
        unsafe {
            let _ = gpu.device.cast::<IDXGIDevice>()?.SetGPUThreadPriority(5);
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        }
        let mut w = Worker {
            gpu,
            setup: Setup::default(),
            shared,
            notify,
            messages: (picture, news),
            source: None,
            pid: None,
            screen: None,
            retry: 0,
            camera: None,
            face: None,
            over: vec![],
            mic: None,
            sound: None,
            size: (270, 480),
            recording: None,
            told: 0,
        };
        w.change(setup, true);
        Ok(w)
    }

    fn change(&mut self, new: Setup, first: bool) {
        let old = std::mem::replace(&mut self.setup, new);
        let s = &self.setup;
        if first || old.camera != s.camera {
            self.camera = None; // lets go of it first: it may be the same one
            self.face = None;
            let id = match s.camera.as_str() {
                NONE => None,
                "" => super::camera::list().into_iter().next().map(|d| d.id),
                id => Some(id.to_owned()),
            };
            self.camera = id.map(|id| Camera::start(&id));
        }
        // Those that are already playing go on, wherever they are in the list now.
        let mut playing =
            std::mem::take(&mut self.over).into_iter().zip(old.over).filter_map(|(l, o)| Some((o.file, l?))).collect::<Vec<_>>();
        for o in &s.over {
            let same = playing.iter().position(|p| p.0 == o.file);
            let layer = o.on.then(|| same.map_or_else(|| (Layer::start(&o.file), None), |i| playing.swap_remove(i).1));
            self.over.push(layer);
        }
        if first || old.mic != s.mic {
            self.mic = None;
            self.mic = (s.mic != NONE).then(|| Listener::start(From::Mic(s.mic.clone()), s.mic_gain));
        }
        if first || old.sound != s.sound {
            self.listen();
        }
        for (l, g) in [(&self.mic, self.setup.mic_gain), (&self.sound, self.setup.sound_gain)] {
            if let Some(l) = l {
                l.track.lock().unwrap().set_gain(g);
            }
        }
        self.join_in();
    }

    /// Listens to the program, or to everything when nobody knows which one it is.
    fn listen(&mut self) {
        self.sound = None;
        let from = match (self.setup.sound, self.pid) {
            (Sound::Off, _) => return,
            (Sound::Program, Some(p)) => From::Program(p),
            _ => From::Pc,
        };
        self.sound = Some(Listener::start(from, self.setup.sound_gain));
    }

    /// A source that was changed in the middle of a recording carries on where the old one stopped.
    fn join_in(&self) {
        let Some(r) = &self.recording else { return };
        for l in [&self.mic, &self.sound].into_iter().flatten() {
            l.track.lock().unwrap().join(r.start + self.late(l), r.frames);
        }
    }

    /// The camera needs a moment to hand over its pictures. The voice waits for the lips.
    fn late(&self, l: &Listener) -> i64 {
        let mic = self.mic.as_ref().is_some_and(|m| Arc::ptr_eq(&m.track, &l.track));
        if mic { -self.camera.as_ref().map_or(0, Camera::late) } else { 0 }
    }

    fn run(mut self, rx: &Receiver<Cmd>) -> Result<()> {
        let timer = Timer::new()?;
        let (mut due, mut turn) = (now(), 0u32);
        loop {
            loop {
                match rx.try_recv() {
                    Ok(c) => self.command(c),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.stop();
                        return Ok(());
                    }
                }
            }
            self.look();
            self.compose()?;
            turn += 1;
            let fps = self.recording.as_ref().map_or(30, |r| r.fps);
            if let Err(e) = self.write() {
                self.fail(&e);
            }
            if fps == 30 || turn.is_multiple_of(2) {
                let (w, h) = self.size;
                if let Some(i) = self.gpu.preview(w, h)? {
                    let waiting = self.shared.preview.lock().unwrap().replace(i).is_some();
                    if !waiting {
                        self.notify.send(self.messages.0);
                    }
                }
            }
            self.tell();
            due = (due + SECOND / fps as i64).max(now() - SECOND / 20);
            timer.wait(due - now());
        }
    }

    fn command(&mut self, c: Cmd) {
        match c {
            Cmd::Setup(s) => self.change(*s, false),
            Cmd::Area(s, pid) => {
                if s != self.source {
                    (self.source, self.screen, self.retry) = (s, None, 0);
                }
                if pid != self.pid {
                    self.pid = pid;
                    if self.setup.sound == Sound::Program {
                        self.listen();
                        self.join_in();
                    }
                }
            }
            Cmd::Preview(w, h) => self.size = (w.clamp(16, W), h.clamp(16, H)),
            Cmd::Record(path) if self.recording.is_none() => {
                if let Err(e) = self.record(path) {
                    self.shared.status.lock().unwrap().saved = Some(Err(e.message()));
                }
            }
            Cmd::Record(_) => {}
            Cmd::Stop => self.stop(),
        }
        self.told = 0;
    }

    /// Fetches the newest pictures of screen and camera.
    fn look(&mut self) {
        if let (None, Some(s)) = (&self.screen, self.source)
            && now() > self.retry
        {
            self.screen = Screen::new(&self.gpu, s).ok();
            self.retry = now() + SECOND;
        }
        if let Some(s) = &mut self.screen
            && s.poll(&self.gpu).is_err()
        {
            self.screen = None; // the monitor is gone; perhaps it comes back
        }
        if let Some(i) = self.camera.as_ref().and_then(Camera::take)
            && self.gpu.upload(&mut self.face, &i, false).is_err()
        {
            self.face = None;
        }
        for (l, b) in self.over.iter_mut().flatten() {
            if let Some(i) = l.take()
                && self.gpu.upload(b, &i, true).is_err()
            {
                *b = None;
            }
        }
    }

    fn compose(&self) -> Result<()> {
        let s = &self.setup;
        let face = self.face.as_ref().map(|b| {
            // SAFETY: plain COM call.
            let size = unsafe { b.GetPixelSize() };
            // Seen in the mirror, the other side is the left one.
            let dx = if s.mirror { -s.cam.shift.0 } else { s.cam.shift.0 };
            let seen = Pane { shift: (dx, s.cam.shift.1), ..s.cam }.view((size.width as f32, size.height as f32));
            (b, seen, s.cam.frame, s.mirror)
        });
        let screen = self.screen.as_ref().and_then(Screen::picture).map(|(b, area)| {
            let p = s.screen.view((area.w, area.h));
            (b, Part { x: area.x + p.x, y: area.y + p.y, ..p }, s.screen.frame, false)
        });
        let order = if arrange::camera_in_front(&s.cam, &s.screen) { [screen, face] } else { [face, screen] };
        let panes: Vec<_> = order.into_iter().flatten().collect();
        let over: Vec<_> = self
            .over
            .iter()
            .zip(&s.over)
            .filter_map(|(l, o)| {
                let b = l.as_ref()?.1.as_ref()?;
                // SAFETY: plain COM call.
                let size = unsafe { b.GetPixelSize() };
                Some((b, o.part((size.width, size.height))))
            })
            .collect();
        self.gpu.compose(&panes, &over)
    }

    fn record(&mut self, path: PathBuf) -> Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let (fps, bits) = (self.setup.fps, self.setup.bits());
        let with_sound = self.mic.is_some() || self.sound.is_some();
        let file = File::create(&self.gpu, &path, fps, bits, with_sound)?;
        // Every overlay begins with the recording.
        self.over.iter().flatten().for_each(|(l, _)| l.rewind());
        self.over.iter().flatten().for_each(|(l, _)| l.wait());
        self.look();
        self.compose()?;
        // The first picture wakes the encoder up, which takes a quarter of a second. The clock starts after it.
        file.picture(&self.gpu, 0)?;
        let start = now();
        self.over.iter().flatten().for_each(|(l, _)| l.go(start));
        for l in [&self.mic, &self.sound].into_iter().flatten() {
            l.track.lock().unwrap().begin(Some(start + self.late(l)));
        }
        self.recording = Some(Recording { file, path, fps, start, pictures: 1, frames: 0 });
        self.shared.status.lock().unwrap().skipped = 0;
        Ok(())
    }

    fn write(&mut self) -> Result<()> {
        let Some(r) = &mut self.recording else { return Ok(()) };
        let t = now() - r.start;
        let n = t * r.fps as i64 / SECOND;
        // After a hiccup the last picture is repeated, so that the file always has an even rhythm.
        r.pictures = r.pictures.max(n - r.fps as i64 / 2);
        while r.pictures <= n {
            if !r.file.picture(&self.gpu, r.pictures)? {
                self.shared.status.lock().unwrap().skipped += 1;
            }
            r.pictures += 1;
        }
        self.write_sound(t - PATIENCE)
    }

    fn write_sound(&mut self, until: i64) -> Result<()> {
        let Some(r) = &mut self.recording else { return Ok(()) };
        let n = until * RATE as i64 / SECOND - r.frames;
        if n < RATE as i64 / 50 {
            return Ok(());
        }
        let tracks: Vec<_> = [&self.mic, &self.sound].into_iter().flatten().map(|l| &l.track).collect();
        r.file.sound(r.frames, &sound::mix(&tracks, n as usize))?;
        r.frames += n;
        Ok(())
    }

    fn stop(&mut self) {
        let Some(end) = self.recording.as_ref().map(|r| r.pictures * SECOND / r.fps as i64) else { return };
        // The last words are still on their way.
        std::thread::sleep(std::time::Duration::from_nanos(PATIENCE as u64 * 100));
        let sound = self.write_sound(end);
        self.close(sound);
    }
    /// Writing has failed, perhaps because the disk is full. What is there is still worth keeping.
    fn fail(&mut self, e: &windows::core::Error) {
        self.close(Err(e.clone()));
    }
    fn close(&mut self, so_far: Result<()>) {
        let Some(r) = self.recording.take() else { return };
        for l in [&self.mic, &self.sound].into_iter().flatten() {
            l.track.lock().unwrap().begin(None);
        }
        let done = r.file.finish();
        let saved = match (done, so_far) {
            (Ok(()), Ok(())) => Ok(r.path),
            (Ok(()), Err(e)) => Err(format!("{} {}", e.message(), r.path.display())),
            // The first error is the one that says what happened.
            (Err(e), so_far) => {
                if r.path.metadata().is_ok_and(|m| m.len() == 0) {
                    let _ = std::fs::remove_file(&r.path);
                }
                Err(so_far.err().unwrap_or(e).message())
            }
        };
        self.shared.status.lock().unwrap().saved = Some(saved);
        self.told = 0;
    }

    /// Ten times a second the window learns how things are going.
    fn tell(&mut self) {
        if now() - self.told < SECOND / 10 {
            return;
        }
        self.told = now();
        let level = |l: &Option<Listener>| l.as_ref().map_or(0.0, |l| l.track.lock().unwrap().level());
        let (mic, sound) = (level(&self.mic), level(&self.sound));
        let looks = self.over.iter().map(|l| l.as_ref().map_or_else(Look::default, |l| l.0.look())).collect();
        let mut s = self.shared.status.lock().unwrap();
        s.recording = self.recording.as_ref().map(|r| ((self.told - r.start) / SECOND) as u32);
        s.camera = self.camera.as_ref().map_or(Seen::Off, Camera::seen);
        (s.mic, s.sound, s.looks) = (mic, sound, looks);
        s.mic_failed = self.mic.as_ref().is_some_and(|m| m.failed.load(std::sync::atomic::Ordering::Relaxed));
        drop(s);
        self.notify.send(self.messages.1);
    }
}

/// `Sleep` is only good to about 15 ms, which is a whole picture.
struct Timer(HANDLE);

impl Timer {
    fn new() -> Result<Timer> {
        // SAFETY: closed in `drop`.
        unsafe {
            let all = TIMER_ALL_ACCESS.0;
            CreateWaitableTimerExW(None, PCWSTR::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, all)
                .or_else(|_| CreateWaitableTimerExW(None, PCWSTR::null(), 0, all))
                .map(Timer)
        }
    }
    fn wait(&self, t: i64) {
        if t > 0 {
            // SAFETY: our own timer; a negative time counts from now.
            unsafe {
                if SetWaitableTimer(self.0, &-t, 0, None, None, false).is_ok() {
                    WaitForSingleObject(self.0, 100);
                }
            }
        }
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        // SAFETY: our own handle.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
