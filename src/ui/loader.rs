//! Downloader: a friendly face for yt-dlp, which does the actual work and is installed separately.

use super::field::{Edit, Field};
use super::gfx::*;
use super::pictures::Pictures;
use super::{Ctx, Do, Pop, View};
use crate::engine::{Image, MSG_NEWS, Notify, Target};
use crate::sys::shell;
use crate::text::t;
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

pub const WIDTH: f32 = 620.0;
const PAD: f32 = 20.0;
const HEAD: f32 = 134.0;
const INFO: f32 = 184.0;
const ROW: f32 = 66.0;
const ROWS: usize = 4;
pub const HEIGHT: f32 = HEAD + INFO + 44.0 + ROW * ROWS as f32 + 8.0;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_NEW_CONSOLE: u32 = 0x10;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    Close,
    Paste,
    Quality(usize),
    Download,
    Editing,
    GetTool,
    Folder,
    Job(usize),
    Remove(usize),
}

#[derive(Clone, Default, Debug)]
struct Info {
    url: String,
    title: String,
    from: String,
    length: String,
    height: u32,
    picture: String,
}

#[derive(Clone, PartialEq, Debug)]
enum Stage {
    Running(f32, String),
    Done(String),
    Failed(String),
}

struct Job {
    id: u32,
    info: Info,
    sound: bool,
    stage: Stage,
    child: Option<Child>,
}

#[derive(Default)]
struct Shared {
    /// Counts up with every new link, so late answers for an old one are ignored.
    turn: u32,
    looking: bool,
    info: Option<Info>,
    error: Option<String>,
    jobs: Vec<Job>,
}

pub struct Loader {
    pub pop: Pop,
    field: Field,
    shared: Arc<Mutex<Shared>>,
    quality: usize,
    editing: bool,
    tool: Option<PathBuf>,
    notify: Notify,
    pictures: Pictures,
    hot: Option<Hot>,
}

const QUALITY: [(&str, u32); 4] = [("4K", 2160), ("1080p", 1080), ("720p", 720), ("", 0)];

/// yt-dlp from the search path, or where winget puts it.
fn find_tool() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let winget = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join(r"Microsoft\WinGet\Links"));
    std::env::split_paths(&path).chain(winget).map(|d| d.join("yt-dlp.exe")).find(|p| p.is_file())
}

fn is_link(s: &str) -> bool {
    let s = s.trim();
    (s.starts_with("https://") || s.starts_with("http://")) && s.len() > 11 && !s.contains(char::is_whitespace)
}

fn start(tool: &PathBuf, args: &[&str]) -> std::io::Result<Child> {
    Command::new(tool)
        .args(["--ignore-config", "--no-playlist", "--encoding", "utf-8", "--no-warnings"])
        .args(args)
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
}

/// The last line of an error message, without its prefix.
fn reason(stderr: &str) -> String {
    let l = stderr.lines().rev().find(|l| l.contains("ERROR")).or(stderr.lines().next_back()).unwrap_or("");
    l.trim_start_matches("ERROR: ").chars().take(160).collect()
}

fn look_up(tool: PathBuf, url: String, shared: Arc<Mutex<Shared>>, turn: u32, notify: Notify) {
    let base = std::env::temp_dir().join(format!("zack-picture-{}-{turn}", std::process::id()));
    let picture = format!("thumbnail:{}.%(ext)s", base.display());
    let fields = "%(title)s\n%(uploader|)s\n%(extractor_key)s\n%(duration_string|)s\n%(height|0)s";
    let out = start(&tool, &["--skip-download", "--no-simulate", "--write-thumbnail", "-o", &picture, "--print", fields, "--", &url])
        .and_then(|c| c.wait_with_output());
    let mut s = shared.lock().unwrap();
    if s.turn != turn {
        return;
    }
    s.looking = false;
    match out {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout).into_owned();
            let mut l = text.lines().map(|l| l.trim().to_owned());
            let mut next = || l.next().unwrap_or_default();
            let (title, who, site, length, height) = (next(), next(), next(), next(), next());
            let from = if who.is_empty() { site } else { format!("{site}  ·  {who}") };
            let ext = ["webp", "jpg", "png", "jpeg", "image"];
            let picture = ext.iter().map(|e| base.with_extension(e)).find(|p| p.exists());
            let picture = picture.map_or(String::new(), |p| p.to_string_lossy().into_owned());
            s.info = Some(Info { url, title, from, length, height: height.parse().unwrap_or(0), picture });
        }
        Ok(o) => s.error = Some(reason(&String::from_utf8_lossy(&o.stderr))),
        Err(e) => s.error = Some(e.to_string()),
    }
    drop(s);
    notify.send(MSG_NEWS);
}

/// Follows one download until it ends.
fn follow(tool: PathBuf, args: Vec<String>, shared: Arc<Mutex<Shared>>, id: u32, notify: Notify) {
    let put = |stage: Stage| {
        if let Some(j) = shared.lock().unwrap().jobs.iter_mut().find(|j| j.id == id) {
            j.stage = stage;
        }
        notify.send(MSG_NEWS);
    };
    let mut child = match start(&tool, &args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(c) => c,
        Err(e) => return put(Stage::Failed(e.to_string())),
    };
    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    if let Some(j) = shared.lock().unwrap().jobs.iter_mut().find(|j| j.id == id) {
        j.child = Some(child);
    } else {
        let _ = child.kill(); // removed before it even began
        return;
    }
    let errors = std::thread::spawn(move || std::io::read_to_string(err).unwrap_or_default());
    let mut file = None;
    for l in BufReader::new(out).lines().map_while(Result::ok) {
        if let Some(f) = l.strip_prefix("zack-file ") {
            file = Some(f.trim().to_owned());
        } else if let Some((percent, speed)) = l.strip_prefix("zack ").and_then(|l| l.split_once('|')) {
            let p = percent.trim().trim_end_matches('%').parse().unwrap_or(0.0);
            put(Stage::Running(p / 100.0, speed.trim().to_owned()));
        }
    }
    let errors = errors.join().unwrap_or_default();
    let child = shared.lock().unwrap().jobs.iter_mut().find(|j| j.id == id).and_then(|j| j.child.take());
    let ok = child.is_some_and(|mut c| c.wait().is_ok_and(|s| s.success()));
    put(match file {
        Some(f) if ok => Stage::Done(f),
        _ => Stage::Failed(reason(&errors)),
    });
}

impl Loader {
    pub fn new(pop: Pop, notify: Notify) -> Loader {
        Loader {
            pop,
            field: Field::default(),
            shared: Arc::default(),
            quality: 1,
            editing: false,
            tool: None,
            notify,
            pictures: Pictures::new(notify, 512),
            hot: None,
        }
    }

    /// Made-up content for screenshots.
    pub(super) fn demo(&mut self, art: &dyn Fn(u32) -> Image) {
        self.pictures.put("a", self.pop.canvas.as_ref(), &art(4));
        self.pictures.put("b", self.pop.canvas.as_ref(), &art(1));
        self.tool = Some(PathBuf::new());
        let info = |title: &str, from: &str, picture: &str| Info {
            url: String::new(),
            title: title.into(),
            from: from.into(),
            length: "4:12".into(),
            height: 2160,
            picture: picture.into(),
        };
        let mut s = self.shared.lock().unwrap();
        s.info = Some(info("Slow morning in a quiet house", "Vimeo  ·  Mochi & the Rain", "a"));
        let job = |id, i, sound, stage| Job { id, info: i, sound, stage, child: None };
        s.jobs = vec![
            job(1, info("Slow morning in a quiet house", "", "a"), false, Stage::Running(0.64, "12.0MiB/s".into())),
            job(2, info("Rain on the window, two hours", "", "b"), true, Stage::Done("C:\\rain.mp3".into())),
        ];
    }

    fn look(&mut self) {
        let url = self.field.text.trim().to_owned();
        let mut s = self.shared.lock().unwrap();
        s.turn += 1;
        (s.info, s.error, s.looking) = (None, None, false);
        if let (true, Some(tool)) = (is_link(&url), self.tool.clone()) {
            s.looking = true;
            let (shared, turn, notify) = (self.shared.clone(), s.turn, self.notify);
            std::thread::spawn(move || look_up(tool, url, shared, turn, notify));
        }
    }

    fn download(&mut self) {
        let mut s = self.shared.lock().unwrap();
        let (Some(info), Some(tool)) = (s.info.clone(), self.tool.clone()) else { return };
        let id = s.jobs.iter().map(|j| j.id).max().unwrap_or(0) + 1;
        let (_, height) = QUALITY[self.quality];
        let sound = height == 0;
        let mut args: Vec<String> = ["--no-mtime", "--windows-filenames", "--newline", "--progress", "--quiet"].map(String::from).into();
        args.extend(["--progress-template".into(), "download:zack %(progress._percent_str)s|%(progress._speed_str)s".into()]);
        args.extend(["--print".into(), "after_move:zack-file %(filepath)s".into()]);
        args.extend(["-P".into(), shell::downloads().to_string_lossy().into_owned(), "-o".into(), "%(title).150B.%(ext)s".into()]);
        if sound {
            args.extend(["-f", "ba/b", "-x", "--audio-format", "mp3", "--audio-quality", "0"].map(String::from));
        } else {
            args.extend([
                "-f".into(),
                format!("bv*[height<={height}]+ba/b[height<={height}]/b"),
                "--merge-output-format".into(),
                "mp4".into(),
            ]);
            if self.editing {
                // Editing programs open H.264 with AAC everywhere.
                args.extend(["-S".into(), "vcodec:h264,res,acodec:aac".into()]);
            }
        }
        args.extend(["--".into(), info.url.clone()]);
        s.jobs.insert(0, Job { id, info, sound, stage: Stage::Running(0.0, String::new()), child: None });
        let (shared, notify) = (self.shared.clone(), self.notify);
        std::thread::spawn(move || follow(tool, args, shared, id, notify));
    }

    fn spots(&self, g: &Gfx) -> Vec<(Hot, Rect)> {
        let s = self.shared.lock().unwrap();
        let right = WIDTH - PAD;
        let mut v = vec![(Hot::Close, rect(right - 34.0, 16.0, 36.0, 36.0))];
        if self.tool.is_none() {
            let w = g.measure(t("Get yt-dlp"), 14.5, 600) + 56.0;
            v.push((Hot::GetTool, rect(PAD + 24.0, HEAD + 76.0, w, 42.0)));
            return v;
        }
        let w = g.measure(t("Paste"), 13.5, 600) + 30.0;
        v.push((Hot::Paste, rect(right - w - 7.0, 73.0, w, 36.0)));
        let mut y = HEAD;
        if let Some(i) = &s.info {
            let mut x = PAD + 254.0;
            for (n, (label, height)) in QUALITY.iter().enumerate() {
                // Offer only what the video has.
                if *height > 0 && i.height > 0 && *height > i.height.max(720) {
                    continue;
                }
                let w = g.measure(if label.is_empty() { t("Sound") } else { label }, 13.0, 600) + 24.0;
                v.push((Hot::Quality(n), rect(x, y + 74.0, w, 30.0)));
                x += w + 6.0;
            }
            v.push((Hot::Download, rect(PAD + 254.0, y + 118.0, 150.0, 40.0)));
            v.push((Hot::Editing, rect(PAD + 414.0, y + 118.0, 158.0, 40.0)));
        }
        if s.info.is_some() || s.looking || s.error.is_some() {
            y += INFO;
        }
        if !s.jobs.is_empty() {
            let w = g.measure(t("Open folder"), 13.0, 500) + 16.0;
            v.push((Hot::Folder, rect(right - w, y + 6.0, w, 28.0)));
            for i in 0..s.jobs.len().min(ROWS) {
                let r = rect(PAD, y + 42.0 + i as f32 * ROW, WIDTH - 2.0 * PAD, ROW - 6.0);
                v.push((Hot::Remove(i), rect(r.right() - 42.0, r.y + 14.0, 32.0, 32.0)));
                v.push((Hot::Job(i), r));
            }
        }
        v
    }
    fn hit(&self, g: &Gfx, x: f32, y: f32) -> Option<Hot> {
        self.spots(g).into_iter().find(|s| s.1.contains(x, y)).map(|s| s.0)
    }
}

impl View for Loader {
    fn pop(&self) -> &Pop {
        &self.pop
    }
    fn pop_mut(&mut self) -> &mut Pop {
        &mut self.pop
    }
    fn height(&self) -> f32 {
        let s = self.shared.lock().unwrap();
        if self.tool.is_none() {
            return HEAD + 144.0;
        }
        let info = if s.info.is_some() || s.looking || s.error.is_some() { INFO } else { 0.0 };
        let n = s.jobs.len().min(ROWS);
        HEAD + info + if n > 0 { 50.0 + n as f32 * ROW } else { 0.0 }
    }
    fn opened(&mut self, _: &Ctx) {
        self.tool = find_tool();
        self.on_news_here();
    }
    fn closed(&mut self) {
        self.pictures.clear();
        self.hot = None;
    }
    fn on_news(&mut self, _: &Ctx) -> Do {
        self.on_news_here();
        Do::Paint
    }
    fn on_tick(&mut self, _: &Ctx) -> Do {
        if self.tool.is_none() {
            self.tool = find_tool(); // the installation may just have finished
            return Do::Paint;
        }
        Do::Nothing
    }
    fn typing(&self) -> bool {
        self.tool.is_some()
    }
    fn draggable(&self, x: f32, y: f32) -> bool {
        y < 62.0 && x < WIDTH - 60.0
    }
    fn on_key(&mut self, _: &Ctx, vk: u32, ctrl: bool, _: bool) -> Do {
        match vk {
            0x1B => return Do::Close,
            0x0D => {
                let ready = self.shared.lock().unwrap().info.is_some();
                if ready { self.download() } else { self.look() }
            }
            _ => match self.field.key(self.pop.hwnd, vk, ctrl) {
                Edit::No => return Do::Nothing,
                Edit::Moved => {}
                Edit::Changed => self.look(),
            },
        }
        Do::Paint
    }
    fn on_char(&mut self, _: &Ctx, ch: char) -> Do {
        if ch.is_control() {
            return Do::Nothing;
        }
        self.field.insert(ch.encode_utf8(&mut [0; 4]));
        // Typed links are looked up with Enter, so not every letter starts a request.
        let mut s = self.shared.lock().unwrap();
        s.turn += 1;
        (s.info, s.error, s.looking) = (None, None, false);
        Do::Paint
    }
    fn on_move(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        let hot = self.hit(&c.gfx, x, y);
        if std::mem::replace(&mut self.hot, hot) == hot { Do::Nothing } else { Do::Paint }
    }
    fn on_click(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        match self.hit(&c.gfx, x, y) {
            Some(Hot::Close) => return Do::Close,
            Some(Hot::Paste) => {
                self.field = Field::default();
                self.field.paste(self.pop.hwnd);
                self.look();
            }
            Some(Hot::Quality(i)) => self.quality = i,
            Some(Hot::Editing) => self.editing = !self.editing,
            Some(Hot::Download) => self.download(),
            Some(Hot::GetTool) => {
                // Runs in its own window, where winget shows what it does and asks what it has to.
                let _ = Command::new("winget")
                    .args(["install", "--id", "yt-dlp.yt-dlp", "-e", "--source", "winget"])
                    .creation_flags(CREATE_NEW_CONSOLE)
                    .spawn();
            }
            Some(Hot::Folder) => shell::open(&Target::File(shell::downloads().to_string_lossy().into_owned())),
            Some(Hot::Job(i)) => {
                if let Some(Stage::Done(f)) = self.shared.lock().unwrap().jobs.get(i).map(|j| &j.stage) {
                    shell::show_in_folder(f);
                }
            }
            Some(Hot::Remove(i)) => {
                let mut j = self.shared.lock().unwrap().jobs.remove(i);
                if let Some(c) = &mut j.child {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
            None => return Do::Nothing,
        }
        Do::Paint
    }

    fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = &x.gfx;
        let spots = self.spots(g);
        // The wanted quality, or the best one this video has.
        let offered = spots.iter().filter_map(|s| if let Hot::Quality(n) = s.0 { Some(n) } else { None });
        let chosen = offered.filter(|n| *n >= self.quality).min();
        c.panel(rect(0.0, 0.0, WIDTH, height), 28.0, rect(0.0, 0.0, WIDTH, HEIGHT));
        c.text(g, t("Downloader"), rect(PAD + 4.0, 14.0, 300.0, 40.0), 19.0, 600, white(1.0), Align::Left);
        let s = self.shared.lock().unwrap();
        let mut y = HEAD;
        if self.tool.is_none() {
            let r = rect(PAD, 66.0, WIDTH - 2.0 * PAD, height - 66.0 - PAD);
            c.fill(r, 22.0, white(0.09));
            let about = t(
                "Downloads are done by yt-dlp, a free open-source tool. Zack does not include it. The button installs it with winget, the package manager of Windows.",
            );
            c.block(g, about, rect(PAD + 24.0, 88.0, r.w - 48.0, 90.0), 14.5, 400, white(0.85));
        } else {
            let bar = rect(PAD, 66.0, WIDTH - 2.0 * PAD, 50.0);
            c.fill(bar, 25.0, white(0.12));
            c.stroke(bar.inset(0.5), 24.5, white(0.14), 1.0);
            c.icon(g, '\u{E71B}', rect(bar.x + 10.0, bar.y, 34.0, 50.0), 16.0, white(0.75));
            let area = rect(bar.x + 48.0, bar.y, bar.w - 48.0 - 110.0, 50.0);
            self.field.draw(c, g, area, 15.5, t("Paste a link"), x.caret_on.get());
        }
        if s.info.is_some() || s.looking || s.error.is_some() {
            let r = rect(PAD, y, WIDTH - 2.0 * PAD, INFO - 12.0);
            c.fill(r, 22.0, white(0.09));
            match (&s.info, &s.error) {
                (Some(i), _) => {
                    let pic = rect(r.x + 14.0, r.y + 14.0, 224.0, INFO - 40.0);
                    self.draw_picture(g, c, i, pic, 16.0);
                    if !i.length.is_empty() {
                        let w = g.measure(&i.length, 12.0, 600) + 14.0;
                        let q = rect(pic.right() - w - 8.0, pic.bottom() - 30.0, w, 22.0);
                        c.fill(q, 11.0, rgba(0.0, 0.0, 0.0, 0.7));
                        c.text(g, &i.length, q, 12.0, 600, white(0.95), Align::Center);
                    }
                    let w = r.right() - (PAD + 254.0) - 14.0;
                    c.text(g, &i.title, rect(PAD + 254.0, y + 16.0, w, 26.0), 16.0, 600, white(1.0), Align::Left);
                    c.text(g, &i.from, rect(PAD + 254.0, y + 42.0, w, 20.0), 13.0, 400, white(0.6), Align::Left);
                }
                (None, Some(e)) => {
                    c.text(
                        g,
                        t("That link did not work"),
                        rect(r.x + 24.0, r.y + 26.0, r.w - 48.0, 26.0),
                        16.0,
                        600,
                        white(0.95),
                        Align::Left,
                    );
                    c.block(g, e, rect(r.x + 24.0, r.y + 62.0, r.w - 48.0, 90.0), 13.5, 400, white(0.6));
                }
                _ => c.text(g, t("Looking at the link …"), r, 15.0, 500, white(0.7), Align::Center),
            }
            y += INFO;
        }
        if !s.jobs.is_empty() {
            c.text(g, t("Your downloads"), rect(PAD + 4.0, y + 6.0, 300.0, 28.0), 14.0, 600, white(0.9), Align::Left);
        }
        for (hot, r) in spots {
            let hover = self.hot == Some(hot);
            match hot {
                Hot::Close => {
                    if hover {
                        c.fill(r, 18.0, white(0.14));
                    }
                    c.icon(g, '\u{E8BB}', r, 11.0, white(0.85));
                }
                Hot::Paste => {
                    c.fill(r, 18.0, white(if hover { 0.26 } else { 0.16 }));
                    c.text(g, t("Paste"), r, 13.5, 600, white(0.95), Align::Center);
                }
                Hot::Quality(n) => {
                    let on = Some(n) == chosen;
                    c.fill(
                        r,
                        15.0,
                        white(if on {
                            0.97
                        } else if hover {
                            0.2
                        } else {
                            0.11
                        }),
                    );
                    let label = if QUALITY[n].0.is_empty() { t("Sound") } else { QUALITY[n].0 };
                    c.text(g, label, r, 13.0, 600, if on { INK } else { white(0.9) }, Align::Center);
                }
                Hot::Download | Hot::GetTool => {
                    c.fill(r, 21.0, white(if hover { 0.85 } else { 0.97 }));
                    c.text(g, if hot == Hot::GetTool { t("Get yt-dlp") } else { t("Download") }, r, 14.5, 600, INK, Align::Center);
                }
                Hot::Editing => {
                    let q = rect(r.x + 6.0, r.y + 10.0, 20.0, 20.0);
                    if self.editing {
                        c.fill(q, 6.0, c.accent);
                        c.icon(g, '\u{E73E}', q, 11.0, INK);
                    } else {
                        c.stroke(q.inset(0.5), 6.0, white(if hover { 0.7 } else { 0.4 }), 1.2);
                    }
                    c.text(g, t("For editing"), rect(r.x + 34.0, r.y, r.w - 34.0, r.h), 13.5, 500, white(0.9), Align::Left);
                }
                Hot::Folder => c.text(g, t("Open folder"), r, 13.0, 500, white(if hover { 0.95 } else { 0.6 }), Align::Center),
                Hot::Job(i) => {
                    let over = matches!(self.hot, Some(Hot::Job(h) | Hot::Remove(h)) if h == i);
                    self.draw_job(g, c, &s.jobs[i], r, over);
                }
                Hot::Remove(_) => {}
            }
        }
        for (i, job) in s.jobs.iter().take(ROWS).enumerate() {
            if matches!(self.hot, Some(Hot::Job(h) | Hot::Remove(h)) if h == i) || matches!(job.stage, Stage::Running(..)) {
                let q = rect(WIDTH - PAD - 42.0, y + 42.0 + i as f32 * ROW + 14.0, 32.0, 32.0);
                if self.hot == Some(Hot::Remove(i)) {
                    c.fill(q, 16.0, white(0.16));
                }
                c.icon(g, '\u{E8BB}', q, 10.0, white(0.8));
            }
        }
    }
}

impl Loader {
    fn on_news_here(&mut self) {
        let list: Vec<String> = {
            let s = self.shared.lock().unwrap();
            s.info.iter().chain(s.jobs.iter().map(|j| &j.info)).map(|i| i.picture.clone()).collect()
        };
        self.pictures.want(list.iter().map(String::as_str));
        self.pictures.take(self.pop.canvas.as_ref());
    }

    fn draw_picture(&self, g: &Gfx, c: &Canvas, i: &Info, r: Rect, radius: f32) {
        match self.pictures.get(&i.picture) {
            Some(b) => c.picture(b, r, radius, 1.0, true),
            None => {
                c.fill(r, radius, white(0.10));
                c.icon(g, '\u{E714}', r, (r.h * 0.28).min(26.0), white(0.6));
            }
        }
    }

    fn draw_job(&self, g: &Gfx, c: &Canvas, j: &Job, r: Rect, hover: bool) {
        c.fill(r, 18.0, white(if hover { 0.13 } else { 0.09 }));
        self.draw_picture(g, c, &j.info, rect(r.x + 8.0, r.y + 8.0, 76.0, 44.0), 10.0);
        let x = r.x + 98.0;
        let w = r.w - 98.0 - 54.0;
        c.text(g, &j.info.title, rect(x, r.y + 9.0, w, 22.0), 14.0, 600, white(0.97), Align::Left);
        let kind = if j.sound { t("Sound") } else { "Video" };
        let (line, color) = match &j.stage {
            Stage::Running(p, speed) if speed.is_empty() || speed.starts_with("Unknown") => (format!("{:.0} %", p * 100.0), white(0.6)),
            Stage::Running(p, speed) => (format!("{:.0} %  ·  {speed}", p * 100.0), white(0.6)),
            Stage::Done(_) => (format!("{kind}  ·  {}", t("Done")), white(0.6)),
            // Sites change often, and an old yt-dlp is then turned away.
            Stage::Failed(e) if e.contains("403") => {
                (t("Refused. Updating yt-dlp often helps: winget upgrade yt-dlp").into(), rgba(1.0, 0.6, 0.6, 1.0))
            }
            Stage::Failed(e) => (e.clone(), rgba(1.0, 0.6, 0.6, 1.0)),
        };
        c.text(g, &line, rect(x, r.y + 29.0, w, 18.0), 12.5, 400, color, Align::Left);
        if let Stage::Running(p, _) = &j.stage {
            let bar = rect(x, r.bottom() - 9.0, w, 3.0);
            c.fill(bar, 1.5, white(0.18));
            c.fill(rect(bar.x, bar.y, (bar.w * p).max(3.0), 3.0), 1.5, c.accent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_web_links_reach_the_tool() {
        assert!(is_link("https://vimeo.com/1"));
        for bad in ["", "--exec=calc", "https://a b", "file:///c:/x", "C:\\x"] {
            assert!(!is_link(bad), "{bad}");
        }
        assert_eq!(reason("WARNING: x\nERROR: [generic] Not found\n"), "[generic] Not found");
    }
}
