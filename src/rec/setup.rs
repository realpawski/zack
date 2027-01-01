//! `%APPDATA%\Zack\recorder.ini`: what is recorded and where it goes.

use super::gpu::{H, Part, W};
use crate::config;
use std::path::PathBuf;

pub const FILE: &str = "recorder.ini";
/// Chosen on purpose: no camera or no microphone.
pub const NONE: &str = "none";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sound {
    /// Only the program in the chosen area.
    #[default]
    Program,
    Pc,
    Off,
}

/// More would not fit in the setup, or on a phone.
pub const MOST: usize = 8;

/// A picture, GIF or video on top of the recording.
#[derive(Clone, PartialEq, Debug)]
pub struct Over {
    pub file: String,
    pub on: bool,
    /// Its middle and its width, in pixels of the finished video. The height follows from the file.
    pub x: f32,
    pub y: f32,
    pub w: f32,
}

impl Over {
    pub const WIDTHS: (f32, f32) = (40.0, 3240.0);

    pub fn part(&self, size: (u32, u32)) -> Part {
        let h = self.w * size.1 as f32 / size.0.max(1) as f32;
        Part { x: self.x - self.w / 2.0, y: self.y - h / 2.0, w: self.w, h }
    }

    fn parse(v: &str) -> Option<Over> {
        let mut p = v.splitn(5, ' ');
        let on = p.next()? == "on";
        let mut number = |low: f32, high: f32| p.next()?.parse().ok().filter(|x: &f32| x.is_finite()).map(|x| x.clamp(low, high));
        let (x, y, w) = (number(0.0, W as f32)?, number(0.0, H as f32)?, number(Self::WIDTHS.0, Self::WIDTHS.1)?);
        let file = p.next().filter(|f| !f.is_empty())?.to_owned();
        Some(Over { file, on, x, y, w })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Setup {
    /// The user has seen the setup once.
    pub done: bool,
    /// Ids of the devices; empty is the first camera and the microphone Windows uses.
    pub camera: String,
    pub mic: String,
    pub sound: Sound,
    /// 1 is as it comes.
    pub mic_gain: f32,
    pub sound_gain: f32,
    pub mirror: bool,
    /// Which part of the camera picture is used: how close, and how far from the middle (-1 to 1).
    pub zoom: f32,
    pub shift: (f32, f32),
    /// Camera and screen share the picture evenly. Otherwise the screen is 16:9 and the camera gets the rest.
    pub half: bool,
    pub fps: u32,
    pub fine: bool,
    /// Empty: ask after every recording.
    pub folder: String,
    pub pick_key: String,
    pub record_key: String,
    /// The last one is on top.
    pub over: Vec<Over>,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            done: false,
            camera: String::new(),
            mic: String::new(),
            sound: Sound::Program,
            mic_gain: 1.0,
            sound_gain: 0.7,
            mirror: false,
            zoom: 1.0,
            shift: (0.0, 0.0),
            half: false,
            fps: 60,
            fine: true,
            folder: String::new(),
            pick_key: "alt+shift+s".into(),
            record_key: "f9".into(),
            over: vec![],
        }
    }
}

impl Setup {
    pub fn load() -> Setup {
        std::fs::read_to_string(config::user_dir().join(FILE)).map(|s| parse(&s)).unwrap_or_default()
    }
    pub fn save(&self) -> std::io::Result<()> {
        config::write_file(FILE, &self.render())
    }

    /// Height of the camera in the finished video.
    pub fn split(&self) -> u32 {
        if self.half { H / 2 } else { H - 608 }
    }
    /// Width to height of the part of the screen.
    pub fn aspect(&self) -> f32 {
        if self.half { 9.0 / 8.0 } else { 16.0 / 9.0 }
    }
    /// Adds a file of this size where it most likely belongs, or around `at`.
    pub fn put_over(&mut self, file: String, size: (u32, u32), at: Option<(f32, f32)>) {
        let (w, h, split) = (W as f32, H as f32, self.split() as f32);
        let shape = size.0 as f32 / size.1.max(1) as f32;
        let like = |a: f32| (shape / a - 1.0).abs() < 0.03;
        let (x, y, w) = if like(w / h) {
            (w / 2.0, h / 2.0, w) // a frame for the whole video
        } else if like(w / split) {
            (w / 2.0, split / 2.0, w)
        } else if like(w / (h - split)) || like(16.0 / 9.0) {
            (w / 2.0, (split + h) / 2.0, w)
        } else {
            // On the seam it hides the least of both.
            let (x, y) = at.unwrap_or((w / 2.0, split));
            (x.clamp(0.0, w), y.clamp(0.0, h), (w * 0.45).min(h * 0.3 * shape).max(Over::WIDTHS.0))
        };
        self.over.push(Over { file, on: true, x, y, w });
    }
    /// Bits per second. Generous, because TikTok and friends compress everything once more.
    pub fn bits(&self) -> u32 {
        let full = if self.fine { 32_000_000 } else { 14_000_000 };
        if self.fps > 30 { full } else { full * 2 / 3 }
    }

    fn render(&self) -> String {
        let yes = |b| if b { "yes" } else { "no" };
        let sound = match self.sound {
            Sound::Program => "program",
            Sound::Pc => "pc",
            Sound::Off => NONE,
        };
        let mut text = format!(
            "; The recorder of Zack. Everything here can also be changed in its window.\r\n\
             done = {}\r\ncamera = {}\r\nmicrophone = {}\r\nsound = {sound}\r\nmicrophone_volume = {:.2}\r\nsound_volume = {:.2}\r\n\
             mirror = {}\r\nzoom = {:.3}\r\nshift_x = {:.3}\r\nshift_y = {:.3}\r\nhalf = {}\r\nfps = {}\r\nfine = {}\r\n\
             folder = {}\r\narea_key = {}\r\nrecord_key = {}\r\n",
            yes(self.done),
            self.camera,
            self.mic,
            self.mic_gain,
            self.sound_gain,
            yes(self.mirror),
            self.zoom,
            self.shift.0,
            self.shift.1,
            yes(self.half),
            self.fps,
            yes(self.fine),
            self.folder,
            self.pick_key,
            self.record_key,
        );
        for o in &self.over {
            text += &format!("overlay = {} {:.1} {:.1} {:.1} {}\r\n", if o.on { "on" } else { "off" }, o.x, o.y, o.w, o.file);
        }
        text
    }
}

fn parse(s: &str) -> Setup {
    let mut c = Setup::default();
    for line in s.lines().map(str::trim).filter(|l| !l.starts_with(';')) {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        let on = v == "yes";
        let number = |low: f32, high: f32, usual: f32| v.parse().ok().filter(|x: &f32| x.is_finite()).unwrap_or(usual).clamp(low, high);
        match k.trim() {
            "done" => c.done = on,
            "camera" => c.camera = v.into(),
            "microphone" => c.mic = v.into(),
            "sound" => {
                c.sound = match v {
                    "pc" => Sound::Pc,
                    NONE => Sound::Off,
                    _ => Sound::Program,
                }
            }
            "microphone_volume" => c.mic_gain = number(0.0, 2.0, 1.0),
            "sound_volume" => c.sound_gain = number(0.0, 2.0, 0.7),
            "mirror" => c.mirror = on,
            "zoom" => c.zoom = number(1.0, 4.0, 1.0),
            "shift_x" => c.shift.0 = number(-1.0, 1.0, 0.0),
            "shift_y" => c.shift.1 = number(-1.0, 1.0, 0.0),
            "half" => c.half = on,
            "fps" => c.fps = if v == "30" { 30 } else { 60 },
            "fine" => c.fine = on,
            "folder" => c.folder = v.into(),
            "area_key" if config::hotkey(v).is_some() => c.pick_key = v.into(),
            "overlay" if c.over.len() < MOST => c.over.extend(Over::parse(v)),
            "record_key" if config::any_key(v).is_some() => c.record_key = v.into(),
            _ => {}
        }
    }
    c
}

/// A file name that is not taken, such as `Zack 2027-01-01 18.30.05.mp4`.
pub fn new_file(folder: &std::path::Path) -> PathBuf {
    // SAFETY: no arguments.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let name = format!("Zack {:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    let first = folder.join(format!("{name}.mp4"));
    let others = (2..).map(|i| folder.join(format!("{name} ({i}).mp4")));
    std::iter::once(first).chain(others).find(|p| !p.exists()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn setup_survives_a_restart() {
        let s = Setup {
            done: true,
            camera: r"\\?\usb#vid_046d&pid_0825#{65e8773d}\global".into(),
            mic: "{0.0.1.00000000}.{a=b}".into(),
            sound: Sound::Pc,
            mic_gain: 1.25,
            sound_gain: 0.0,
            mirror: true,
            zoom: 1.5,
            shift: (-0.25, 1.0),
            half: true,
            fps: 30,
            fine: false,
            folder: r"D:\Reels = new".into(),
            pick_key: "ctrl+alt+k".into(),
            record_key: "ctrl+f10".into(),
            over: vec![
                Over { file: r"D:\My stickers\a = b.gif".into(), on: true, x: 540.5, y: 0.0, w: 300.0 },
                Over { file: r"C:\logo.png".into(), on: false, x: 12.0, y: 1920.0, w: 1080.0 },
            ],
        };
        assert_eq!(parse(&s.render()), s);
        assert_eq!(parse(&Setup::default().render()), Setup::default());
    }
    #[test]
    fn nonsense_in_the_file_does_no_harm() {
        let s = parse("zoom = NaN\nfps = 1000\nshift_x = -7\narea_key = x\nmicrophone_volume = loud\nrecord_key = q");
        assert_eq!((s.zoom, s.fps, s.shift.0, s.mic_gain), (1.0, 60, -1.0, 1.0));
        assert_eq!((s.pick_key.as_str(), s.record_key.as_str()), ("alt+shift+s", "f9"));
    }
    #[test]
    fn broken_overlays_are_left_out() {
        let s =
            parse("overlay = on 1 2\noverlay = on a 2 3 C:\\a.png\noverlay = on NaN 2 3 x\noverlay = on -5 9999 1 C:\\b c.png\noverlay =");
        assert_eq!(s.over, [Over { file: r"C:\b c.png".into(), on: true, x: 0.0, y: 1920.0, w: 40.0 }]);
        assert_eq!(parse(&"overlay = on 1 2 50 x\n".repeat(50)).over.len(), MOST);
    }
    #[test]
    fn files_land_where_they_belong() {
        let mut s = Setup::default();
        for size in [(1080, 1920), (1920, 1080), (1080, 1312), (500, 500), (100, 4000)] {
            s.put_over("x".into(), size, None);
        }
        let p: Vec<Part> = s.over.iter().zip([(1080, 1920), (1920, 1080), (1080, 1312)]).map(|(o, size)| o.part(size)).collect();
        assert_eq!(p[0], Part { x: 0.0, y: 0.0, w: 1080.0, h: 1920.0 });
        assert!(p[1].x == 0.0 && p[1].w == 1080.0 && (p[1].y - 1312.0).abs() < 1.0);
        assert!(p[2].y.abs() < 1.0 && (p[2].h - 1312.0).abs() < 1.0);
        assert_eq!((s.over[3].x, s.over[3].y, s.over[3].w), (540.0, 1312.0, 486.0));
        assert!(s.over[4].part((100, 4000)).h < 1601.0);
        s.put_over("x".into(), (500, 500), Some((100.0, -5.0)));
        assert_eq!((s.over[5].x, s.over[5].y), (100.0, 0.0));
    }
    #[test]
    fn both_shapes_fill_the_picture() {
        for half in [false, true] {
            let s = Setup { half, ..Default::default() };
            let screen = (H - s.split()) as f32;
            assert!((1080.0 / screen / s.aspect() - 1.0).abs() < 0.002, "the screen would look stretched");
        }
    }
}
