//! The preview next to the action: what is being recorded, and the few buttons that go with it.

use crate::engine::Image;
use crate::rec::camera::Seen;
use crate::rec::gpu::{Part, W};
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
/// Where the video is, in its own shape.
pub const VIDEO: Rect = rect(PAD, 42.0, WIDTH - 2.0 * PAD, (WIDTH - 2.0 * PAD) * 16.0 / 9.0);
/// Pixels of the video for each step on the preview.
pub const STEP: f32 = W as f32 / VIDEO.w;
pub const RED: Color = rgba(1.0, 0.23, 0.25, 1.0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hot {
    Close,
    Area,
    Record,
    Setup,
    /// The camera picture: pulling moves it, the wheel zooms.
    Camera,
    /// An overlay, which can be moved and resized while the setup is open.
    Over(usize),
    Folder,
    Play,
    Hide,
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
    /// The setup is open.
    pub editing: bool,
    /// The overlay the setup is pointing at.
    pub mark: Option<usize>,
    /// Lines on which an overlay has just snapped, in pixels of the video.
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
            mark: None,
            guides: (None, None),
        }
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

    pub fn spots(&self, g: &Gfx, s: &Setup) -> Vec<(Hot, Rect)> {
        let mut v = vec![(Hot::Close, rect(WIDTH - 40.0, 7.0, 30.0, 30.0))];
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
        let y = HEIGHT - 66.0;
        v.push((Hot::Area, rect(28.0, y + 6.0, 44.0, 44.0)));
        v.push((Hot::Record, rect(WIDTH / 2.0 - 28.0, y, 56.0, 56.0)));
        v.push((Hot::Setup, rect(WIDTH - 72.0, y + 6.0, 44.0, 44.0)));
        let split = s.split() as f32 / STEP;
        v.push((Hot::Camera, rect(VIDEO.x, VIDEO.y, VIDEO.w, split)));
        v.push((Hot::Area, rect(VIDEO.x, VIDEO.y + split, VIDEO.w, VIDEO.h - split)));
        v
    }

    /// What is known about an overlay, once its first picture is there.
    fn look(&self, s: &Setup, i: usize) -> Option<(&Look, Part)> {
        let o = s.over.get(i).filter(|o| o.on)?;
        let l = self.status.looks.get(i).filter(|l| l.file == o.file && l.size.0 > 0)?;
        Some((l, o.part(l.size)))
    }

    /// What lies below the mouse. An overlay only counts where something of it can be seen.
    pub fn at(&self, g: &Gfx, s: &Setup, x: f32, y: f32) -> Option<Hot> {
        let hot = self.spots(g, s).into_iter().find(|s| s.1.contains(x, y)).map(|s| s.0);
        if !self.editing || !VIDEO.contains(x, y) || !matches!(hot, None | Some(Hot::Camera | Hot::Area)) {
            return hot;
        }
        let (x, y) = ((x - VIDEO.x) * STEP, (y - VIDEO.y) * STEP);
        let hit = |i: &usize| {
            let Some((l, p)) = self.look(s, *i) else { return false };
            let (u, v) = ((x - p.x) / p.w * GRID as f32, (y - p.y) / p.h * GRID as f32);
            let inside = |v: f32| (0.0..GRID as f32).contains(&v);
            inside(u) && inside(v) && l.grid[v as usize] >> u as usize & 1 == 1
        };
        (0..s.over.len()).rev().find(hit).map(Hot::Over).or(hot)
    }

    fn note_box(&self) -> Rect {
        rect(VIDEO.x + 8.0, VIDEO.bottom() - 124.0, VIDEO.w - 16.0, 116.0)
    }

    /// Everything, or only the part that changes with every picture.
    pub fn draw(&self, g: &Gfx, s: &Setup, all: bool) {
        let Some(c) = &self.pop.canvas else { return };
        let body = rect(0.0, 0.0, WIDTH, HEIGHT);
        if all {
            c.begin(0.0);
            c.panel(body, 26.0, body);
            self.draw_frame(g, c, s);
            self.draw_video(g, c, s);
        } else {
            c.begin_over(0.0);
            c.clip(VIDEO, || {
                c.panel(body, 26.0, body);
                self.draw_video(g, c, s);
            });
        }
        c.finish();
    }

    fn draw_video(&self, g: &Gfx, c: &Canvas, s: &Setup) {
        match &self.picture {
            Some(b) => c.picture(b, VIDEO, 14.0, 1.0, false),
            None => c.fill(VIDEO, 14.0, rgba(0.05, 0.05, 0.07, 1.0)),
        }
        let split = s.split() as f32 / STEP;
        let say = |y: f32, h: f32, icon: char, text: &str| {
            c.icon(g, icon, rect(VIDEO.x, y + h / 2.0 - 34.0, VIDEO.w, 30.0), 22.0, white(0.75));
            let high = g.block_height(text, 12.5, 500, VIDEO.w - 48.0);
            let wide = g.measure(text, 12.5, 500).min(VIDEO.w - 48.0);
            c.block(g, text, rect(VIDEO.x + (VIDEO.w - wide) / 2.0, y + h / 2.0 + 4.0, wide + 2.0, high + 4.0), 12.5, 500, white(0.75));
        };
        if let Some(b) = &self.status.broken {
            return say(VIDEO.y, split, '\u{E783}', &format!("{} {b}", t("The recorder could not start.")));
        }
        match self.status.camera {
            Seen::On(..) => {}
            Seen::Off if s.camera == NONE => say(VIDEO.y, split, '\u{E722}', t("No camera chosen")),
            Seen::Off => say(VIDEO.y, split, '\u{E722}', t("No camera found")),
            Seen::Starting => say(VIDEO.y, split, '\u{E722}', t("Starting the camera …")),
            Seen::Gone => say(VIDEO.y, split, '\u{E722}', t("The camera does not answer. Is another program using it?")),
        }
        if !self.chosen {
            say(VIDEO.y + split, VIDEO.h - split, '\u{E7A8}', t("Click to choose an area"));
        }
        let over = if let Some(Hot::Over(i)) = self.hot { Some(i) } else { self.mark };
        if let Some((_, p)) = over.and_then(|i| self.look(s, i)) {
            let r = rect(VIDEO.x + p.x / STEP, VIDEO.y + p.y / STEP, p.w / STEP, p.h / STEP);
            // A frame around everything would lie outside of what can be seen.
            let (x, y) = (r.x.max(VIDEO.x + 1.0), r.y.max(VIDEO.y + 1.0));
            let r = rect(x, y, r.right().min(VIDEO.right() - 1.0) - x, r.bottom().min(VIDEO.bottom() - 1.0) - y);
            c.stroke(r.inset(-1.0), 3.0, rgba(0.0, 0.0, 0.0, 0.5), 1.0);
            c.stroke(r, 2.0, c.accent, 1.5);
        }
        if let Some(x) = self.guides.0 {
            c.fill(rect(VIDEO.x + x / STEP - 0.5, VIDEO.y, 1.0, VIDEO.h), 0.0, c.accent);
        }
        if let Some(y) = self.guides.1 {
            c.fill(rect(VIDEO.x, VIDEO.y + y / STEP - 0.5, VIDEO.w, 1.0), 0.0, c.accent);
        }
        let camera = self.hot == Some(Hot::Camera) && matches!(self.status.camera, Seen::On(..));
        let over = matches!(self.hot, Some(Hot::Over(_)));
        if (camera || over) && !self.recording() && self.note.is_none() {
            let text = if over { t("Drag to move, scroll to resize") } else { t("Drag to move, scroll to zoom") };
            let w = g.measure(text, 11.5, 500) + 22.0;
            let r = rect(VIDEO.x + (VIDEO.w - w) / 2.0, VIDEO.y + 10.0, w, 24.0);
            c.fill(r, 12.0, rgba(0.0, 0.0, 0.0, 0.55));
            c.text(g, text, r, 11.5, 500, white(0.92), Align::Center);
        }
        self.draw_note(g, c, s);
    }

    fn draw_note(&self, g: &Gfx, c: &Canvas, s: &Setup) {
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
        for (hot, r) in self.spots(g, s) {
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
        // Above the picture: the time, or what the sound comes from.
        let line = rect(PAD + 4.0, 8.0, WIDTH - 70.0, 28.0);
        if let Some(at) = self.started {
            let n = at.elapsed().as_secs();
            c.dot(line.x + 5.0, line.y + 14.0, 5.0, RED);
            let text = format!("{:02}:{:02}", n / 60, n % 60);
            c.text(g, &text, rect(line.x + 18.0, line.y, 90.0, 28.0), 15.0, 600, white(1.0), Align::Left);
            if self.status.skipped > 0 {
                let text = format!("−{}", self.status.skipped);
                c.text(g, &text, rect(line.x + 70.0, line.y, 110.0, 28.0), 12.0, 500, rgba(1.0, 0.7, 0.4, 1.0), Align::Right);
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
        let y = VIDEO.bottom() + 8.0;
        let half = (VIDEO.w - 12.0) / 2.0;
        let on = [s.mic != NONE && !self.status.mic_failed, s.sound != Sound::Off];
        let tip = self.tip(s);
        if let Some(tip) = &tip {
            c.text(g, tip, rect(VIDEO.x, y - 2.0, VIDEO.w, 20.0), 12.5, 500, white(0.85), Align::Center);
        }
        for i in 0..if tip.is_some() { 0 } else { 2 } {
            let x = VIDEO.x + i as f32 * (half + 12.0);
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

        for (hot, r) in self.spots(g, s) {
            let hover = self.hot == Some(hot);
            match hot {
                Hot::Close => {
                    if hover {
                        c.fill(r, 15.0, white(0.14));
                    }
                    c.icon(g, '\u{E8BB}', r, 10.0, white(0.85));
                }
                Hot::Area | Hot::Setup if r.w < 50.0 => {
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
            _ => return None,
        })
    }
}
