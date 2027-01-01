//! The hub hangs from the middle of the upper edge: music, mixer, timer, a list, the clipboard,
//! a shelf for files, voice calls in Discord, and the way to the other tools.

mod draw;
mod keep;
mod timer;

use super::field::{Edit, Field};
use super::gfx::*;
use super::pictures::Pictures;
use super::{Ctx, Do, Pop, View, Which};
use crate::config::Config;
use crate::discord::{self, Call, Order, Stage};
use crate::engine::{Image, Notify, Target};
use crate::lyrics::{Found, Lyrics, line_at};
use crate::sys::clipboard::{Clip, Content};
use crate::sys::{Cmd, State, shell};
use crate::text::t;
use keep::Task;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
pub use timer::Countdown;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;

pub const WIDTH: f32 = 560.0;
/// As tall as the tallest page.
pub const HEIGHT: f32 = TOP + SEE as f32 * ROW + 14.0;
const PLAIN: f32 = 178.0;
const WORDS: f32 = 62.0;
const EMPTY: f32 = 132.0;
const RADIUS: f32 = 32.0;

/// Where the content of a page begins, and the rows that fit below.
const TOP: f32 = 56.0;
const ROW: f32 = 44.0;
const SEE: usize = 5;

/// Files on the shelf.
const TILES: usize = 5;
const TILE: Rect = rect(24.0, TOP + 2.0, 96.0, 104.0);
const GAP: f32 = 8.0;

/// People in a call.
const FACE: Rect = rect(24.0, TOP + 56.0, 96.0, 82.0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Music,
    Mixer,
    Timer,
    List,
    Clips,
    Files,
    /// Only if the user wants it.
    Discord,
    More,
}

impl Page {
    const ALL: [Page; 8] = [Page::Music, Page::Mixer, Page::Timer, Page::List, Page::Clips, Page::Files, Page::Discord, Page::More];
    pub fn icon(self) -> char {
        ['\u{EC4F}', '\u{E767}', '\u{E916}', '\u{E9D5}', '\u{E77F}', '\u{E8B7}', '\u{E95B}', '\u{F0E2}'][self as usize]
    }
}

/// Behind "more".
/// The last one only if the user wants the recorder.
const TOOLS: [Which; 7] = [Which::Planner, Which::Loader, Which::Board, Which::Search, Which::Panel, Which::Settings, Which::Recorder];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    Tab(Page),
    Previous,
    Play,
    Next,
    Seek,
    Lyrics,
    Mute(usize),
    Level(usize),
    Preset(u64),
    Minute(i64),
    Start,
    Stop,
    Add,
    Row(usize),
    Remove(usize),
    Clear,
    SwitchOn,
    Tool(usize),
    /// A step on the way to Discord.
    Step(usize),
    Connect,
    Mic,
    Headset,
    Leave,
}

/// One line of the mixer.
struct Channel {
    name: String,
    icon: Icon,
    value: f32,
    muted: bool,
}
enum Icon {
    Glyph(char),
    /// Under which name `pictures` has it.
    Named(String),
}

pub struct Hub {
    pub pop: Pop,
    pub page: Page,
    /// Opened by touching the edge: closes when the mouse leaves, and never takes the focus.
    pub hovering: bool,
    recorder: bool,
    state: State,
    art: Option<(usize, ID2D1Bitmap)>,
    /// The colour of the cover.
    tint: Option<Color>,
    hot: Option<Hot>,
    /// The first row that is visible.
    first: usize,
    lyrics: Lyrics,
    /// There is room for lyrics.
    wordy: bool,
    /// The slider that is being moved.
    drag: Option<usize>,
    tasks: Vec<Task>,
    adding: Option<Field>,
    clips: Vec<Clip>,
    /// The user does not want the clipboard remembered.
    off: bool,
    small: HashMap<u64, ID2D1Bitmap>,
    shelf: Vec<String>,
    /// A file that is held down: a click or the beginning of a drag.
    held: Option<(usize, f32, f32)>,
    pictures: Pictures,
    /// The user wants the page for Discord.
    discord: bool,
    /// Whether Zack has the number of an application to ask Discord with.
    known: bool,
    call: Call,
    /// What was in the clipboard is no such number.
    wrong: bool,
}

impl Hub {
    pub fn new(pop: Pop, n: Notify) -> Hub {
        Hub {
            pop,
            page: Page::Music,
            hovering: false,
            recorder: false,
            state: State::default(),
            art: None,
            tint: None,
            hot: None,
            first: 0,
            lyrics: Lyrics::new(n),
            wordy: false,
            drag: None,
            tasks: vec![],
            adding: None,
            clips: vec![],
            off: false,
            small: HashMap::new(),
            shelf: vec![],
            held: None,
            pictures: Pictures::new(n, 112),
            discord: false,
            known: false,
            call: Call::default(),
            wrong: false,
        }
    }

    pub fn turn_to(&mut self, c: &Ctx, page: Page) {
        (self.page, self.first, self.hot, self.held, self.drag, self.adding) = (page, 0, None, None, None, None);
        self.wrong = false;
        if let Some(d) = c.discord.as_ref().filter(|_| page == Page::Discord) {
            d.look();
        }
        self.refresh(c);
    }

    /// Gets what the current page needs.
    pub fn refresh(&mut self, c: &Ctx) {
        self.recorder = c.config.recorder;
        self.wordy = c.config.lyrics && self.state.media.is_some();
        (self.discord, self.known) = (c.config.discord, c.discord.is_some());
        self.call = c.discord.as_ref().map(|d| d.call()).unwrap_or_default();
        if self.page == Page::Discord && !self.discord {
            self.page = Page::Music;
        }
        match self.page {
            Page::Music if c.config.lyrics => self.want_lyrics(),
            Page::Mixer => {
                c.system.send(Cmd::Voices);
                self.pictures.want(self.state.voices.iter().map(|v| v.icon.as_str()));
            }
            Page::Clips => {
                self.off = c.clipboard.is_none();
                self.clips = c.clipboard.as_ref().map(|c| c.list()).unwrap_or_default();
                for x in &self.clips {
                    if let (Content::Picture { small, .. }, Some(canvas)) = (&x.content, &self.pop.canvas)
                        && !self.small.contains_key(&x.id)
                        && let Some(b) = canvas.upload(small.width, small.height, &small.pixels)
                    {
                        self.small.insert(x.id, b);
                    }
                }
            }
            Page::Files => self.pictures.want(self.shelf.iter().map(String::as_str)),
            Page::Discord => self.pictures.want(self.call.people.iter().map(|p| p.face.as_str())),
            _ => {}
        }
        self.first = self.first.min(self.last());
    }

    // ---- lyrics ----

    fn want_lyrics(&self) {
        if let Some(m) = &self.state.media {
            self.lyrics.want(&m.title, &m.artist, m.length);
        }
    }
    fn words(&self, c: &Ctx) -> Option<Found> {
        let m = self.state.media.as_ref().filter(|_| c.config.lyrics)?;
        self.lyrics.of(&m.title, &m.artist)
    }
    /// Milliseconds until another line is sung, if anybody is looking.
    pub fn next_line(&self, c: &Ctx) -> Option<u32> {
        if !self.pop.is_open() || self.page != Page::Music {
            return None;
        }
        let m = self.state.media.as_ref().filter(|m| m.playing)?;
        let Some(Found::Lines(l)) = self.words(c) else { return None };
        let at = m.position();
        let next = l.get(line_at(&l, at).map_or(0, |i| i + 1))?.0;
        Some(((next - at) * 1000.0).clamp(10.0, 60_000.0) as u32 + 10)
    }

    // ---- mixer ----

    fn channels(&self) -> Vec<Channel> {
        let s = &self.state;
        let main = |l: &crate::sys::audio::Level, name: &str, on, off| Channel {
            name: name.to_owned(),
            icon: Icon::Glyph(if l.muted { off } else { on }),
            value: l.value,
            muted: l.muted,
        };
        let mut v: Vec<Channel> = s.out.iter().map(|l| main(l, t("Everything"), '\u{E767}', '\u{E74F}')).collect();
        v.extend(s.mic.iter().map(|l| main(l, &l.name, '\u{E720}', '\u{EC54}')));
        v.extend(s.voices.iter().map(|x| Channel {
            name: if x.key.is_empty() { t("Windows sounds").to_owned() } else { x.name.clone() },
            icon: if x.icon.is_empty() { Icon::Glyph('\u{E782}') } else { Icon::Named(x.icon.clone()) },
            value: x.value,
            muted: x.muted,
        }));
        v
    }

    /// Index in `voices`, or which of the two main volumes it is.
    fn voice(&self, i: usize) -> Result<usize, bool> {
        let (out, mic) = (self.state.out.is_some() as usize, self.state.mic.is_some() as usize);
        if i >= out + mic { Ok(i - out - mic) } else { Err(out == 1 && i == 0) }
    }

    fn set_level(&mut self, c: &Ctx, i: usize, value: f32) {
        let value = (value.clamp(0.0, 1.0) * 100.0).round() / 100.0;
        let set = |l: &mut Option<crate::sys::audio::Level>| {
            if let Some(l) = l {
                (l.value, l.muted) = (value, false)
            }
        };
        match self.voice(i) {
            Err(true) => {
                set(&mut self.state.out);
                c.system.send(Cmd::Output(value));
            }
            Err(false) => {
                set(&mut self.state.mic);
                c.system.send(Cmd::Mic(value));
            }
            Ok(i) => {
                if let Some(v) = self.state.voices.get_mut(i) {
                    (v.value, v.muted) = (value, false);
                    c.system.send(Cmd::Voice(v.key.clone(), value));
                }
            }
        }
    }

    fn mute(&mut self, c: &Ctx, i: usize) {
        match self.voice(i) {
            Err(true) => c.system.send(Cmd::MuteOutput),
            Err(false) => c.system.send(Cmd::MuteMic),
            Ok(i) => {
                if let Some(v) = self.state.voices.get_mut(i) {
                    v.muted = !v.muted;
                    c.system.send(Cmd::MuteVoice(v.key.clone(), v.muted));
                }
            }
        }
    }

    // ---- list ----

    fn add_task(&mut self) {
        let Some(f) = &mut self.adding else { return };
        let text = f.text.trim().to_owned();
        if text.is_empty() {
            self.adding = None;
            return;
        }
        *f = Field::default();
        self.tasks.insert(0, Task { done: false, text });
        self.first = 0;
        keep::save_tasks(&self.tasks);
    }

    // ---- shelf ----

    pub fn put_on_shelf(&mut self, c: &Ctx, files: Vec<String>) {
        if !files.is_empty() {
            keep::put_on_shelf(&mut self.shelf, files);
            keep::save_shelf(&self.shelf);
        }
        self.turn_to(c, Page::Files);
    }

    // ---- discord ----

    fn in_call(&self) -> bool {
        self.call.stage == Stage::Ready && !self.call.channel.is_empty()
    }

    fn step(&mut self, c: &Ctx, i: usize) -> Do {
        match i {
            0 => shell::open(&Target::Web(discord::PORTAL.into())),
            1 => shell::copy_text(self.pop.hwnd, discord::REDIRECT),
            _ => {
                let id = shell::paste_text(self.pop.hwnd).map(|s| s.trim().to_owned()).filter(|s| discord::is_id(s));
                self.wrong = id.is_none();
                if let Some(discord_id) = id {
                    return Do::Settings(Box::new(Config { discord_id, ..c.config.clone() }));
                }
            }
        }
        Do::Paint
    }

    // ---- layout ----

    /// The pages the user can turn to.
    fn pages(&self) -> Vec<Page> {
        Page::ALL.into_iter().filter(|p| *p != Page::Discord || self.discord).collect()
    }

    /// Entries on this page, and how many of them are visible at once.
    fn len(&self) -> usize {
        match self.page {
            Page::Mixer => self.state.out.is_some() as usize + self.state.mic.is_some() as usize + self.state.voices.len(),
            Page::List => self.tasks.len(),
            Page::Clips => self.clips.len(),
            Page::Files => self.shelf.len(),
            Page::Discord if self.in_call() => self.call.people.len(),
            _ => 0,
        }
    }
    fn fits(&self) -> usize {
        match self.page {
            Page::Files | Page::Discord => 2 * TILES,
            Page::List if self.adding.is_some() => SEE - 1,
            _ => SEE,
        }
    }
    /// How many entries scroll by at once.
    fn leap(&self) -> usize {
        if matches!(self.page, Page::Files | Page::Discord) { TILES } else { 1 }
    }
    /// The furthest one can scroll.
    fn last(&self) -> usize {
        self.len().saturating_sub(self.fits()).div_ceil(self.leap()) * self.leap()
    }
    fn shown(&self) -> std::ops::Range<usize> {
        self.first..self.len().min(self.first + self.fits())
    }
    /// Place of the visible entry `n`.
    fn place(&self, n: usize) -> Rect {
        if matches!(self.page, Page::Files | Page::Discord) {
            let t = if self.page == Page::Files { TILE } else { FACE };
            let (col, row) = ((n % TILES) as f32, (n / TILES) as f32);
            return rect(t.x + col * (t.w + GAP), t.y + row * (t.h + 2.0), t.w, t.h);
        }
        let n = n + (self.page == Page::List && self.adding.is_some()) as usize;
        rect(16.0, TOP + n as f32 * ROW, WIDTH - 32.0, ROW - 4.0)
    }

    /// The label in the upper right corner, and whether it stands for something that is on.
    fn corner(&self, c: &Config) -> Option<(Hot, &'static str, bool)> {
        match self.page {
            Page::Music if self.state.media.is_some() => Some((Hot::Lyrics, t("Lyrics"), c.lyrics)),
            Page::List if self.tasks.iter().any(|t| t.done) => Some((Hot::Clear, t("Clear done"), false)),
            Page::Clips if !self.clips.is_empty() => Some((Hot::Clear, t("Clear"), false)),
            Page::Files if !self.shelf.is_empty() => Some((Hot::Clear, t("Clear"), false)),
            Page::Discord if self.known && !self.in_call() => Some((Hot::Clear, t("Disconnect"), false)),
            _ => None,
        }
    }

    fn spots(&self, c: &Ctx) -> Vec<(Hot, Rect)> {
        let right = WIDTH - 22.0;
        let pages = self.pages();
        let (pitch, wide) = if pages.len() > 7 { (40.0, 36.0) } else { (46.0, 40.0) };
        let tab = |(i, p)| (Hot::Tab(p), rect(22.0 + i as f32 * pitch, 12.0, wide, 32.0));
        let mut v: Vec<_> = pages.into_iter().enumerate().map(tab).collect();
        let mut edge = right;
        if self.page == Page::List {
            edge -= 32.0;
            v.push((Hot::Add, rect(edge, 12.0, 32.0, 32.0)));
            edge -= 8.0;
        }
        if let Some((hot, label, _)) = self.corner(&c.config) {
            let w = c.gfx.measure(label, 13.0, 600) + 28.0;
            v.push((hot, rect(edge - w, 12.0, w, 32.0)));
        }
        match self.page {
            Page::Music if self.state.media.is_some() => {
                for (i, h) in [Hot::Previous, Hot::Play, Hot::Next].into_iter().enumerate() {
                    v.push((h, rect(WIDTH - 24.0 - 144.0 + i as f32 * 50.0, 70.0, 44.0, 44.0)));
                }
                v.push((Hot::Seek, rect(76.0, 136.0, WIDTH - 152.0, 22.0)));
            }
            Page::Music => {}
            Page::Mixer => {
                for (n, i) in self.shown().enumerate() {
                    let r = self.place(n);
                    v.push((Hot::Level(i), rect(r.x + 184.0, r.y, 276.0, r.h)));
                    v.push((Hot::Mute(i), rect(r.x, r.y, 178.0, r.h)));
                }
            }
            Page::Timer => {
                v.push((Hot::Start, rect(WIDTH - 24.0 - 108.0, 62.0, 50.0, 50.0)));
                v.push((Hot::Stop, rect(WIDTH - 24.0 - 50.0, 62.0, 50.0, 50.0)));
                for (i, m) in [5, 15, 25, 50].into_iter().enumerate() {
                    v.push((Hot::Preset(m), rect(26.0 + i as f32 * 74.0, 128.0, 68.0, 32.0)));
                }
                v.push((Hot::Minute(-1), rect(WIDTH - 24.0 - 108.0, 128.0, 50.0, 32.0)));
                v.push((Hot::Minute(1), rect(WIDTH - 24.0 - 50.0, 128.0, 50.0, 32.0)));
            }
            Page::Clips if c.clipboard.is_none() => {
                let w = c.gfx.measure(t("Switch on"), 14.0, 600) + 44.0;
                v.push((Hot::SwitchOn, rect((WIDTH - w) / 2.0, TOP + 40.0, w, 36.0)));
            }
            Page::List | Page::Clips => {
                for (n, i) in self.shown().enumerate() {
                    let r = self.place(n);
                    v.push((Hot::Remove(i), rect(r.right() - 38.0, r.y + 4.0, 32.0, 32.0)));
                    v.push((Hot::Row(i), r));
                }
            }
            Page::Files => {
                for (n, i) in self.shown().enumerate() {
                    let r = self.place(n);
                    v.push((Hot::Remove(i), rect(r.right() - 28.0, r.y + 4.0, 24.0, 24.0)));
                    v.push((Hot::Row(i), r));
                }
            }
            Page::Discord if !self.known => {
                for i in 0..3 {
                    let w = c.gfx.measure(self.step_label(i), 13.0, 600) + 30.0;
                    v.push((Hot::Step(i), rect(right - 2.0 - w, TOP + 40.0 + i as f32 * ROW, w, 32.0)));
                }
            }
            Page::Discord => match &self.call.stage {
                Stage::Ask | Stage::Trouble(_) => {
                    let w = c.gfx.measure(self.connect_label(), 14.0, 600) + 44.0;
                    v.push((Hot::Connect, rect((WIDTH - w) / 2.0, TOP + 44.0, w, 36.0)));
                }
                Stage::Ready => {
                    let list = [Hot::Mic, Hot::Headset, Hot::Leave];
                    let list = &list[..if self.in_call() { 3 } else { 2 }];
                    let x = right - 2.0 - list.len() as f32 * 50.0 + 6.0;
                    v.extend(list.iter().enumerate().map(|(i, h)| (*h, rect(x + i as f32 * 50.0, TOP, 44.0, 44.0))));
                }
                _ => {}
            },
            Page::More => {
                let w = (WIDTH - 48.0 - 2.0 * GAP) / 3.0;
                for i in 0..TOOLS.len() - !self.recorder as usize {
                    let (col, row) = ((i % 3) as f32, (i / 3) as f32);
                    v.push((
                        Hot::Tool(i),
                        rect(24.0 + col * (w + GAP), TOP + 2.0 + row * 58.0, if i == 6 { WIDTH - 48.0 } else { w }, 50.0),
                    ));
                }
            }
        }
        v
    }
    fn hit(&self, c: &Ctx, x: f32, y: f32) -> Option<(Hot, Rect)> {
        self.spots(c).into_iter().find(|s| s.1.contains(x, y))
    }

    fn shift(&self, c: &Ctx, minutes: i64) -> Do {
        let mut now = c.timer.get();
        let left = now.left().as_secs() as i64;
        // Lands on whole minutes unless the timer is running.
        let to = if now.running() { left + minutes * 60 } else { (left / 60 + minutes) * 60 };
        now.set(Duration::from_secs(to.max(60) as u64));
        c.timer.set(now);
        Do::Timer
    }

    fn step_label(&self, i: usize) -> &'static str {
        [t("Open page"), t("Copy address"), t("Paste ID")][i]
    }
    fn connect_label(&self) -> &'static str {
        if self.call.stage == Stage::Ask { t("Connect") } else { t("Try again") }
    }

    /// Made-up content for screenshots.
    pub fn demo(&mut self, words: &[(f64, &str)], tasks: &[(bool, &str)], files: &[(&str, Image)], apps: &[(&str, Image)]) {
        if let Some(m) = &self.state.media {
            self.lyrics.demo(&m.title, &m.artist, words.iter().map(|w| (w.0, w.1.to_owned())).collect());
        }
        self.tasks = tasks.iter().map(|t| Task { done: t.0, text: t.1.to_owned() }).collect();
        self.shelf = files.iter().map(|f| f.0.to_owned()).collect();
        for (name, i) in files.iter().chain(apps) {
            self.pictures.put(name, self.pop.canvas.as_ref(), i);
        }
    }
}

fn level_at(r: Rect, x: f32) -> f32 {
    (x - r.x - 10.0) / (r.w - 20.0)
}

impl View for Hub {
    fn pop(&self) -> &Pop {
        &self.pop
    }
    fn pop_mut(&mut self) -> &mut Pop {
        &mut self.pop
    }
    fn height(&self) -> f32 {
        let rows = |n: usize| TOP + n as f32 * ROW + 14.0;
        let n = self.shown().len();
        match self.page {
            Page::Music if self.wordy => PLAIN + WORDS,
            Page::Music | Page::Timer => PLAIN,
            Page::List if n > 0 || self.adding.is_some() => rows(n + self.adding.is_some() as usize),
            Page::Mixer | Page::Clips if n > 0 => rows(n),
            Page::Clips if self.off => EMPTY + 20.0,
            Page::Discord if !self.known => TOP + 40.0 + 3.0 * ROW + 6.0,
            Page::Discord => match self.call.stage {
                Stage::Ready if n > 0 => FACE.y + n.div_ceil(TILES) as f32 * (FACE.h + 2.0) + 12.0,
                Stage::Ready => TOP + 62.0,
                Stage::Ask | Stage::Trouble(_) => EMPTY + 20.0,
                _ => EMPTY,
            },
            Page::Files if n > TILES => TILE.y + 2.0 * TILE.h + 18.0,
            Page::Files => TILE.y + TILE.h + 16.0,
            Page::More => TOP + if self.recorder { 184.0 } else { 126.0 },
            _ => EMPTY,
        }
    }
    fn opened(&mut self, c: &Ctx) {
        self.tasks = keep::load_tasks();
        self.shelf = keep::load_shelf();
        c.system.send(Cmd::Refresh);
        let s = c.system.state.lock().unwrap().clone();
        self.on_state(c, s);
        self.turn_to(c, self.page);
    }
    fn closed(&mut self) {
        (self.art, self.hovering, self.adding, self.drag, self.held) = (None, false, None, None, None);
        self.clips.clear();
        self.small.clear();
        self.pictures.clear();
    }
    fn on_state(&mut self, c: &Ctx, mut s: State) -> Do {
        if self.drag.is_some() {
            // An older answer must not move the slider under the mouse.
            (s.out, s.mic, s.voices) = (self.state.out.take(), self.state.mic.take(), std::mem::take(&mut self.state.voices));
        }
        let art = s.media.as_ref().and_then(|m| m.art.clone());
        let key = art.as_ref().map(|a| Arc::as_ptr(a) as usize);
        if key != self.art.as_ref().map(|a| a.0) {
            self.tint = art.as_ref().and_then(|a| vivid(&a.pixels));
            self.art = art.and_then(|a| Some((key?, self.pop.canvas.as_ref()?.upload(a.width, a.height, &a.pixels)?)));
        }
        let voices = s.voices != self.state.voices;
        self.state = s;
        self.wordy = c.config.lyrics && self.state.media.is_some();
        if self.page == Page::Music && c.config.lyrics {
            self.want_lyrics();
        }
        if voices {
            self.pictures.want(self.state.voices.iter().map(|v| v.icon.as_str()));
            self.first = self.first.min(self.last());
        }
        Do::Paint
    }
    fn on_news(&mut self, c: &Ctx) -> Do {
        self.pictures.take(self.pop.canvas.as_ref());
        if self.page == Page::Clips || c.discord.is_some() {
            self.refresh(c);
        }
        Do::Paint
    }
    fn on_tick(&mut self, c: &Ctx) -> Do {
        match self.page {
            Page::Music | Page::Timer | Page::Clips => Do::Paint,
            Page::Mixer => {
                if self.drag.is_none() {
                    c.system.send(Cmd::Voices); // comes back only when something is different
                }
                Do::Nothing
            }
            _ => Do::Nothing,
        }
    }
    fn typing(&self) -> bool {
        self.adding.is_some()
    }

    fn on_key(&mut self, c: &Ctx, vk: u32, ctrl: bool, shift: bool) -> Do {
        if let Some(f) = &mut self.adding {
            match vk {
                0x1B => self.adding = None,
                0x0D => self.add_task(),
                _ if f.key(self.pop.hwnd, vk, ctrl) == Edit::No => return Do::Nothing,
                _ => {}
            }
            return Do::Paint;
        }
        match vk {
            0x1B => return Do::Close,
            0x09 => {
                let pages = self.pages();
                let (n, at) = (pages.len(), pages.iter().position(|p| *p == self.page).unwrap_or(0));
                self.turn_to(c, pages[(at + if shift { n - 1 } else { 1 }) % n]);
            }
            0x56 if ctrl && self.page == Page::Files => {
                let files = shell::paste_files(self.pop.hwnd);
                self.put_on_shelf(c, files);
            }
            0x0D if self.page == Page::List => self.adding = Some(Field::default()),
            _ => return Do::Nothing,
        }
        Do::Paint
    }
    fn on_char(&mut self, _: &Ctx, ch: char) -> Do {
        match &mut self.adding {
            Some(f) if !ch.is_control() => {
                f.insert(ch.encode_utf8(&mut [0; 4]));
                Do::Paint
            }
            _ => Do::Nothing,
        }
    }

    fn on_move(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        if let Some(i) = self.drag {
            if let Some((_, r)) = self.spots(c).into_iter().find(|s| s.0 == Hot::Level(i)) {
                self.set_level(c, i, level_at(r, x));
            }
            return Do::Paint;
        }
        if let Some((i, x0, y0)) = self.held
            && (x - x0).hypot(y - y0) > 6.0
        {
            self.held = None;
            return self.shelf.get(i).map_or(Do::Nothing, |f| Do::Drag(f.clone()));
        }
        let hot = self.hit(c, x, y).map(|h| h.0);
        if std::mem::replace(&mut self.hot, hot) == hot { Do::Nothing } else { Do::Paint }
    }

    fn on_wheel(&mut self, c: &Ctx, _: f32, _: f32, up: bool) -> Do {
        if self.page == Page::Timer {
            return self.shift(c, if up { 1 } else { -1 });
        }
        let step = self.leap();
        let to = if up { self.first.saturating_sub(step) } else { (self.first + step).min(self.last()) };
        if std::mem::replace(&mut self.first, to) == to { Do::Nothing } else { Do::Paint }
    }

    fn on_click(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        let Some((hot, r)) = self.hit(c, x, y) else { return Do::Nothing };
        let mut timer = c.timer.get();
        match hot {
            Hot::Tab(p) => self.turn_to(c, p),
            Hot::Previous => c.system.send(Cmd::Previous),
            Hot::Play => c.system.send(Cmd::PlayPause),
            Hot::Next => c.system.send(Cmd::Next),
            Hot::Seek => {
                if let Some(m) = &mut self.state.media {
                    (m.at, m.seen) = (((x - r.x) / r.w).clamp(0.0, 1.0) as f64 * m.length, Some(Instant::now()));
                    c.system.send(Cmd::Seek(m.at));
                }
            }
            Hot::Lyrics => {
                let on = !c.config.lyrics;
                if on {
                    self.want_lyrics();
                }
                return Do::Settings(Box::new(Config { lyrics: on, ..c.config.clone() }));
            }
            Hot::Mute(i) => self.mute(c, i),
            Hot::Level(i) => {
                self.drag = Some(i);
                self.set_level(c, i, level_at(r, x));
            }
            Hot::Preset(m) => timer = Countdown::start_at(Duration::from_secs(m * 60)),
            Hot::Minute(m) => return self.shift(c, m),
            Hot::Start => timer.toggle(),
            Hot::Stop => timer = Countdown::default(),
            Hot::Add => {
                // Whoever types may move the mouse away.
                self.hovering = false;
                self.first = 0;
                self.adding = if self.adding.is_some() { None } else { Some(Field::default()) };
            }
            Hot::Row(i) if self.page == Page::List => {
                self.tasks[i].done = !self.tasks[i].done;
                keep::save_tasks(&self.tasks);
            }
            Hot::Row(i) if self.page == Page::Clips => {
                if let (Some(b), Some(x)) = (&c.clipboard, self.clips.get(i)) {
                    b.copy(x.id);
                }
                return Do::Close; // back to where it is going to be pasted
            }
            Hot::Row(i) => self.held = Some((i, x, y)),
            Hot::Remove(i) => {
                match self.page {
                    Page::List => {
                        self.tasks.remove(i);
                        keep::save_tasks(&self.tasks);
                    }
                    Page::Files => {
                        self.shelf.remove(i);
                        keep::save_shelf(&self.shelf);
                    }
                    _ => {
                        if let Some(b) = &c.clipboard {
                            b.remove(self.clips[i].id);
                        }
                    }
                }
                self.refresh(c);
            }
            Hot::Clear if self.page == Page::Discord => {
                discord::forget();
                return Do::Settings(Box::new(Config { discord_id: String::new(), ..c.config.clone() }));
            }
            Hot::Step(i) => return self.step(c, i),
            Hot::Connect | Hot::Mic | Hot::Headset | Hot::Leave => {
                if let Some(d) = &c.discord {
                    d.order(match hot {
                        Hot::Connect => Order::Connect,
                        Hot::Mic => Order::Mute(!self.call.mute),
                        Hot::Headset => Order::Deafen(!self.call.deaf),
                        _ => Order::Leave,
                    });
                }
                return Do::Nothing; // the page changes when Discord has done it
            }
            Hot::Clear => {
                match self.page {
                    Page::List => {
                        self.tasks.retain(|t| !t.done);
                        keep::save_tasks(&self.tasks);
                    }
                    Page::Files => {
                        self.shelf.clear();
                        keep::save_shelf(&self.shelf);
                    }
                    _ => {
                        if let Some(b) = &c.clipboard {
                            b.clear();
                        }
                    }
                }
                self.refresh(c);
            }
            Hot::SwitchOn => return Do::Settings(Box::new(Config { clipboard: true, ..c.config.clone() })),
            Hot::Tool(i) => return Do::Open(TOOLS[i]),
        }
        if timer != c.timer.replace(timer) { Do::Timer } else { Do::Paint }
    }

    fn on_release(&mut self, c: &Ctx, _: f32, _: f32) -> Do {
        if self.drag.take().is_some() {
            c.system.send(Cmd::Voices);
            return Do::Paint;
        }
        let Some((i, ..)) = self.held.take() else { return Do::Nothing };
        let Some(f) = self.shelf.get(i) else { return Do::Nothing };
        if shell::attributes(f).is_none() {
            // Moved or deleted in the meantime.
            self.shelf.remove(i);
            keep::save_shelf(&self.shelf);
            self.refresh(c);
            return Do::Paint;
        }
        shell::open(&Target::File(f.clone()));
        Do::Close
    }

    fn on_drop(&mut self, c: &Ctx, files: Vec<String>, _: f32, _: f32) -> Do {
        self.put_on_shelf(c, files);
        Do::Paint
    }

    fn draw(&self, c: &Ctx, height: f32) {
        self.paint(c, height);
    }
}
