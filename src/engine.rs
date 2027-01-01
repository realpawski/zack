//! Background threads around the index. The window never waits for any of them.

use crate::index::classify::fold_into;
use crate::index::search::terms_of;
use crate::index::usn::Catchup;
use crate::index::{self, Filter, Index, Kind, scan};
use crate::sys::shell;
use crate::text::t;
use crate::ui::Which;
use crate::ui::hub::Page;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const MSG_RESULTS: u32 = WM_APP + 1;
pub const MSG_IMAGES: u32 = WM_APP + 2;
pub const MSG_STATUS: u32 = WM_APP + 3;
pub const MSG_SYSTEM: u32 = WM_APP + 4;
/// Something a window was waiting for in the background is there.
pub const MSG_NEWS: u32 = WM_APP + 5;
/// There is a newer version of this program.
pub const MSG_UPDATE: u32 = WM_APP + 6;
/// Notifications for the banner.
pub const MSG_HEARD: u32 = WM_APP + 7;

#[derive(Clone, Copy)]
pub struct Notify(isize);
impl Notify {
    pub fn new(h: HWND) -> Notify {
        Notify(h.0 as isize)
    }
    pub fn send(self, msg: u32) {
        // SAFETY: posting to a window that is gone simply fails.
        unsafe {
            let _ = PostMessageW(Some(HWND(self.0 as *mut _)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Target {
    App(String),
    File(String),
    Web(String),
    /// One of our own windows.
    Tool(Which),
}

#[derive(Clone, Debug)]
pub struct Row {
    pub title: String,
    pub sub: String,
    pub kind: Kind,
    pub target: Target,
}

#[derive(Default)]
pub struct Results {
    pub query: String,
    pub rows: Vec<Row>,
    pub total: usize,
    pub took: Duration,
}

#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA.
    pub pixels: Vec<u8>,
}

struct App {
    name: String,
    folded: Vec<u8>,
    id: String,
}

#[derive(Default)]
struct Request {
    text: String,
    filter: Filter,
    fresh: bool,
}

type Shared = Arc<RwLock<Index>>;

pub struct Engine {
    notify: Notify,
    dir: PathBuf,
    index: RwLock<Option<Shared>>,
    apps: RwLock<Vec<App>>,
    request: Mutex<Request>,
    asked: Condvar,
    results: Mutex<Option<Results>>,
    wanted: Mutex<Vec<(Target, Kind)>>,
    want: Condvar,
    images: Mutex<HashMap<String, Option<Image>>>,
    missing: Mutex<Vec<String>>,
    visible: AtomicBool,
    rebuild: AtomicBool,
    quit: AtomicBool,
    poke: (Mutex<bool>, Condvar),
    scanning: RwLock<Option<Arc<scan::Progress>>>,
    pub entries: AtomicU32,
    /// Whether the recorder can be found.
    pub recorder: AtomicBool,
}

pub const MAX_ROWS: usize = 60;

/// Zack's own windows can be found like any app, in the language of the user or in English.
fn tools() -> [(&'static str, &'static str, Which); 12] {
    [
        ("Quick settings", t("Quick settings"), Which::Panel),
        ("Music", t("Music"), Which::Page(Page::Music)),
        ("Mixer", t("Mixer"), Which::Page(Page::Mixer)),
        ("Timer", t("Timer"), Which::Page(Page::Timer)),
        ("To-do list", t("To-do list"), Which::Page(Page::List)),
        ("Clipboard", t("Clipboard"), Which::Page(Page::Clips)),
        ("Shelf", t("Shelf"), Which::Page(Page::Files)),
        ("Week planner", t("Week planner"), Which::Planner),
        ("Downloader", t("Downloader"), Which::Loader),
        ("Board", t("Board"), Which::Board),
        ("Recorder", t("Recorder"), Which::Recorder),
        ("Settings", t("Settings"), Which::Settings),
    ]
}

impl Engine {
    /// An engine that does nothing, for the installer and for screenshots.
    pub fn idle(hwnd: HWND) -> Arc<Engine> {
        Arc::new(Engine::new(hwnd, PathBuf::new()))
    }

    fn new(hwnd: HWND, dir: PathBuf) -> Engine {
        Engine {
            notify: Notify::new(hwnd),
            dir,
            index: RwLock::new(None),
            apps: RwLock::new(Vec::new()),
            request: Mutex::default(),
            asked: Condvar::new(),
            results: Mutex::new(None),
            wanted: Mutex::default(),
            want: Condvar::new(),
            images: Mutex::default(),
            missing: Mutex::default(),
            visible: AtomicBool::new(false),
            rebuild: AtomicBool::new(false),
            quit: AtomicBool::new(false),
            poke: (Mutex::new(false), Condvar::new()),
            scanning: RwLock::new(None),
            entries: AtomicU32::new(0),
            recorder: AtomicBool::new(false),
        }
    }

    pub fn start(hwnd: HWND, dir: PathBuf) -> (Arc<Engine>, std::thread::JoinHandle<()>) {
        let e = Arc::new(Engine::new(hwnd, dir));
        let (a, b, c) = (e.clone(), e.clone(), e.clone());
        std::thread::spawn(move || a.search_loop());
        std::thread::spawn(move || b.image_loop());
        let keeper = std::thread::spawn(move || c.maintain());
        (e, keeper)
    }

    pub fn query(&self, text: &str, filter: Filter) {
        *self.request.lock().unwrap() = Request { text: text.to_owned(), filter, fresh: true };
        self.asked.notify_one();
    }
    pub fn take_results(&self) -> Option<Results> {
        self.results.lock().unwrap().take()
    }
    pub fn want_images(&self, rows: Vec<(Target, Kind)>) {
        *self.wanted.lock().unwrap() = rows;
        self.want.notify_one();
    }
    pub fn take_images(&self) -> HashMap<String, Option<Image>> {
        std::mem::take(&mut self.images.lock().unwrap())
    }
    /// Paths that turned out to be gone since the last look at the journal.
    pub fn take_missing(&self) -> Vec<String> {
        std::mem::take(&mut self.missing.lock().unwrap())
    }
    pub fn set_visible(&self, v: bool) {
        self.visible.store(v, Relaxed);
        self.wake();
    }
    pub fn request_rebuild(&self) {
        self.rebuild.store(true, Relaxed);
        self.wake();
    }
    /// Files seen so far while a scan is running.
    pub fn scan_progress(&self) -> Option<u32> {
        self.scanning.read().unwrap().as_ref().map(|p| p.count.load(Relaxed))
    }
    pub fn ready(&self) -> bool {
        self.index.read().unwrap().is_some()
    }
    pub fn quit(&self) {
        self.quit.store(true, SeqCst);
        if let Some(p) = self.scanning.read().unwrap().as_ref() {
            p.cancel.store(true, Relaxed);
        }
        self.wake();
    }

    fn wake(&self) {
        *self.poke.0.lock().unwrap() = true;
        self.poke.1.notify_all();
    }

    // ---- keeping the index current ----

    fn publish(&self, ix: Index) {
        self.entries.store(ix.len() as u32, Relaxed);
        let id = ix.base.id;
        *self.index.write().unwrap() = Some(Arc::new(RwLock::new(ix)));
        index::remove_old(&self.dir, id);
        self.notify.send(MSG_STATUS);
    }

    fn marker(&self) -> PathBuf {
        self.dir.join("incomplete")
    }

    fn scan(&self, quick: bool) -> bool {
        let p = Arc::new(scan::Progress { quick, ..Default::default() });
        *self.scanning.write().unwrap() = Some(p.clone());
        if self.quit.load(SeqCst) {
            p.cancel.store(true, Relaxed); // quit() may have run just before we were listed
        }
        self.notify.send(MSG_STATUS);
        if quick {
            let _ = std::fs::create_dir_all(&self.dir);
            let _ = std::fs::write(self.marker(), b"");
        }
        let built = index::build(&self.dir, &p).and_then(|f| Index::open(&f));
        *self.scanning.write().unwrap() = None;
        let ok = built.is_ok();
        if let Ok(ix) = built {
            if !quick {
                let _ = std::fs::remove_file(self.marker());
            }
            self.publish(ix);
        }
        self.notify.send(MSG_STATUS);
        ok
    }

    fn maintain(&self) {
        let same_drives = |ix: &Index| {
            let now = index::volume::fixed_volumes();
            let key = |v: &index::base::Volume| (v.letter, v.serial, v.journal);
            now.iter().map(key).eq(ix.volumes.iter().map(key))
        };
        let mut full = self.marker().exists();
        match index::open_latest(&self.dir) {
            Some(ix) => {
                full |= !same_drives(&ix) || ix.volumes.iter().any(|v| !v.journal);
                self.publish(ix);
            }
            None => {
                self.scan(true);
                full = true;
            }
        }
        let current = || self.index.read().unwrap().clone();
        if let Some(ix) = current() {
            ix.read().unwrap().base.warm_up();
        }
        let mut saved = Instant::now();
        let mut hidden_since = Some(Instant::now());
        while !self.quit.load(Relaxed) {
            if let Some(ix) = current() {
                match index::catch_up(&ix) {
                    Catchup::Lost => full = true,
                    Catchup::Done(n) => {
                        self.entries.store(ix.read().unwrap().len() as u32, Relaxed);
                        if n > 0 && self.visible.load(Relaxed) {
                            self.notify.send(MSG_STATUS);
                        }
                    }
                }
                if ix.read().unwrap().needs_compaction() && !self.visible.load(Relaxed) {
                    self.compact(&ix);
                    saved = Instant::now();
                }
                if saved.elapsed() > Duration::from_secs(600) {
                    let _ = ix.write().unwrap().save_delta();
                    saved = Instant::now();
                }
            }
            if std::mem::take(&mut full) || self.rebuild.swap(false, Relaxed) {
                if !self.scan(false) && !self.quit.load(Relaxed) {
                    self.pause(Duration::from_secs(60)); // disk full or similar: try again later
                    full = true;
                }
                continue;
            }
            let visible = self.visible.load(Relaxed);
            if visible {
                hidden_since = None;
            } else if hidden_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(20) {
                hidden_since = Some(Instant::now() + Duration::from_secs(1 << 30));
                shell::release_memory();
            }
            self.pause(Duration::from_secs(if visible { 1 } else { 30 }));
        }
        if let Some(ix) = current() {
            let _ = ix.write().unwrap().save_delta();
        }
    }

    fn compact(&self, ix: &Shared) {
        let (c, v) = {
            let g = ix.read().unwrap();
            (g.compact(), g.volumes.clone())
        };
        if let Ok(new) = index::write_new(&self.dir, c, &v).and_then(|f| Index::open(&f)) {
            self.publish(new);
        }
    }

    fn pause(&self, d: Duration) {
        let (m, c) = &self.poke;
        let g = m.lock().unwrap();
        let (mut g, _) = c.wait_timeout_while(g, d, |poked| !*poked).unwrap();
        *g = false;
    }

    // ---- searching ----

    fn search_loop(&self) {
        shell::init_com();
        self.load_apps();
        loop {
            let (text, filter) = {
                let mut r = self.asked.wait_while(self.request.lock().unwrap(), |r| !r.fresh).unwrap();
                r.fresh = false;
                (r.text.clone(), r.filter)
            };
            let t = Instant::now();
            let ix = self.index.read().unwrap().clone();
            let mut out = Results { query: text.clone(), ..Default::default() };
            let (first, rest) = if filter == Filter::All { self.find_apps(&text) } else { Default::default() };
            out.total = first.len() + rest.len();
            out.rows.extend(first);
            if let Some(ix) = ix {
                let ix = ix.read().unwrap();
                let hits = ix.search(&text, filter, MAX_ROWS);
                out.total += hits.total;
                out.rows.extend(hits.ids.iter().map(|&i| {
                    let path = ix.full_path(i);
                    let folder = path.rsplit_once('\\').map_or("", |x| x.0);
                    Row { title: ix.name(i).to_owned(), sub: pretty(folder), kind: ix.kind(i), target: Target::File(path) }
                }));
            }
            out.rows.extend(rest);
            out.took = t.elapsed();
            *self.results.lock().unwrap() = Some(out);
            self.notify.send(MSG_RESULTS);
        }
    }

    fn load_apps(&self) {
        let list = shell::installed_apps()
            .into_iter()
            .map(|(name, id)| {
                let mut folded = Vec::new();
                fold_into(&name, &mut folded);
                App { name, folded, id }
            })
            .collect();
        *self.apps.write().unwrap() = list;
    }

    /// Apps whose name starts with the words go on top, looser matches below the files.
    fn find_apps(&self, text: &str) -> (Vec<Row>, Vec<Row>) {
        let terms = terms_of(text);
        if terms.is_empty() {
            return Default::default();
        }
        let recorder = self.recorder.load(Relaxed);
        let tools = tools().into_iter().filter(|x| recorder || x.2 != Which::Recorder).filter(|x| {
            let mut name = Vec::new();
            fold_into(x.1, &mut name);
            name.push(b' ');
            fold_into(x.0, &mut name);
            terms.iter().all(|t| memchr::memmem::find_iter(&name, t).any(|at| at == 0 || name[at - 1] == b' '))
        });
        // Whoever types the beginning of a name means the tool; otherwise real apps come first.
        let mut begins = Vec::new();
        let mut own = Vec::new();
        for (en, name, which) in tools {
            let mut title = Vec::new();
            fold_into(name, &mut title);
            let first = title.starts_with(&terms[0]) || en.to_lowercase().as_bytes().starts_with(&terms[0]);
            let row = Row { title: name.into(), sub: "Zack".into(), kind: Kind::App, target: Target::Tool(which) };
            if first { begins.push(row) } else { own.push(row) }
        }
        let apps = self.apps.read().unwrap();
        let mut hits: Vec<(usize, usize, &App)> = apps
            .iter()
            .filter_map(|a| {
                let mut worst = 0;
                for t in &terms {
                    let at = memchr::memmem::find(&a.folded, t)?;
                    worst = worst.max(match at {
                        0 => 0,
                        _ if !a.folded[at - 1].is_ascii_alphanumeric() => 1,
                        _ => 2,
                    });
                }
                Some((worst, a.folded.len(), a))
            })
            .collect();
        hits.sort_by_key(|h| (h.0, h.1));
        let row = |a: &App| Row { title: a.name.clone(), sub: "App".into(), kind: Kind::App, target: Target::App(a.id.clone()) };
        let near = hits.iter().filter(|h| h.0 < 2).take(4).map(|h| row(h.2));
        let first = begins.into_iter().chain(near).chain(own).collect();
        let rest = hits.iter().filter(|h| h.0 == 2).take(4).map(|h| row(h.2)).collect();
        (first, rest)
    }

    // ---- pictures ----

    fn image_loop(&self) {
        shell::init_com();
        loop {
            let list = {
                let mut w = self.want.wait_while(self.wanted.lock().unwrap(), |w| w.is_empty()).unwrap();
                std::mem::take(&mut *w)
            };
            for (target, kind) in list {
                if !self.wanted.lock().unwrap().is_empty() {
                    break; // the list on screen has changed already
                }
                let (key, image) = match &target {
                    Target::App(id) => (id, shell::image(&format!("shell:AppsFolder\\{id}"))),
                    Target::File(p) => match shell::attributes(p) {
                        None => {
                            self.missing.lock().unwrap().push(p.clone());
                            self.notify.send(MSG_IMAGES);
                            continue;
                        }
                        // Never pull a file out of the cloud just for its preview.
                        Some(a) if a & (0x1000 | 0x4_0000 | 0x40_0000) != 0 => (p, None),
                        Some(_) if matches!(kind, Kind::App | Kind::Picture | Kind::Video) => (p, shell::image(p)),
                        Some(_) => (p, None),
                    },
                    Target::Web(_) | Target::Tool(_) => continue,
                };
                self.images.lock().unwrap().insert(key.clone(), image);
                self.notify.send(MSG_IMAGES);
            }
        }
    }
}

/// `C:\Users\me\Pictures\Room` -> `Pictures › Room`
fn pretty(folder: &str) -> String {
    static HOME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let home = HOME.get_or_init(|| std::env::var("USERPROFILE").unwrap_or_default());
    let short = match folder.strip_prefix(home.as_str()) {
        Some("") => return "~".into(),
        Some(rest) if !home.is_empty() && rest.starts_with('\\') => &rest[1..],
        _ => folder,
    };
    let parts: Vec<&str> = short.split('\\').collect();
    if parts.len() > 5 { format!("{} › … › {}", parts[0], parts[parts.len() - 3..].join(" › ")) } else { parts.join(" › ") }
}
