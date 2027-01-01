//! The preview next to the action: what is being recorded, and the few buttons that go with it.

use crate::engine::Image;
use crate::rec::arrange::camera_in_front;
use crate::rec::camera::Seen;
use crate::rec::gpu::{H, Part, W};
use crate::rec::layer::{GRID, Look};
use crate::rec::session::Status;
use crate::rec::setup::{NONE, Setup, Sound};
use crate::text::t;
use crate::ui::gfx::*;
use crate::ui::key_name;
use crate::ui::pop::Pop;
use std::path::PathBuf;
use std::time::Instant;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;

pub const WIDTH: f32 = 272.0;
pub const HEIGHT: f32 = 580.0;
const PAD: f32 = 14.0;
/// How wide the video is while it is being arranged.
const LARGE: f32 = 396.0;
pub const RED: Color = rgba(1.0, 0.23, 0.25, 1.0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hot {
    Close,
    Area,
    Record,
    Setup,
    /// Shows the preview larger, to arrange what is in it.
    Arrange,
    /// Something in the video.
    Item(Item),
    /// An edge or corner of the chosen item: -1, 0 or 1 across and down.
    Grip(i8, i8),
    Folder,
    Play,
    Hide,
}

/// What the video consists of.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Item {
    Camera,
    Screen,
    Over(usize),
}

pub enum Note {
    Saved(PathBuf),
    Failed(String),
}

pub struct Live {
    pub pop: Pop,
    pub hot: Option<Hot>,
    pub picture: Option<ID2D1Bitmap>,
    pub status: Status,
    /// Whose sound is recorded.
    pub program: String,
    pub chosen: bool,
    pub note: Option<Note>,
    /// The file is being finished.
    pub busy: bool,
    /// The shortcut belongs to another program.
    pub taken: bool,
    /// Loudness, falling slowly so that the eye can follow.
    pub levels: [f32; 2],
    pub started: Option<Instant>,
    /// The preview is large, and everything in it can be moved and resized.
    pub editing: bool,
    /// The setup is open next to it.
    pub with_form: bool,
    /// The item with the grips.
    pub picked: Option<Item>,
    /// It is being moved or resized right now.
    pub pulling: bool,
    /// The overlay the setup is pointing at.
    pub mark: Option<usize>,
    /// Lines on which an item has just snapped, in pixels of the video.
    pub guides: (Option<f32>, Option<f32>),
}

impl Live {
    pub fn new(pop: Pop) -> Live {
        Live {
            pop,
            hot: None,
            picture: None,
            status: Status::default(),
            program: String::new(),
            chosen: false,
            note: None,
            busy: false,
            taken: false,
            levels: [0.0; 2],
            started: None,
            editing: false,
            with_form: false,
            picked: None,
            pulling: false,
            mark: None,
            guides: (None, None),
        }
    }

    /// Width and height of the window.
    pub fn size(editing: bool) -> (f32, f32) {
        if editing { (LARGE + 2.0 * PAD, HEIGHT + (LARGE + 2.0 * PAD - WIDTH) * 16.0 / 9.0) } else { (WIDTH, HEIGHT) }
    }
    fn width(&self) -> f32 {
        Self::size(self.editing).0
    }
    fn height(&self) -> f32 {
        Self::size(self.editing).1
    }
    /// Where the video is, in its own shape.
    pub fn video(&self) -> Rect {
        let w = self.width() - 2.0 * PAD;
        rect(PAD, 42.0, w, w * 16.0 / 9.0)
    }
    /// Pixels of the video for each step on the preview.
    pub fn step(&self) -> f32 {
        W as f32 / self.video().w
    }

    pub fn recording(&self) -> bool {
        self.started.is_some()
    }

    pub fn show_picture(&mut self, i: &Image) {
        self.picture = self.pop.canvas.as_ref().and_then(|c| c.upload(i.width, i.height, &i.pixels));
    }

    pub fn heard(&mut self, mic: f32, sound: f32) {
        for (l, new) in self.levels.iter_mut().zip([mic, sound]) {
            *l = new.min(1.0).max(*l * 0.72);
        }
    }

    pub fn spots(&self, g: &Gfx) -> Vec<(Hot, Rect)> {
        let mut v = vec![(Hot::Close, rect(self.width() - 40.0, 7.0, 30.0, 30.0))];
        if !self.with_form {
            v.push((Hot::Arrange, rect(self.width() - 72.0, 7.0, 30.0, 30.0)));
        }
        if self.note.is_some() {
            let b = self.note_box();
            v.push((Hot::Hide, rect(b.right() - 34.0, b.y + 6.0, 28.0, 28.0)));
            if let Some(Note::Saved(_)) = self.note {
                let w = g.measure(t("Play"), 13.0, 600) + 26.0;
                v.push((Hot::Play, rect(b.x + 12.0, b.bottom() - 42.0, w, 30.0)));
                let f = g.measure(t("Open folder"), 13.0, 600) + 26.0;
                v.push((Hot::Folder, rect(b.x + 18.0 + w, b.bottom() - 42.0, f, 30.0)));
            }
        }
        let y = self.height() - 66.0;
        v.push((Hot::Area, rect(28.0, y + 6.0, 44.0, 44.0)));
        v.push((Hot::Record, rect(self.width() / 2.0 - 28.0, y, 56.0, 56.0)));
        v.push((Hot::Setup, rect(self.width() - 72.0, y + 6.0, 44.0, 44.0)));
        v
    }

    /// What is known about an overlay, once its first picture is there.
    fn look(&self, s: &Setup, i: usize) -> Option<(&Look, Part)> {
        let o = s.over.get(i).filter(|o| o.on)?;
        let l = self.status.looks.get(i).filter(|l| l.file == o.file && l.size.0 > 0)?;
        Some((l, o.part(l.size)))
    }

    /// The place of an item in the video.
    pub fn frame(&self, s: &Setup, i: Item) -> Option<Part> {
        match i {
            Item::Camera => Some(s.cam.frame),
            Item::Screen => Some(s.screen.frame),
            Item::Over(i) => self.look(s, i).map(|l| l.1),
        }
    }
    /// The same on the preview, without what lies outside.
    fn on_preview(&self, p: Part) -> Rect {
        let (v, step) = (self.video(), self.step());
        let r = rect(v.x + p.x / step, v.y + p.y / step, p.w / step, p.h / step);
        let (x, y) = (r.x.max(v.x), r.y.max(v.y));
        rect(x, y, (r.right().min(v.right()) - x).max(0.0), (r.bottom().min(v.bottom()) - y).max(0.0))
    }
    /// The grips of the chosen item, corners first. Overlays keep their shape and only have corners.
    fn grips(&self, s: &Setup) -> Vec<((i8, i8), f32, f32)> {
        let Some((i, f)) = self.picked.filter(|_| self.editing).and_then(|i| Some((i, self.frame(s, i)?))) else { return vec![] };
        let r = self.on_preview(f);
        let mut all = vec![(-1, -1), (1, -1), (-1, 1), (1, 1)];
        if !matches!(i, Item::Over(_)) {
            all.extend([(0, -1), (0, 1)].iter().filter(|_| r.w > 54.0));
            all.extend([(-1, 0), (1, 0)].iter().filter(|_| r.h > 54.0));
        }
        all.into_iter().map(|(x, y)| ((x, y), r.x + r.w * (x + 1) as f32 / 2.0, r.y + r.h * (y + 1) as f32 / 2.0)).collect()
    }

    /// What lies below the mouse. An overlay only counts where something of it can be seen.
    pub fn at(&self, g: &Gfx, s: &Setup, x: f32, y: f32) -> Option<Hot> {
        let video = self.video();
        let step = self.step();
        let hot = self.spots(g).into_iter().find(|s| s.1.contains(x, y)).map(|s| s.0);
        if hot.is_some() {
            return hot;
        }
        if let Some((g, ..)) = self.grips(s).into_iter().find(|g| (g.1 - x).abs().max((g.2 - y).abs()) < 9.0) {
            return Some(Hot::Grip(g.0, g.1));
        }
        if !video.contains(x, y) {
            return None;
        }
        let (x, y) = ((x - video.x) * step, (y - video.y) * step);
        let hit = |i: &usize| {
            let Some((l, p)) = self.look(s, *i) else { return false };
            let (u, v) = ((x - p.x) / p.w * GRID as f32, (y - p.y) / p.h * GRID as f32);
            let inside = |v: f32| (0.0..GRID as f32).contains(&v);
            inside(u) && inside(v) && l.grid[v as usize] >> u as usize & 1 == 1
        };
        if let Some(i) = (0..s.over.len()).rev().find(hit).filter(|_| self.editing) {
            return Some(Hot::Item(Item::Over(i)));
        }
        let order = if camera_in_front(&s.cam, &s.screen) { [Item::Camera, Item::Screen] } else { [Item::Screen, Item::Camera] };
        let on = |i: &Item| self.frame(s, *i).is_some_and(|p| rect(p.x, p.y, p.w, p.h).contains(x, y));
        match order.into_iter().find(on)? {
            Item::Screen if !self.editing => Some(Hot::Area),
            i => Some(Hot::Item(i)),
        }
    }

    fn note_box(&self) -> Rect {
        let video = self.video();
        rect(video.x + 8.0, video.bottom() - 124.0, video.w - 16.0, 116.0)
    }

    /// Everything, or only the part that changes with every picture.
    pub fn draw(&self, g: &Gfx, s: &Setup, all: bool) {
        let video = self.video();
        let Some(c) = &self.pop.canvas else { return };
        let body = rect(0.0, 0.0, self.width(), self.height());
        if all {
            c.begin(0.0);
            c.panel(body, 26.0, body);
            self.draw_frame(g, c, s);
            self.draw_video(g, c, s);
        } else {
            c.begin_over(0.0);
            c.clip(video.inset(-7.0), || {
                c.panel(body, 26.0, body);
                self.draw_video(g, c, s);
            });
        }
        c.finish();
    }

    fn draw_video(&self, g: &Gfx, c: &Canvas, s: &Setup) {
        let video = self.video();
        match &self.picture {
            Some(b) => c.picture(b, video, 14.0, 1.0, false),
            None => c.fill(video, 14.0, rgba(0.05, 0.05, 0.07, 1.0)),
        }
        let say = |at: Item, icon: char, text: &str| {
            let r = self.on_preview(self.frame(s, at).unwrap_or_default());
            if at == Item::Camera && self.editing {
                c.fill(r, 0.0, white(0.07)); // there would be nothing to take hold of otherwise
            }
            let room = r.w - 24.0;
            let high = g.block_height(text, 12.5, 500, room.max(1.0));
            if room < 90.0 || r.h < high + 60.0 {
                return c.icon(g, icon, r, 20.0, white(0.75));
            }
            c.icon(g, icon, rect(r.x, r.y + r.h / 2.0 - 34.0, r.w, 30.0), 22.0, white(0.75));
            let wide = g.measure(text, 12.5, 500).min(room);
            c.block(g, text, rect(r.x + (r.w - wide) / 2.0, r.y + r.h / 2.0 + 4.0, wide + 2.0, high + 4.0), 12.5, 500, white(0.75));
        };
        if let Some(b) = &self.status.broken {
            return say(Item::Camera, '\u{E783}', &format!("{} {b}", t("The recorder could not start.")));
        }
        match self.status.camera {
            Seen::On(..) => {}
            Seen::Off if s.camera == NONE => say(Item::Camera, '\u{E722}', t("No camera chosen")),
            Seen::Off => say(Item::Camera, '\u{E722}', t("No camera found")),
            Seen::Starting => say(Item::Camera, '\u{E722}', t("Starting the camera …")),
            Seen::Gone => say(Item::Camera, '\u{E722}', t("The camera does not answer. Is another program using it?")),
        }
        if !self.chosen {
            say(Item::Screen, '\u{E7A8}', t("Click to choose an area"));
        }
        if self.editing {
            self.draw_arranging(g, c, s);
        }
        let text = match self.hot {
            _ if self.recording() || self.note.is_some() => None,
            _ if self.pulling => None,
            Some(Hot::Item(Item::Over(_))) => Some(t("Drag to move, scroll to resize").to_owned()),
            Some(Hot::Item(_)) if self.editing => Some(t("Wheel zooms, right button shifts, double-click shows all").to_owned()),
            Some(Hot::Item(_)) if matches!(self.status.camera, Seen::On(..)) => Some(t("Drag to move, scroll to zoom").to_owned()),
            _ => None,
        };
        if let Some(text) = text {
            let w = g.measure(&text, 11.5, 500) + 22.0;
            self.pill(g, c, &text, video.x + video.w / 2.0, video.y + 22.0, w);
        }
        self.draw_note(g, c);
    }

    fn pill(&self, g: &Gfx, c: &Canvas, text: &str, x: f32, y: f32, w: f32) {
        let r = rect(x - w / 2.0, y - 12.0, w, 24.0);
        c.fill(r, 12.0, rgba(0.0, 0.0, 0.0, 0.6));
        c.text(g, text, r, 11.5, 500, white(0.92), Align::Center);
    }

    /// Frames, grips and lines on top of the video. None of it is recorded.
    fn draw_arranging(&self, g: &Gfx, c: &Canvas, s: &Setup) {
        let (v, step) = (self.video(), self.step());
        let outline = |i: Item, width: f32| {
            if let Some(f) = self.frame(s, i) {
                let r = self.on_preview(f);
                c.stroke(r, 1.0, rgba(0.0, 0.0, 0.0, 0.45), width + 1.5);
                c.stroke(r, 1.0, c.accent, width);
            }
        };
        let hot = if let Some(Hot::Item(i)) = self.hot { Some(i) } else { self.mark.map(Item::Over) };
        if let Some(i) = hot.filter(|i| !self.pulling && Some(*i) != self.picked) {
            outline(i, 1.0);
        }
        let Some(i) = self.picked else { return };
        outline(i, 2.0);
        if let (true, Some(f)) = (self.pulling, self.frame(s, i)) {
            // How far it is from the edges of the video.
            let r = self.on_preview(f);
            let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            let gaps = [
                (f.x, rect(v.x, y, r.x - v.x, 1.0)),
                (W as f32 - f.x - f.w, rect(r.right(), y, v.right() - r.right(), 1.0)),
                (f.y, rect(x, v.y, 1.0, r.y - v.y)),
                (H as f32 - f.y - f.h, rect(x, r.bottom(), 1.0, v.bottom() - r.bottom())),
            ];
            let size = format!("{:.0} × {:.0}", f.w, f.h);
            let w = g.measure(&size, 11.5, 500) + 22.0;
            self.pill(g, c, &size, x.clamp(v.x + w / 2.0 + 4.0, v.right() - w / 2.0 - 4.0), r.y + 22.0, w);
            for (gap, line) in gaps.into_iter().filter(|g| g.0 >= 1.0) {
                c.fill(line, 0.0, white(0.6));
                let text = format!("{gap:.0} px");
                let w = g.measure(&text, 11.5, 500) + 16.0;
                if line.w.max(line.h) > if line.w > line.h { w + 8.0 } else { 34.0 } {
                    self.pill(g, c, &text, line.x + line.w / 2.0, line.y + line.h / 2.0, w);
                }
            }
        }
        if let Some(x) = self.guides.0 {
            c.fill(rect(v.x + x / step - 0.5, v.y, 1.0, v.h), 0.0, c.accent);
        }
        if let Some(y) = self.guides.1 {
            c.fill(rect(v.x, v.y + y / step - 0.5, v.w, 1.0), 0.0, c.accent);
        }
        for (k, x, y) in self.grips(s) {
            let r = if self.hot == Some(Hot::Grip(k.0, k.1)) { 6.0 } else { 4.5 };
            c.dot(x, y, r + 1.5, rgba(0.0, 0.0, 0.0, 0.5));
            c.dot(x, y, r, white(1.0));
            c.dot(x, y, r - 2.0, c.accent);
        }
    }

    fn draw_note(&self, g: &Gfx, c: &Canvas) {
        let Some(n) = &self.note else { return };
        let b = self.note_box();
        c.fill(b, 16.0, rgba(0.07, 0.07, 0.09, 0.94));
        let (title, about) = match n {
            Note::Saved(p) => (t("Your video is ready"), p.file_name().unwrap_or_default().to_string_lossy().into_owned()),
            Note::Failed(e) => (t("That did not work."), e.clone()),
        };
        c.text(g, title, rect(b.x + 14.0, b.y + 9.0, b.w - 50.0, 22.0), 14.0, 600, white(1.0), Align::Left);
        match n {
            Note::Saved(_) => c.text(g, &about, rect(b.x + 14.0, b.y + 33.0, b.w - 28.0, 20.0), 11.5, 400, white(0.65), Align::Left),
            Note::Failed(_) => c.block(g, &about, rect(b.x + 14.0, b.y + 34.0, b.w - 28.0, 76.0), 11.5, 400, white(0.75)),
        }
        for (hot, r) in self.spots(g) {
            let hover = self.hot == Some(hot);
            match hot {
                Hot::Hide => c.icon(g, '\u{E8BB}', r, 9.0, white(if hover { 1.0 } else { 0.6 })),
                Hot::Play => {
                    c.fill(r, 15.0, white(if hover { 0.85 } else { 0.97 }));
                    c.text(g, t("Play"), r, 13.0, 600, INK, Align::Center);
                }
                Hot::Folder => {
                    c.fill(r, 15.0, white(if hover { 0.24 } else { 0.14 }));
                    c.text(g, t("Open folder"), r, 13.0, 600, white(0.95), Align::Center);
                }
                _ => {}
            }
        }
    }

    fn draw_frame(&self, g: &Gfx, c: &Canvas, s: &Setup) {
        let video = self.video();
        // Above the picture: the time, or what the sound comes from.
        let line = rect(PAD + 4.0, 8.0, self.width() - 96.0, 28.0);
        if let Some(at) = self.started {
            let n = at.elapsed().as_secs();
            c.dot(line.x + 5.0, line.y + 14.0, 5.0, RED);
            let text = format!("{:02}:{:02}", n / 60, n % 60);
            c.text(g, &text, rect(line.x + 18.0, line.y, 90.0, 28.0), 15.0, 600, white(1.0), Align::Left);
            if self.status.skipped > 0 {
                let text = format!("−{}", self.status.skipped);
                c.text(g, &text, rect(line.x + 66.0, line.y, 106.0, 28.0), 12.0, 500, rgba(1.0, 0.7, 0.4, 1.0), Align::Right);
            }
        } else {
            let known = self.chosen && s.sound == Sound::Program && !self.program.is_empty();
            let text = if self.busy {
                t("Saving …")
            } else if known {
                &self.program
            } else {
                t("Recorder")
            };
            c.text(g, text, line, 14.0, 600, white(0.95), Align::Left);
        }

        // Below: how loud the voice and the program are.
        let y = video.bottom() + 8.0;
        let half = (video.w - 12.0) / 2.0;
        let on = [s.mic != NONE && !self.status.mic_failed, s.sound != Sound::Off];
        let tip = self.tip(s);
        if let Some(tip) = &tip {
            c.text(g, tip, rect(video.x, y - 2.0, video.w, 20.0), 12.5, 500, white(0.85), Align::Center);
        }
        for i in 0..if tip.is_some() { 0 } else { 2 } {
            let x = video.x + i as f32 * (half + 12.0);
            let icon = [['\u{F781}', '\u{E720}'], ['\u{E74F}', '\u{E767}']][i][on[i] as usize];
            c.icon(g, icon, rect(x, y, 16.0, 16.0), 12.0, white(if on[i] { 0.85 } else { 0.4 }));
            let bar = rect(x + 22.0, y + 6.0, half - 22.0, 4.0);
            c.fill(bar, 2.0, white(0.16));
            // Loudness is heard in steps of tenfold, so it is drawn that way too.
            let v = if on[i] { 1.0 + self.levels[i].max(1e-4).log10() * 20.0 / 54.0 } else { 0.0 };
            if v > 0.02 {
                let loud = self.levels[i] > 0.9;
                c.fill(rect(bar.x, bar.y, (bar.w * v.min(1.0)).max(4.0), 4.0), 2.0, if loud { RED } else { white(0.95) });
            }
        }

        for (hot, r) in self.spots(g) {
            let hover = self.hot == Some(hot);
            match hot {
                Hot::Close => {
                    if hover {
                        c.fill(r, 15.0, white(0.14));
                    }
                    c.icon(g, '\u{E8BB}', r, 10.0, white(0.85));
                }
                Hot::Arrange => {
                    if hover {
                        c.fill(r, 15.0, white(0.14));
                    }
                    c.icon(g, if self.editing { '\u{E73F}' } else { '\u{E740}' }, r, 11.5, white(0.85));
                }
                Hot::Area | Hot::Setup => {
                    let a = if self.recording() && hot == Hot::Setup { 0.35 } else { 0.92 };
                    c.fill(r, 22.0, white(if hover { 0.2 } else { 0.11 }));
                    c.icon(g, if hot == Hot::Area { '\u{E7A8}' } else { '\u{E713}' }, r, 17.0, white(a));
                }
                Hot::Record => {
                    let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                    c.ellipse(r.inset(1.5), white(if hover { 1.0 } else { 0.9 }), Some(3.0));
                    if self.busy {
                        c.dot(x, y, 21.0, white(0.25));
                    } else if self.recording() {
                        c.fill(rect(x - 11.0, y - 11.0, 22.0, 22.0), 5.0, RED);
                    } else {
                        c.dot(x, y, 21.0, RED);
                    }
                }
                _ => {}
            }
        }
    }

    /// What the mouse is pointing at, in words.
    fn tip(&self, s: &Setup) -> Option<String> {
        Some(match self.hot? {
            Hot::Area => format!("{}  {}", t("Choose an area"), key_name(&s.pick_key)),
            Hot::Record if self.taken => format!("{} {}", key_name(&s.record_key), t("belongs to another program")),
            Hot::Record => format!("{}  {}", if self.recording() { t("Stop") } else { t("Record") }, key_name(&s.record_key)),
            Hot::Setup => t("Set up").to_owned(),
            Hot::Arrange if self.editing => t("Smaller preview").to_owned(),
            Hot::Arrange => t("Arrange camera and screen").to_owned(),
            _ => return None,
        })
    }
}
