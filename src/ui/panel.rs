//! The quick settings window.

use super::gfx::*;
use super::search::Do;
use super::{Ctx, Pop};
use crate::sys::audio::Level;
use crate::sys::{Cmd, Power, State, lock, power};
use crate::text::t;
use std::sync::Arc;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::GetDateFormatEx;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::core::{PCWSTR, w};

pub const WIDTH: f32 = 396.0;
pub const MAX_HEIGHT: f32 = 760.0;
const RADIUS: f32 = 34.0;
const PAD: f32 = 20.0;
const MAX_DEVICES: usize = 6;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    Lock,
    Power,
    Action(Power),
    Toggle(usize),
    Slider(usize),
    Mute(usize),
    Devices,
    Device(usize),
    Previous,
    Play,
    Next,
}

pub struct Panel {
    pub pop: Pop,
    pub state: State,
    hot: Option<Hot>,
    drag: Option<usize>,
    power_open: bool,
    armed: Option<Power>,
    devices_open: bool,
    /// First visible device when there are more than fit.
    device_at: usize,
    art: Option<(usize, ID2D1Bitmap)>,
}

struct Layout {
    spots: Vec<(Hot, Rect)>,
    media: Option<Rect>,
    height: f32,
}

impl Panel {
    pub fn new(pop: Pop) -> Panel {
        Panel {
            pop,
            state: State::default(),
            hot: None,
            drag: None,
            power_open: false,
            armed: None,
            devices_open: false,
            device_at: 0,
            art: None,
        }
    }

    pub fn reset(&mut self) {
        (self.hot, self.drag, self.power_open, self.armed, self.art) = (None, None, false, None, None);
        (self.devices_open, self.device_at) = (false, 0);
    }

    pub fn on_state(&mut self, mut s: State) {
        if let Some(i) = self.drag {
            // The finger on the slider wins over what the system reports.
            match i {
                0 => s.out = self.state.out.take(),
                1 => s.mic = self.state.mic.take(),
                _ => s.brightness = self.state.brightness,
            }
        }
        s.outputs.sort_by_key(|d| !d.active);
        self.device_at = self.device_at.min(s.outputs.len().saturating_sub(MAX_DEVICES));
        self.state = s;
        let art = self.state.media.as_ref().and_then(|m| m.art.as_ref());
        let key = art.map(|a| Arc::as_ptr(a) as usize);
        if key != self.art.as_ref().map(|a| a.0) {
            self.art = art.and_then(|a| Some((key?, self.pop.canvas.as_ref()?.upload(a.width, a.height, &a.pixels)?)));
        }
    }

    fn level(&self, i: usize) -> Option<(f32, bool)> {
        let of = |l: &Level| (l.value, l.muted);
        match i {
            0 => self.state.out.as_ref().map(of),
            1 => self.state.mic.as_ref().map(of),
            _ => self.state.brightness.map(|b| (b, false)),
        }
    }

    fn layout(&self) -> Layout {
        let mut spots =
            vec![(Hot::Lock, rect(WIDTH - PAD - 88.0, 22.0, 40.0, 40.0)), (Hot::Power, rect(WIDTH - PAD - 42.0, 22.0, 40.0, 40.0))];
        let mut y = 124.0;
        if self.power_open {
            for (i, p) in [Power::Sleep, Power::Restart, Power::ShutDown].into_iter().enumerate() {
                spots.push((Hot::Action(p), rect(PAD, y + i as f32 * 46.0, WIDTH - 2.0 * PAD, 40.0)));
            }
            y += 3.0 * 46.0 + 8.0;
        } else {
            let step = (WIDTH - 2.0 * PAD) / 4.0;
            for i in 0..4 {
                spots.push((Hot::Toggle(i), rect(PAD + step * (i as f32 + 0.5) - 28.0, y, 56.0, 56.0)));
            }
            y += 98.0;
        }
        for i in 0..3 {
            if self.level(i).is_none() {
                continue;
            }
            let more = i == 0 && self.state.outputs.len() > 1;
            let r = rect(PAD, y, WIDTH - 2.0 * PAD - if more { 50.0 } else { 0.0 }, 44.0);
            if i < 2 {
                spots.push((Hot::Mute(i), rect(r.x, r.y, 44.0, 44.0)));
            }
            spots.push((Hot::Slider(i), r));
            y += 53.0;
            if more {
                spots.push((Hot::Devices, rect(r.right() + 8.0, r.y + 2.0, 40.0, 40.0)));
                if self.devices_open {
                    for d in (self.device_at..self.state.outputs.len()).take(MAX_DEVICES) {
                        spots.push((Hot::Device(d), rect(PAD, y, WIDTH - 2.0 * PAD, 36.0)));
                        y += 38.0;
                    }
                    y += 8.0;
                }
            }
        }
        let media = self.state.media.as_ref().map(|_| {
            let r = rect(PAD, y + 4.0, WIDTH - 2.0 * PAD, 84.0);
            for (i, h) in [Hot::Previous, Hot::Play, Hot::Next].into_iter().enumerate() {
                spots.push((h, rect(r.right() - 122.0 + i as f32 * 38.0, r.y + 24.0, 36.0, 36.0)));
            }
            y += 92.0;
            r
        });
        Layout { spots, media, height: y + PAD - 6.0 }
    }

    pub fn height(&self) -> f32 {
        self.layout().height.min(MAX_HEIGHT)
    }

    fn hit(&self, x: f32, y: f32) -> Option<(Hot, Rect)> {
        self.layout().spots.into_iter().find(|s| s.1.contains(x, y))
    }

    pub fn on_move(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        if let Some(i) = self.drag {
            self.slide(c, i, x);
            return Do::Paint;
        }
        let hot = self.hit(x, y).map(|h| h.0);
        if std::mem::replace(&mut self.hot, hot) == hot { Do::Nothing } else { Do::Paint }
    }

    fn slide(&mut self, c: &Ctx, i: usize, x: f32) {
        let Some((_, r)) = self.layout().spots.into_iter().find(|s| s.0 == Hot::Slider(i)) else { return };
        let v = ((x - r.x - 22.0) / (r.w - 44.0)).clamp(0.0, 1.0);
        let put = |l: &mut Option<Level>| {
            if let Some(l) = l {
                (l.value, l.muted) = (v, false);
            }
        };
        match i {
            0 => {
                put(&mut self.state.out);
                c.system.send(Cmd::Output(v));
            }
            1 => {
                put(&mut self.state.mic);
                c.system.send(Cmd::Mic(v));
            }
            _ => {
                self.state.brightness = Some(v);
                c.system.brightness(Some(v));
            }
        }
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn on_release(&mut self) {
        self.drag = None;
    }

    pub fn on_click(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        let Some((hot, _)) = self.hit(x, y) else { return Do::Nothing };
        if !matches!(hot, Hot::Action(_)) {
            self.armed = None;
        }
        match hot {
            Hot::Lock => {
                lock();
                return Do::Close;
            }
            Hot::Power => self.power_open = !self.power_open,
            // Restart and shut down need a second click.
            Hot::Action(p) if p == Power::Sleep || self.armed == Some(p) => {
                power(p);
                return Do::Close;
            }
            Hot::Action(p) => self.armed = Some(p),
            Hot::Toggle(i) if self.toggle(i).2.is_some() => c.system.send([Cmd::Wifi, Cmd::Bluetooth, Cmd::Dark, Cmd::Awake][i].clone()),
            Hot::Toggle(_) => {}
            Hot::Mute(i) => c.system.send(if i == 0 { Cmd::MuteOutput } else { Cmd::MuteMic }),
            Hot::Slider(i) => {
                self.drag = Some(i);
                self.slide(c, i, x);
            }
            Hot::Devices => (self.devices_open, self.device_at) = (!self.devices_open, 0),
            Hot::Device(i) => {
                if let Some(d) = self.state.outputs.get(i) {
                    c.system.send(Cmd::Device(d.id.clone()));
                }
                self.devices_open = false;
            }
            Hot::Previous => c.system.send(Cmd::Previous),
            Hot::Play => c.system.send(Cmd::PlayPause),
            Hot::Next => c.system.send(Cmd::Next),
        }
        Do::Paint
    }

    pub fn on_wheel(&mut self, c: &Ctx, x: f32, y: f32, up: bool) -> Do {
        let i = match self.hit(x, y) {
            Some((Hot::Slider(i) | Hot::Mute(i), _)) => i,
            Some((Hot::Device(_), _)) => {
                let last = self.state.outputs.len().saturating_sub(MAX_DEVICES);
                self.device_at = if up { self.device_at.saturating_sub(1) } else { (self.device_at + 1).min(last) };
                return Do::Paint;
            }
            _ => return Do::Nothing,
        };
        let (Some((v, _)), Some((_, r))) = (self.level(i), self.layout().spots.into_iter().find(|s| s.0 == Hot::Slider(i))) else {
            return Do::Nothing;
        };
        let v = (v + if up { 0.04 } else { -0.04 }).clamp(0.0, 1.0);
        self.slide(c, i, r.x + 22.0 + v * (r.w - 44.0));
        Do::Paint
    }

    /// Icon, label and state; `None` means this PC does not have it.
    fn toggle(&self, i: usize) -> (char, &'static str, Option<bool>) {
        let s = &self.state;
        match i {
            0 => ('\u{E701}', t("WLAN", "Wi-Fi"), s.wifi),
            1 => ('\u{E702}', "Bluetooth", s.bluetooth),
            2 => ('\u{E708}', t("Dunkel", "Dark"), Some(s.dark)),
            _ => ('\u{EC32}', t("Wach bleiben", "Stay awake"), Some(s.awake)),
        }
    }

    pub fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = x.gfx;
        let l = self.layout();
        c.panel(rect(0.0, 0.0, WIDTH, height), RADIUS, rect(0.0, height - MAX_HEIGHT, WIDTH, MAX_HEIGHT));

        let now = unsafe { GetLocalTime() };
        c.dot_text(&format!("{:02}:{:02}", now.wHour, now.wMinute), PAD + 6.0, 26.0, 7.2, white(1.0));
        c.text(g, &date(&now), rect(PAD + 6.0, 84.0, 280.0, 24.0), 14.5, 400, white(0.72), Align::Left);

        for (hot, r) in &l.spots {
            let hover = self.hot == Some(*hot);
            match *hot {
                Hot::Lock | Hot::Power => {
                    let on = *hot == Hot::Power && self.power_open;
                    if hover || on {
                        c.fill(*r, 20.0, white(if on { 0.22 } else { 0.13 }));
                    }
                    c.icon(g, if *hot == Hot::Lock { '\u{E72E}' } else { '\u{E7E8}' }, *r, 19.0, white(0.92));
                }
                Hot::Action(p) => self.draw_action(g, c, p, *r, hover),
                Hot::Toggle(i) => self.draw_toggle(g, c, i, *r, hover),
                Hot::Slider(i) => self.draw_slider(g, c, i, *r),
                Hot::Mute(_) => {}
                Hot::Devices => {
                    if hover {
                        c.fill(*r, 20.0, white(0.13));
                    }
                    c.icon(g, if self.devices_open { '\u{E70E}' } else { '\u{E70D}' }, *r, 13.0, white(0.85));
                }
                Hot::Device(i) => {
                    let d = &self.state.outputs[i];
                    if hover || d.active {
                        c.fill(*r, 18.0, white(if d.active { 0.16 } else { 0.08 }));
                    }
                    c.text(g, &d.name, rect(r.x + 18.0, r.y, r.w - 60.0, r.h), 14.0, 500, white(0.92), Align::Left);
                    if d.active {
                        c.icon(g, '\u{E73E}', rect(r.right() - 40.0, r.y, 30.0, r.h), 13.0, c.accent);
                    }
                }
                Hot::Previous | Hot::Play | Hot::Next => {}
            }
        }
        let n = self.state.outputs.len();
        if let Some((_, r)) = l.spots.iter().find(|s| s.0 == Hot::Device(self.device_at)).filter(|_| n > MAX_DEVICES) {
            let track = 38.0 * MAX_DEVICES as f32 - 2.0;
            let h = track * MAX_DEVICES as f32 / n as f32;
            let y = r.y + (track - h) * self.device_at as f32 / (n - MAX_DEVICES) as f32;
            c.fill(rect(WIDTH - 11.0, y, 3.0, h), 1.5, white(0.28));
        }
        if let (Some(r), Some(m)) = (l.media, &self.state.media) {
            c.fill(r, 24.0, white(0.09));
            let pic = rect(r.x + 12.0, r.y + 12.0, 60.0, 60.0);
            match &self.art {
                Some((_, b)) => c.picture(b, pic, 14.0, 1.0, true),
                None => {
                    c.fill(pic, 14.0, white(0.10));
                    c.icon(g, '\u{EC4F}', pic, 22.0, white(0.8));
                }
            }
            let w = r.w - 84.0 - 126.0;
            c.text(g, &m.title, rect(r.x + 84.0, r.y + 20.0, w, 23.0), 15.0, 600, white(0.97), Align::Left);
            c.text(g, &m.artist, rect(r.x + 84.0, r.y + 42.0, w, 20.0), 13.0, 400, white(0.6), Align::Left);
            for (hot, b) in &l.spots {
                let icon = match hot {
                    Hot::Previous => '\u{F8AC}',
                    Hot::Play if m.playing => '\u{F8AE}',
                    Hot::Play => '\u{F5B0}',
                    Hot::Next => '\u{F8AD}',
                    _ => continue,
                };
                if self.hot == Some(*hot) {
                    c.fill(*b, 18.0, white(0.16));
                }
                c.icon(g, icon, *b, 17.0, white(0.95));
            }
        }
    }

    fn draw_action(&self, g: &Gfx, c: &Canvas, p: Power, r: Rect, hover: bool) {
        let sure = self.armed == Some(p);
        let (icon, label) = match p {
            Power::Sleep => ('\u{E708}', t("Energie sparen", "Sleep")),
            Power::Restart => ('\u{E777}', t("Neu starten", "Restart")),
            Power::ShutDown => ('\u{E7E8}', t("Herunterfahren", "Shut down")),
        };
        c.fill(r, 20.0, if sure { rgba(0.90, 0.30, 0.33, 1.0) } else { white(if hover { 0.18 } else { 0.10 }) });
        c.icon(g, icon, rect(r.x + 8.0, r.y, 36.0, r.h), 16.0, white(0.95));
        let label = if sure { format!("{label}? {}", t("Nochmal klicken", "Click again")) } else { label.to_owned() };
        c.text(g, &label, rect(r.x + 52.0, r.y, r.w - 60.0, r.h), 14.5, 500, white(0.97), Align::Left);
    }

    fn draw_toggle(&self, g: &Gfx, c: &Canvas, i: usize, r: Rect, hover: bool) {
        let (icon, label, on) = self.toggle(i);
        let (back, ink, text) = match on {
            Some(true) => (white(if hover { 0.88 } else { 0.97 }), INK, white(0.95)),
            Some(false) => (white(if hover { 0.20 } else { 0.12 }), white(0.92), white(0.65)),
            None => (white(0.05), white(0.28), white(0.3)),
        };
        c.dot(r.x + 28.0, r.y + 28.0, 28.0, back);
        c.icon(g, icon, r, 21.0, ink);
        c.text(g, label, rect(r.x - 20.0, r.y + 61.0, r.w + 40.0, 20.0), 12.5, 500, text, Align::Center);
    }

    fn draw_slider(&self, g: &Gfx, c: &Canvas, i: usize, r: Rect) {
        let Some((v, muted)) = self.level(i) else { return };
        let (icon, name) = match i {
            0 => (if muted { '\u{E74F}' } else { '\u{E767}' }, self.state.out.as_ref().map_or("", |l| &l.name)),
            1 => (if muted { '\u{F781}' } else { '\u{E720}' }, self.state.mic.as_ref().map_or("", |l| &l.name)),
            _ => ('\u{E706}', t("Helligkeit", "Brightness")),
        };
        let v = if muted { 0.0 } else { v };
        c.fill(r, 22.0, white(0.13));
        let on = rect(r.x, r.y, 44.0 + v * (r.w - 44.0), r.h);
        if !muted {
            c.fill(on, 22.0, white(0.97));
        }
        // The label switches from dark to light exactly where the filled part ends.
        let split = if muted { r.x } else { on.right() - 8.0 };
        let label = |color: Color| {
            c.icon(g, icon, rect(r.x, r.y, 46.0, r.h), 17.0, color);
            c.text(g, name, rect(r.x + 50.0, r.y, r.w - 110.0, r.h), 14.5, 500, color, Align::Left);
            let pct = format!("{}", (v * 100.0).round());
            c.text(g, &pct, rect(r.right() - 58.0, r.y, 42.0, r.h), 12.5, 500, color, Align::Right);
        };
        if split > r.x {
            c.clip(rect(r.x, r.y, split - r.x, r.h), || label(INK));
        }
        c.clip(rect(split, r.y, r.right() - split, r.h), || label(white(0.92)));
    }
}

/// "Mittwoch, 13. Januar" in the language of the system.
fn date(now: &SYSTEMTIME) -> String {
    let mut buf = [0u16; 80];
    let pattern = if crate::text::german() { w!("dddd, d. MMMM") } else { w!("dddd, MMMM d") };
    let locale = if crate::text::german() { w!("de-DE") } else { w!("en-US") };
    // SAFETY: the buffer length is passed along with the buffer.
    let n = unsafe { GetDateFormatEx(locale, Default::default(), Some(now), pattern, Some(&mut buf), PCWSTR::null()) };
    String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize])
}
