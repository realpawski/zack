//! Everything that is set up once: devices, sound, shape, quality, folder and shortcuts.

use crate::config::{any_key, any_key_name};
use crate::engine::Image;
use crate::rec::arrange::LAYOUTS;
use crate::rec::camera::{self, Seen};
use crate::rec::gpu::W;
use crate::rec::layer::{Why, ffmpeg};
use crate::rec::session::Status;
use crate::rec::setup::{MOST, NONE, Setup, Sound};
use crate::text::t;
use crate::ui::gfx::*;
use crate::ui::pop::Pop;
use crate::ui::{hotkey_is_free, key_name, keys_down};

pub const WIDTH: f32 = 600.0;
pub const HEIGHT: f32 = 942.0;
const PAD: f32 = 26.0;
const ROW: f32 = 46.0;

const CAMERA: f32 = 104.0;
const OVER: f32 = 246.0;
const SOUND: f32 = 352.0;
const VIDEO: f32 = 534.0;
const KEYS: f32 = 766.0;
/// The small pictures of the overlays. Eight of them and the button fill a row.
const TILE: f32 = 52.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hot {
    Close,
    Camera,
    Mirror,
    Remove(usize),
    /// Shows or hides an overlay.
    Over(usize),
    Add,
    Mic,
    Sound(usize),
    /// Volume of the microphone and of the program.
    Gain(usize),
    Layout(usize),
    Fps(usize),
    Fine(usize),
    Ask,
    Folder,
    Key(usize),
    Done,
}

/// What the window asks of the program.
#[derive(PartialEq, Debug)]
pub enum Wish {
    Nothing,
    Paint,
    /// The setup has changed.
    Changed,
    /// Shortcuts pause while a new one is pressed.
    Listen(bool),
    /// A list of devices below the field: the cameras, or else the microphones.
    Devices(bool),
    /// Choose files that lie on top of the video.
    Add,
    Folder,
    /// Moves what is chosen in the preview, in pixels of the video.
    Nudge(f32, f32),
    Close,
}

pub struct Form {
    pub pop: Pop,
    hot: Option<Hot>,
    /// The slider that is being moved.
    drag: Option<usize>,
    pub listening: Option<usize>,
    pub taken: Option<usize>,
    pub cameras: Vec<camera::Device>,
    pub mics: Vec<camera::Device>,
    pub status: Status,
    pub levels: [f32; 2],
    /// A small picture of every overlay file, or why there is none.
    pub thumbs: Vec<(String, Result<Image, Why>)>,
    /// The last file that could not be added.
    pub problem: Option<String>,
}

pub fn why(w: Why) -> &'static str {
    match w {
        Why::Missing => t("File not found"),
        Why::Unknown if ffmpeg().is_none() => t("ffmpeg is needed for this kind of file"),
        Why::Unknown => t("This file cannot be read"),
    }
}

const SOUNDS: [Sound; 3] = [Sound::Program, Sound::Pc, Sound::Off];
/// Full scale of the volume sliders.
const LOUDEST: f32 = 2.0;

impl Form {
    pub fn new(pop: Pop) -> Form {
        Form {
            pop,
            hot: None,
            drag: None,
            listening: None,
            taken: None,
            cameras: vec![],
            mics: vec![],
            status: Status::default(),
            levels: [0.0; 2],
            thumbs: vec![],
            problem: None,
        }
    }

    pub fn opened(&mut self) {
        (self.hot, self.drag, self.listening, self.problem) = (None, None, None, None);
        self.thumbs.retain(|t| t.1.is_ok()); // perhaps the others can be read now
        self.cameras = camera::list();
        self.mics = crate::sys::audio::microphones();
    }

    /// The overlay the mouse is pointing at.
    pub fn over(&self) -> Option<usize> {
        if let Some(Hot::Over(i) | Hot::Remove(i)) = self.hot { Some(i) } else { None }
    }

    fn camera_name(&self, s: &Setup) -> String {
        match s.camera.as_str() {
            NONE => t("No camera").into(),
            "" => self.cameras.first().map_or(t("No camera found").into(), |d| d.name.clone()),
            id => self.cameras.iter().find(|d| d.id == id).map_or(t("Not plugged in").into(), |d| d.name.clone()),
        }
    }
    fn mic_name(&self, s: &Setup) -> String {
        match s.mic.as_str() {
            NONE => t("No microphone").into(),
            "" => t("The one Windows uses").into(),
            id => self.mics.iter().find(|d| d.id == id).map_or(t("Not plugged in").into(), |d| d.name.clone()),
        }
    }
    fn key_label(&self, s: &Setup, i: usize) -> String {
        if self.listening == Some(i) {
            return t("Press keys …").to_owned();
        }
        key_name(if i == 0 { &s.pick_key } else { &s.record_key })
    }

    pub fn spots(&self, g: &Gfx, s: &Setup) -> Vec<(Hot, Rect)> {
        let right = WIDTH - PAD;
        let mut v = vec![(Hot::Close, rect(right - 34.0, 20.0, 36.0, 36.0))];
        let chips = |y: f32, labels: &[&str], hot: &dyn Fn(usize) -> Hot, v: &mut Vec<_>| {
            let widths: Vec<f32> = labels.iter().map(|l| g.measure(l, 13.5, 600) + 26.0).collect();
            let mut x = right - widths.iter().sum::<f32>() - 4.0 * (labels.len() - 1) as f32;
            for (i, w) in widths.iter().enumerate() {
                v.push((hot(i), rect(x, y + 7.0, *w, 32.0)));
                x += w + 4.0;
            }
        };
        let field = |y: f32| rect(right - 320.0, y + 6.0, 320.0, 34.0);
        v.push((Hot::Camera, field(CAMERA)));
        v.push((Hot::Mirror, rect(right - 50.0, CAMERA + ROW + 9.0, 50.0, 28.0)));
        for i in 0..s.over.len() {
            let r = rect(PAD + i as f32 * (TILE + 10.0), OVER, TILE, TILE);
            v.push((Hot::Remove(i), rect(r.right() - 15.0, r.y - 7.0, 22.0, 22.0)));
            v.push((Hot::Over(i), r));
        }
        if s.over.len() < MOST {
            v.push((Hot::Add, rect(PAD + s.over.len() as f32 * (TILE + 10.0), OVER, TILE, TILE)));
        }
        v.push((Hot::Mic, field(SOUND)));
        chips(SOUND + ROW, &[t("The program"), t("Whole PC"), t("Off")], &Hot::Sound, &mut v);
        let half = (WIDTH - 2.0 * PAD - 16.0) / 2.0;
        for i in 0..2 {
            v.push((Hot::Gain(i), rect(PAD + i as f32 * (half + 16.0), SOUND + 2.0 * ROW + 2.0, half, 36.0)));
        }
        for i in 0..LAYOUTS.len() {
            v.push((Hot::Layout(i), rect(right - (LAYOUTS.len() - i) as f32 * 48.0 + 6.0, VIDEO + 2.0, 42.0, 42.0)));
        }
        chips(VIDEO + ROW, &["30", "60"], &Hot::Fps, &mut v);
        chips(VIDEO + 2.0 * ROW, &[t("Smaller file"), t("Best")], &Hot::Fine, &mut v);
        let w = g.measure(t("Ask every time"), 13.5, 600) + 26.0;
        let f = (g.measure(&folder_name(s), 13.5, 600) + 52.0).clamp(90.0, 250.0);
        v.push((Hot::Folder, rect(right - f, VIDEO + 3.0 * ROW + 7.0, f, 32.0)));
        v.push((Hot::Ask, rect(right - f - 4.0 - w, VIDEO + 3.0 * ROW + 7.0, w, 32.0)));
        for i in 0..2 {
            let w = (g.measure(&self.key_label(s, i), 14.0, 600) + 32.0).max(120.0);
            v.push((Hot::Key(i), rect(right - w, KEYS + ROW * i as f32 + 6.0, w, 34.0)));
        }
        let w = (g.measure(t("Done"), 15.0, 600) + 56.0).max(130.0);
        v.push((Hot::Done, rect(right - w, HEIGHT - 66.0, w, 42.0)));
        v
    }

    pub fn place_of(&self, g: &Gfx, s: &Setup, hot: Hot) -> Rect {
        self.spots(g, s).into_iter().find(|x| x.0 == hot).map(|x| x.1).unwrap_or_default()
    }
    pub fn draggable(x: f32, y: f32) -> bool {
        y < 66.0 && x < WIDTH - 70.0
    }

    fn slide(&self, g: &Gfx, s: &mut Setup, i: usize, x: f32) -> Wish {
        let r = self.place_of(g, s, Hot::Gain(i));
        let mut v = ((x - r.x - 42.0) / (r.w - 60.0)).clamp(0.0, 1.0) * LOUDEST;
        if (v - 1.0).abs() < 0.06 {
            v = 1.0; // as it comes
        }
        *(if i == 0 { &mut s.mic_gain } else { &mut s.sound_gain }) = v;
        Wish::Changed
    }

    pub fn on_move(&mut self, g: &Gfx, s: &mut Setup, x: f32, y: f32) -> Wish {
        if let Some(i) = self.drag {
            return self.slide(g, s, i, x);
        }
        let hot = self.spots(g, s).into_iter().find(|s| s.1.contains(x, y)).map(|s| s.0);
        if std::mem::replace(&mut self.hot, hot) == hot { Wish::Nothing } else { Wish::Paint }
    }
    pub fn on_release(&mut self) {
        self.drag = None;
    }

    pub fn on_click(&mut self, g: &Gfx, s: &mut Setup, x: f32, y: f32) -> Wish {
        let was_listening = self.listening.take().is_some();
        let Some((hot, _)) = self.spots(g, s).into_iter().find(|s| s.1.contains(x, y)) else {
            return if was_listening { Wish::Listen(false) } else { Wish::Nothing };
        };
        match hot {
            Hot::Close | Hot::Done => return Wish::Close,
            Hot::Camera => return Wish::Devices(true),
            Hot::Mic => return Wish::Devices(false),
            Hot::Mirror => s.mirror = !s.mirror,
            Hot::Remove(i) => {
                s.over.remove(i);
                self.hot = None;
            }
            Hot::Over(i) => s.over[i].on = !s.over[i].on,
            Hot::Add => {
                self.problem = None;
                return Wish::Add;
            }
            Hot::Sound(i) => s.sound = SOUNDS[i],
            Hot::Gain(i) => {
                self.drag = Some(i);
                return self.slide(g, s, i, x);
            }
            Hot::Layout(i) => s.set_layout(i),
            Hot::Fps(i) => s.fps = [30, 60][i],
            Hot::Fine(i) => s.fine = i == 1,
            Hot::Ask => s.folder.clear(),
            Hot::Folder => return Wish::Folder,
            Hot::Key(i) => {
                (self.listening, self.taken) = (Some(i), None);
                return Wish::Listen(true);
            }
        }
        Wish::Changed
    }

    pub fn on_key(&mut self, s: &mut Setup, vk: u32) -> Wish {
        let Some(i) = self.listening else {
            let far = if crate::ui::held(0x10) { 10.0 } else { 1.0 };
            return match vk {
                0x1B => Wish::Close,
                0x25 => Wish::Nudge(-far, 0.0),
                0x26 => Wish::Nudge(0.0, -far),
                0x27 => Wish::Nudge(far, 0.0),
                0x28 => Wish::Nudge(0.0, far),
                _ => Wish::Nothing,
            };
        };
        if vk == 0x1B {
            self.listening = None;
            return Wish::Listen(false);
        }
        if matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5) {
            return Wish::Nothing;
        }
        // The key for the area works all the time, so it must not be one that other programs need.
        let Some(name) = any_key_name(keys_down(), vk).filter(|n| i == 1 || crate::config::hotkey(n).is_some()) else {
            return Wish::Nothing;
        };
        let other = if i == 0 { &s.record_key } else { &s.pick_key };
        let zack = crate::config::load().unwrap_or_default(); // which has let go of its shortcuts for now
        if [other, &zack.search_hotkey, &zack.panel_hotkey].iter().any(|k| any_key(k) == any_key(&name)) || !hotkey_is_free(&name) {
            self.taken = Some(i);
            return Wish::Paint;
        }
        (self.listening, self.taken) = (None, None);
        *(if i == 0 { &mut s.pick_key } else { &mut s.record_key }) = name;
        Wish::Listen(false)
    }

    pub fn draw(&self, g: &Gfx, s: &Setup) {
        let Some(c) = &self.pop.canvas else { return };
        let all = rect(0.0, 0.0, WIDTH, HEIGHT);
        c.begin(0.0);
        c.panel(all, 30.0, all);
        c.text(g, t("Set up the recorder"), rect(PAD, 18.0, 460.0, 40.0), 23.0, 600, white(1.0), Align::Left);
        let label = |y: f32, name: &str, about: &str| {
            let at = if about.is_empty() { y + 11.0 } else { y + 3.0 };
            c.text(g, name, rect(PAD, at, 320.0, 23.0), 15.0, 500, white(0.95), Align::Left);
            if !about.is_empty() {
                c.text(g, about, rect(PAD, y + 25.0, 330.0, 18.0), 12.5, 400, white(0.55), Align::Left);
            }
        };
        let head = |y: f32, name: &str| {
            c.fill(rect(PAD, y - 38.0, WIDTH - 2.0 * PAD, 1.0), 0.0, white(0.10));
            c.text(g, name, rect(PAD, y - 28.0, 300.0, 20.0), 12.5, 600, c.accent, Align::Left);
        };
        head(CAMERA, t("Camera"));
        let mode = match self.status.camera {
            Seen::On(w, h, fps) => format!("{w} × {h}, {fps} {}", t("pictures per second")),
            Seen::Gone => t("Does not answer").to_owned(),
            _ => String::new(),
        };
        label(CAMERA, t("Device"), &mode);
        label(CAMERA + ROW, t("Mirror it"), t("Like in a mirror. Writing is then the wrong way round."));
        head(OVER, t("Overlays"));
        let (say, color) = self.about_over(s);
        c.text(g, &say, rect(PAD + 120.0, OVER - 28.0, WIDTH - 2.0 * PAD - 120.0, 20.0), 12.5, 400, color, Align::Right);
        if s.over.is_empty() {
            let text = t("Lay pictures, GIFs or videos on top, also see-through ones. You can drop files here too.");
            c.block(g, text, rect(PAD + TILE + 16.0, OVER + 9.0, 440.0, 36.0), 12.5, 400, white(0.55));
        }
        head(SOUND, t("Sound"));
        label(SOUND, t("Microphone"), if self.status.mic_failed { t("Windows does not let Zack use it") } else { "" });
        label(SOUND + ROW, t("From the screen"), "");
        head(VIDEO, t("Video"));
        let names = [t("Large camera"), t("Half and half"), t("Large screen"), t("Small camera")];
        let layout = if let Some(Hot::Layout(i)) = self.hot { Some(i) } else { s.layout() };
        label(VIDEO, t("Layout"), layout.map_or(t("Arranged by you"), |i| names[i]));
        label(VIDEO + ROW, t("Pictures per second"), "");
        label(VIDEO + 2.0 * ROW, t("Quality"), &format!("1080 × 1920, {} Mbit/s", s.bits() / 1_000_000));
        label(VIDEO + 3.0 * ROW, t("Save to"), "");
        head(KEYS, t("Shortcuts"));
        let warn = t("Already in use. Try another one.");
        label(KEYS, t("Choose an area"), if self.taken == Some(0) { warn } else { "" });
        let about = if self.taken == Some(1) { warn } else { t("Only while the recorder is open.") };
        label(KEYS + ROW, t("Start and stop"), about);

        for (hot, r) in self.spots(g, s) {
            let hover = self.hot == Some(hot);
            let chip = |on: bool, text: &str| {
                c.fill(r, 17.0, if on { white(0.96) } else { white(if hover { 0.17 } else { 0.09 }) });
                c.text(g, text, r.inset(6.0), 13.5, 600, if on { INK } else { white(0.85) }, Align::Center);
            };
            let field = |text: &str| {
                c.fill(r, 17.0, white(if hover { 0.17 } else { 0.10 }));
                c.text(g, text, rect(r.x + 16.0, r.y, r.w - 50.0, r.h), 13.5, 600, white(0.95), Align::Left);
                c.icon(g, '\u{E70D}', rect(r.right() - 36.0, r.y, 26.0, r.h), 10.0, white(0.7));
            };
            match hot {
                Hot::Close => {
                    if hover {
                        c.fill(r, 18.0, white(0.14));
                    }
                    c.icon(g, '\u{E8BB}', r, 11.0, white(0.85));
                }
                Hot::Camera => field(&self.camera_name(s)),
                Hot::Mic => field(&self.mic_name(s)),
                Hot::Mirror => {
                    c.fill(r, 14.0, if s.mirror { c.accent } else { white(if hover { 0.24 } else { 0.16 }) });
                    c.dot(if s.mirror { r.right() - 14.0 } else { r.x + 14.0 }, r.y + 14.0, 10.5, if s.mirror { INK } else { white(0.95) });
                }
                Hot::Over(i) => self.draw_tile(g, c, s, i, r),
                Hot::Remove(i) => {
                    if self.over() == Some(i) {
                        c.dot(r.x + 11.0, r.y + 11.0, 9.5, if hover { super::live::RED } else { rgba(0.1, 0.1, 0.12, 0.95) });
                        c.icon(g, '\u{E8BB}', r, 7.5, white(0.95));
                    }
                }
                Hot::Add => {
                    c.fill(r, 14.0, white(if hover { 0.17 } else { 0.09 }));
                    c.icon(g, '\u{E710}', r, 17.0, white(0.9));
                }
                Hot::Sound(i) => chip(SOUNDS[i] == s.sound, [t("The program"), t("Whole PC"), t("Off")][i]),
                Hot::Gain(i) => self.draw_gain(g, c, s, i, r),
                Hot::Layout(i) => {
                    let on = s.layout() == Some(i);
                    c.fill(r, 12.0, if on { white(0.96) } else { white(if hover { 0.17 } else { 0.09 }) });
                    let (w, h) = (18.0, 32.0);
                    let (x, y) = (r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0);
                    let [cam, screen] = LAYOUTS[i].map(|p| {
                        let k = w / W as f32;
                        rect(x + p.x * k, y + p.y * k, p.w * k, p.h * k).inset(0.75)
                    });
                    c.fill(screen, 2.0, if on { rgba(0.07, 0.07, 0.09, 0.3) } else { white(0.35) });
                    c.fill(cam, 2.0, if on { INK } else { c.accent });
                }
                Hot::Fps(i) => chip([30, 60][i] == s.fps, ["30", "60"][i]),
                Hot::Fine(i) => chip((i == 1) == s.fine, [t("Smaller file"), t("Best")][i]),
                Hot::Ask => chip(s.folder.is_empty(), t("Ask every time")),
                Hot::Folder => chip(!s.folder.is_empty(), &folder_name(s)),
                Hot::Key(i) => {
                    let on = self.listening == Some(i);
                    c.fill(r, 17.0, white(if on || hover { 0.17 } else { 0.10 }));
                    if on || self.taken == Some(i) {
                        c.stroke(r.inset(0.5), 16.5, if on { c.accent } else { rgba(1.0, 0.45, 0.45, 1.0) }, 1.5);
                    }
                    c.text(g, &self.key_label(s, i), r, 14.0, 600, white(0.95), Align::Center);
                }
                Hot::Done => {
                    c.fill(r, 21.0, white(if hover { 0.85 } else { 0.97 }));
                    c.text(g, t("Done"), r, 15.0, 600, INK, Align::Center);
                }
            }
        }
        let r = rect(PAD, HEIGHT - 64.0, 360.0, 38.0);
        c.block(
            g,
            t("Arrange camera, screen and overlays in the preview: drag to move, pull the dots to resize."),
            r,
            12.5,
            400,
            white(0.55),
        );
        c.finish();
    }

    /// One line about the overlays: what went wrong, which file this is, or what to do with them.
    fn about_over(&self, s: &Setup) -> (String, Color) {
        let bad = rgba(1.0, 0.55, 0.5, 1.0);
        if let Some(o) = self.over().and_then(|i| s.over.get(i)) {
            let name = file_name(&o.file);
            return match self.thumbs.iter().find(|t| t.0 == o.file) {
                Some((_, Err(w))) => (format!("{}: {name}", why(*w)), bad),
                _ => (name, white(0.85)),
            };
        }
        match &self.problem {
            Some(p) => (p.clone(), bad),
            None if s.over.is_empty() => (String::new(), bad),
            None => (t("Drag them in the preview, scroll to resize, click here to hide").to_owned(), white(0.55)),
        }
    }

    fn draw_tile(&self, g: &Gfx, c: &Canvas, s: &Setup, i: usize, r: Rect) {
        let o = &s.over[i];
        let hover = self.over() == Some(i);
        c.fill(r, 14.0, white(if hover { 0.2 } else { 0.11 }));
        match self.thumbs.iter().find(|t| t.0 == o.file).map(|t| &t.1) {
            Some(Ok(p)) => {
                if let Some(b) = c.upload(p.width, p.height, &p.pixels) {
                    let k = (r.w - 10.0) / p.width.max(p.height) as f32;
                    let (w, h) = (p.width as f32 * k, p.height as f32 * k);
                    let to = rect(r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0, w, h);
                    c.picture(&b, to, 5.0, if o.on { 1.0 } else { 0.25 }, false);
                }
            }
            Some(Err(_)) => c.icon(g, '\u{E7BA}', r, 17.0, rgba(1.0, 0.7, 0.4, 1.0)),
            None => c.icon(g, '\u{E8B9}', r, 17.0, white(0.4)),
        }
        if o.on {
            c.stroke(r.inset(0.75), 13.5, c.accent, 1.5);
        } else {
            c.icon(g, '\u{ED1A}', r, 17.0, white(0.9));
        }
    }

    /// A volume slider that also shows how loud it is right now.
    fn draw_gain(&self, g: &Gfx, c: &Canvas, s: &Setup, i: usize, r: Rect) {
        let on = [s.mic != NONE, s.sound != Sound::Off][i];
        let a = if on { 1.0 } else { 0.35 };
        let v = [s.mic_gain, s.sound_gain][i] / LOUDEST;
        c.fill(r, 18.0, white(0.09));
        c.icon(g, ['\u{E720}', '\u{E767}'][i], rect(r.x + 8.0, r.y, 28.0, r.h), 14.0, white(0.9 * a));
        let bar = rect(r.x + 42.0, r.y + 11.0, r.w - 60.0, 4.0);
        c.fill(bar, 2.0, white(0.17 * a));
        c.fill(rect(bar.x, bar.y, (bar.w * v).max(4.0), 4.0), 2.0, white(0.95 * a));
        let meter = rect(bar.x, r.y + 25.0, bar.w, 3.0);
        c.fill(meter, 1.5, white(0.10 * a));
        let loud = (1.0 + self.levels[i].max(1e-4).log10() * 20.0 / 54.0).clamp(0.0, 1.0);
        if on && loud > 0.02 {
            let color = if self.levels[i] > 0.9 { super::live::RED } else { c.accent };
            c.fill(rect(meter.x, meter.y, (meter.w * loud).max(3.0), 3.0), 1.5, color);
        }
        c.dot(bar.x + bar.w * v, bar.y + 2.0, 7.0, white(0.97 * a));
    }
}

pub fn file_name(p: &str) -> String {
    std::path::Path::new(p).file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn folder_name(s: &Setup) -> String {
    if s.folder.is_empty() {
        return t("Choose a folder …").to_owned();
    }
    let p = std::path::Path::new(&s.folder);
    p.file_name().map_or_else(|| s.folder.clone(), |n| n.to_string_lossy().into_owned())
}
