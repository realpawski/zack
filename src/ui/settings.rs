//! The settings window. The installer shows the same one, so everything can be chosen up front.

use super::gfx::*;
use super::{Ctx, Do, Pop, View};
use crate::config::{BarMode, Config, hotkey, hotkey_name};
use crate::rec::setup::Setup;
use crate::rec::ui as rec;
use crate::text::{Lang, set_lang, t};
use crate::update::Version;

pub const WIDTH: f32 = 2.0 * (PAD + COLUMN) + 52.0;
pub const HEIGHT: f32 = 632.0;
const PAD: f32 = 26.0;
/// Width of each of the two columns, and where the second one begins.
const COLUMN: f32 = 548.0;
const SIDE: f32 = WIDTH - PAD - COLUMN;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    Close,
    Lang(usize),
    Key(usize),
    WinKey,
    Bar,
    Position(usize),
    Mode(usize),
    Marks,
    Banner,
    Notch,
    Discord,
    Clipboard,
    Lyrics,
    Recorder,
    RecorderSetup,
    Autostart,
    Updates,
    Rebuild,
    Uninstall,
    Done,
}

pub struct Settings {
    pub pop: Pop,
    /// Part of the installer instead of the running program.
    pub setup: bool,
    pub draft: Config,
    pub autostart: bool,
    pub installed: bool,
    recording: Option<usize>,
    /// The shortcut of the recorder, if it could be registered.
    pub area_key: Option<String>,
    /// This shortcut belongs to another program.
    taken: Option<usize>,
    hot: Option<Hot>,
}

const MODES: [BarMode; 3] = [BarMode::Reserve, BarMode::Overlap, BarMode::Hide];

impl Settings {
    pub fn new(pop: Pop, draft: Config, setup: bool) -> Settings {
        Settings {
            pop,
            setup,
            draft,
            autostart: true,
            installed: crate::install::is_installed(),
            recording: None,
            area_key: None,
            taken: None,
            hot: None,
        }
    }

    /// Shortcuts that could not be registered.
    pub fn set_taken(&mut self, i: Option<usize>) {
        self.taken = i;
    }

    fn spots(&self, g: &Gfx) -> Vec<(Hot, Rect)> {
        let right = WIDTH - PAD;
        let mut v = vec![(Hot::Close, rect(right - 34.0, 20.0, 36.0, 36.0))];
        let middle = PAD + COLUMN;
        let chips = |y: f32, labels: &[&str], hot: &dyn Fn(usize) -> Hot, v: &mut Vec<_>| {
            let widths: Vec<f32> = labels.iter().map(|l| g.measure(l, 13.5, 600) + 26.0).collect();
            let mut x = middle - widths.iter().sum::<f32>() - 4.0 * (labels.len() - 1) as f32;
            for (i, w) in widths.iter().enumerate() {
                v.push((hot(i), rect(x, y + 7.0, *w, 32.0)));
                x += w + 4.0;
            }
        };
        chips(Self::LANG, &Lang::ALL.map(Lang::name), &Hot::Lang, &mut v);
        for i in 0..2 {
            let w = (g.measure(&self.key_label(i), 14.0, 600) + 32.0).max(120.0);
            v.push((Hot::Key(i), rect(middle - w, Self::KEYS + 46.0 * i as f32 + 6.0, w, 34.0)));
        }
        let toggle = |y: f32| rect(middle - 50.0, y + 9.0, 50.0, 28.0);
        v.push((Hot::WinKey, toggle(Self::KEYS + 92.0)));
        v.push((Hot::Bar, toggle(Self::BAR)));
        chips(Self::BAR + 52.0, &[t("Bottom"), t("Top")], &Hot::Position, &mut v);
        chips(Self::BAR + 98.0, &[t("Own space"), t("Over windows"), t("Only at the edge")], &Hot::Mode, &mut v);
        v.push((Hot::Marks, toggle(Self::BAR + 144.0)));
        let more = [Hot::Notch, Hot::Banner, Hot::Discord, Hot::Clipboard, Hot::Lyrics, Hot::Recorder, Hot::Autostart, Hot::Updates];
        v.extend(more.into_iter().enumerate().map(|(i, h)| (h, rect(right - 50.0, Self::more(i) + 9.0, 50.0, 28.0))));
        if self.draft.recorder && !self.setup {
            let w = g.measure(t("Set up"), 13.5, 600) + 26.0;
            v.push((Hot::RecorderSetup, rect(right - 60.0 - w, Self::more(5) + 7.0, w, 32.0)));
        }
        let label = if self.setup { t("Install") } else { t("Done") };
        let w = (g.measure(label, 15.0, 600) + 56.0).max(130.0);
        v.push((Hot::Done, rect(right - w, HEIGHT - 66.0, w, 42.0)));
        if !self.setup {
            let w = g.measure(t("Rebuild search index"), 13.5, 500) + 28.0;
            v.push((Hot::Rebuild, rect(PAD, HEIGHT - 62.0, w, 34.0)));
            if self.installed {
                let q = g.measure(t("Uninstall"), 13.5, 500) + 28.0;
                v.push((Hot::Uninstall, rect(PAD + w + 8.0, HEIGHT - 62.0, q, 34.0)));
            }
        }
        v
    }
    const LANG: f32 = 74.0;
    const KEYS: f32 = 160.0;
    const BAR: f32 = 348.0;

    /// A row in the second column.
    fn more(i: usize) -> f32 {
        112.0 + 50.0 * i as f32
    }

    fn key_label(&self, i: usize) -> String {
        if self.recording == Some(i) {
            return t("Press keys …").to_owned();
        }
        super::key_name(if i == 0 { &self.draft.search_hotkey } else { &self.draft.panel_hotkey })
    }

    fn hit(&self, g: &Gfx, x: f32, y: f32) -> Option<Hot> {
        self.spots(g).into_iter().find(|s| s.1.contains(x, y)).map(|s| s.0)
    }

    fn changed(&self) -> Do {
        if self.setup { Do::Paint } else { Do::Settings(Box::new(self.draft.clone())) }
    }
}

impl View for Settings {
    fn pop(&self) -> &Pop {
        &self.pop
    }
    fn pop_mut(&mut self) -> &mut Pop {
        &mut self.pop
    }
    fn height(&self) -> f32 {
        HEIGHT
    }
    fn opened(&mut self, c: &Ctx) {
        if !self.setup {
            self.draft = c.config.clone();
            self.autostart = crate::sys::autostart();
        }
        (self.recording, self.hot) = (None, None);
    }
    fn recording(&self) -> bool {
        self.recording.is_some()
    }
    fn draggable(&self, x: f32, y: f32) -> bool {
        y < 66.0 && x < WIDTH - 70.0
    }

    fn on_key(&mut self, _: &Ctx, vk: u32, _: bool, _: bool) -> Do {
        let Some(i) = self.recording else {
            return if vk == 0x1B { Do::Close } else { Do::Nothing };
        };
        if vk == 0x1B {
            self.recording = None;
            return Do::Record(false);
        }
        if matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5) {
            return Do::Nothing; // waiting for the key that goes with it
        }
        let Some(name) = hotkey_name(super::keys_down(), vk) else { return Do::Nothing };
        let other = if i == 0 { &self.draft.panel_hotkey } else { &self.draft.search_hotkey };
        let area = self.draft.recorder.then(|| Setup::load().pick_key);
        if hotkey(other) == hotkey(&name) || area.is_some_and(|a| hotkey(&a) == hotkey(&name)) || !super::hotkey_is_free(&name) {
            self.taken = Some(i);
            return Do::Paint; // keeps listening for another one
        }
        (self.recording, self.taken) = (None, None);
        *(if i == 0 { &mut self.draft.search_hotkey } else { &mut self.draft.panel_hotkey }) = name;
        if self.setup { Do::Record(false) } else { self.changed() }
    }

    fn on_move(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        let hot = self.hit(&c.gfx, x, y);
        if std::mem::replace(&mut self.hot, hot) == hot { Do::Nothing } else { Do::Paint }
    }

    fn on_click(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        let was_recording = self.recording.take().is_some();
        let Some(hot) = self.hit(&c.gfx, x, y) else {
            return if was_recording { Do::Record(false) } else { Do::Nothing };
        };
        let d = &mut self.draft;
        match hot {
            Hot::Close => return Do::Close,
            Hot::Lang(i) => {
                d.lang = Lang::ALL[i];
                set_lang(d.lang);
            }
            Hot::Key(i) => {
                (self.recording, self.taken) = (Some(i), None);
                return Do::Record(true);
            }
            Hot::WinKey => d.win_key = !d.win_key,
            Hot::Bar => d.bar = !d.bar,
            Hot::Position(i) => d.bar_top = i == 1,
            Hot::Mode(i) => d.bar_mode = MODES[i],
            Hot::Marks => d.marks = !d.marks,
            Hot::Banner => d.banner = !d.banner,
            Hot::Notch => d.notch = !d.notch,
            Hot::Discord => d.discord = !d.discord,
            Hot::Clipboard => d.clipboard = !d.clipboard,
            Hot::Lyrics => d.lyrics = !d.lyrics,
            Hot::Recorder => d.recorder = !d.recorder,
            Hot::RecorderSetup => {
                rec::open(rec::Ask::Setup);
                return Do::Nothing;
            }
            Hot::Autostart => {
                self.autostart = !self.autostart;
                if !self.setup {
                    crate::sys::set_autostart(self.autostart);
                }
                return Do::Paint;
            }
            Hot::Updates => d.updates = !d.updates,
            Hot::Rebuild => return Do::Rebuild,
            Hot::Uninstall => return Do::Uninstall,
            Hot::Done if self.setup => return Do::Install(Box::new(d.clone()), self.autostart),
            Hot::Done => return Do::Close,
        }
        self.changed()
    }

    fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = &x.gfx;
        let d = &self.draft;
        c.panel(rect(0.0, 0.0, WIDTH, height), 30.0, rect(0.0, 0.0, WIDTH, HEIGHT));
        let title = if self.setup { t("Set up Zack") } else { t("Settings") };
        c.text(g, title, rect(PAD, 18.0, 400.0, 40.0), 23.0, 600, white(1.0), Align::Left);

        let row = |x: f32, y: f32, name: &str, about: &str, dim: bool| {
            let a = if dim { 0.4 } else { 1.0 };
            let at = if about.is_empty() { y + 11.0 } else { y + 3.0 };
            c.text(g, name, rect(x, at, 400.0, 23.0), 15.0, 500, white(0.95 * a), Align::Left);
            if !about.is_empty() {
                c.text(g, about, rect(x, y + 25.0, COLUMN - 64.0, 18.0), 12.5, 400, white(0.55 * a), Align::Left);
            }
        };
        let label = |y: f32, name: &str, about: &str, dim: bool| row(PAD, y, name, about, dim);
        let more = |i: usize, name: &str, about: &str| row(SIDE, Self::more(i), name, about, false);
        let head = |x: f32, y: f32, name: &str| {
            c.fill(rect(x, y - 38.0, COLUMN, 1.0), 0.0, white(0.10));
            c.text(g, name, rect(x, y - 28.0, 300.0, 20.0), 12.5, 600, c.accent, Align::Left);
        };
        label(Self::LANG, t("Language"), "", false);
        head(PAD, Self::KEYS, t("Shortcuts"));
        let warn = t("Already used by another program. Try a different one.");
        for (i, name) in [t("Search"), t("Quick settings")].into_iter().enumerate() {
            label(Self::KEYS + 46.0 * i as f32, name, if self.taken == Some(i) { warn } else { "" }, false);
        }
        label(
            Self::KEYS + 92.0,
            t("Open Zack with the Windows key"),
            t("Shortcuts such as Win+E keep working. Off: the start menu opens as usual."),
            false,
        );
        head(PAD, Self::BAR, t("Taskbar"));
        label(Self::BAR, t("Replace the Windows taskbar"), t("Yours comes back the moment you switch this off or quit Zack."), false);
        label(Self::BAR + 52.0, t("Position"), "", !d.bar);
        label(Self::BAR + 98.0, t("Behaviour"), "", !d.bar);
        let about = t("A number on the icon. For this, Zack only looks at who has sent something.");
        label(Self::BAR + 144.0, t("Show new notifications"), about, !d.bar);
        head(SIDE, Self::more(0), t("More"));
        more(0, t("Hub at the upper edge"), t("Touch the top middle of the screen for music, timer and tools."));
        more(1, t("Notifications at the upper edge"), t("What a program says, for a few seconds. Nothing of it is kept or sent."));
        more(2, t("Discord calls in the hub"), t("Who is speaking, your microphone and headset. Talks to Discord only."));
        let about = t("Kept in memory only. Leaves out what password managers mark as secret.");
        more(3, t("Clipboard history"), about);
        more(4, t("Song lyrics"), t("Sends title, artist and length of the song to lrclib.net."));
        let about = match &self.area_key {
            _ if !d.recorder || self.setup => t("Camera above, a part of the screen below. Off, it uses nothing.").to_owned(),
            Some(k) => format!("{}: {}", t("Choose an area"), super::key_name(k)),
            None => warn.to_owned(),
        };
        more(5, t("Recorder for vertical videos"), &about);
        more(6, t("Start with Windows"), "");
        let about = format!("{} {}", t("Asks before it installs anything. This is version"), Version::own());
        more(7, t("Look for updates"), &about);

        for (hot, r) in self.spots(g) {
            let hover = self.hot == Some(hot);
            let chip = |on: bool, text: &str, dim: bool| {
                let a = if dim { 0.35 } else { 1.0 };
                let back = if on { white(0.96 * a) } else { white(if hover { 0.17 } else { 0.09 } * a) };
                c.fill(r, 17.0, back);
                c.text(g, text, r, 13.5, 600, if on { INK } else { white(0.85 * a) }, Align::Center);
            };
            let toggle = |on: bool| {
                c.fill(r, 14.0, if on { c.accent } else { white(if hover { 0.24 } else { 0.16 }) });
                let x = if on { r.right() - 14.0 } else { r.x + 14.0 };
                c.dot(x, r.y + 14.0, 10.5, if on { INK } else { white(0.95) });
            };
            match hot {
                Hot::Close => {
                    if hover {
                        c.fill(r, 18.0, white(0.14));
                    }
                    c.icon(g, '\u{E8BB}', r, 11.0, white(0.85));
                }
                Hot::Lang(i) => chip(Lang::ALL[i] == d.lang, Lang::ALL[i].name(), false),
                Hot::Key(i) => {
                    let rec = self.recording == Some(i);
                    c.fill(r, 17.0, white(if rec || hover { 0.17 } else { 0.10 }));
                    if rec || self.taken == Some(i) {
                        c.stroke(r.inset(0.5), 16.5, if rec { c.accent } else { rgba(1.0, 0.45, 0.45, 1.0) }, 1.5);
                    }
                    c.text(g, &self.key_label(i), r, 14.0, 600, white(0.95), Align::Center);
                }
                Hot::WinKey => toggle(d.win_key),
                Hot::Bar => toggle(d.bar),
                Hot::Position(i) => chip((i == 1) == d.bar_top, if i == 0 { t("Bottom") } else { t("Top") }, !d.bar),
                Hot::Mode(i) => chip(MODES[i] == d.bar_mode, [t("Own space"), t("Over windows"), t("Only at the edge")][i], !d.bar),
                Hot::Marks => toggle(d.marks && d.bar),
                Hot::Banner => toggle(d.banner),
                Hot::Notch => toggle(d.notch),
                Hot::Discord => toggle(d.discord),
                Hot::Clipboard => toggle(d.clipboard),
                Hot::Lyrics => toggle(d.lyrics),
                Hot::Recorder => toggle(d.recorder),
                Hot::RecorderSetup => chip(false, t("Set up"), false),
                Hot::Autostart => toggle(self.autostart),
                Hot::Updates => toggle(d.updates),
                Hot::Done => {
                    c.fill(r, 21.0, white(if hover { 0.85 } else { 0.97 }));
                    c.text(g, if self.setup { t("Install") } else { t("Done") }, r, 15.0, 600, INK, Align::Center);
                }
                Hot::Rebuild | Hot::Uninstall => {
                    c.fill(r, 17.0, white(if hover { 0.17 } else { 0.09 }));
                    c.text(
                        g,
                        if hot == Hot::Rebuild { t("Rebuild search index") } else { t("Uninstall") },
                        r,
                        13.5,
                        500,
                        white(0.85),
                        Align::Center,
                    );
                }
            }
        }
        if self.setup {
            let r = rect(PAD, HEIGHT - 64.0, 340.0, 38.0);
            c.block(g, t("No admin rights needed. You can change all of this later."), r, 12.5, 400, white(0.55));
        }
    }
}
