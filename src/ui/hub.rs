//! The hub hangs from the middle of the upper edge: music, timer, and the way to the other tools.

use super::gfx::*;
use super::{Ctx, Do, Pop, View, Which};
use crate::sys::{Cmd, State};
use crate::text::t;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;

pub const WIDTH: f32 = 560.0;
pub const HEIGHT: f32 = 178.0;
const RADIUS: f32 = 32.0;

/// A countdown that knows its state without anybody counting.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Countdown {
    left: Duration,
    since: Option<Instant>,
    pub active: bool,
}
impl Default for Countdown {
    fn default() -> Self {
        Countdown { left: Duration::from_secs(25 * 60), since: None, active: false }
    }
}
impl Countdown {
    pub fn left(&self) -> Duration {
        self.left.saturating_sub(self.since.map_or(Duration::ZERO, |s| s.elapsed()))
    }
    pub fn running(&self) -> bool {
        self.since.is_some()
    }
    pub fn over(&self) -> bool {
        self.running() && self.left().is_zero()
    }
    fn set(&mut self, d: Duration) {
        *self = Countdown { left: d.min(Duration::from_secs(99 * 60)), since: self.since.map(|_| Instant::now()), active: self.active };
    }
    fn toggle(&mut self) {
        if self.running() {
            (self.left, self.since) = (self.left(), None);
        } else if !self.left.is_zero() {
            (self.since, self.active) = (Some(Instant::now()), true);
        }
    }
    /// "24:57"; rounds up, so a fresh timer shows its full time.
    pub fn text(&self) -> String {
        let s = self.left().as_millis().div_ceil(1000);
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Music,
    Timer,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    Tab(usize),
    Previous,
    Play,
    Next,
    Seek,
    Preset(u64),
    Minute(i64),
    Start,
    Stop,
}

pub struct Hub {
    pub pop: Pop,
    pub page: Page,
    /// Opened by touching the edge: closes when the mouse leaves, and never takes the focus.
    pub hovering: bool,
    state: State,
    art: Option<(usize, ID2D1Bitmap)>,
    hot: Option<Hot>,
}

const TABS: [(char, Which); 8] = [
    ('\u{EC4F}', Which::Hub),
    ('\u{E916}', Which::Hub),
    ('\u{E787}', Which::Planner),
    ('\u{E896}', Which::Loader),
    ('\u{EE56}', Which::Board),
    ('\u{E721}', Which::Search),
    ('\u{E9E9}', Which::Panel),
    ('\u{E713}', Which::Settings),
];

impl Hub {
    pub fn new(pop: Pop) -> Hub {
        Hub { pop, page: Page::Music, hovering: false, state: State::default(), art: None, hot: None }
    }

    fn spots(&self) -> Vec<(Hot, Rect)> {
        let mut v: Vec<_> = (0..TABS.len()).map(|i| (Hot::Tab(i), rect(24.0 + i as f32 * 46.0, 12.0, 40.0, 32.0))).collect();
        match self.page {
            Page::Music if self.state.media.is_some() => {
                for (i, h) in [Hot::Previous, Hot::Play, Hot::Next].into_iter().enumerate() {
                    v.push((h, rect(WIDTH - 24.0 - 144.0 + i as f32 * 50.0, 70.0, 44.0, 44.0)));
                }
                v.push((Hot::Seek, rect(76.0, 136.0, WIDTH - 152.0, 22.0)));
            }
            Page::Music => {}
            Page::Timer => {
                v.push((Hot::Start, rect(WIDTH - 24.0 - 108.0, 62.0, 50.0, 50.0)));
                v.push((Hot::Stop, rect(WIDTH - 24.0 - 50.0, 62.0, 50.0, 50.0)));
                for (i, m) in [5, 15, 25, 50].into_iter().enumerate() {
                    v.push((Hot::Preset(m), rect(26.0 + i as f32 * 74.0, 128.0, 68.0, 32.0)));
                }
                v.push((Hot::Minute(-1), rect(WIDTH - 24.0 - 108.0, 128.0, 50.0, 32.0)));
                v.push((Hot::Minute(1), rect(WIDTH - 24.0 - 50.0, 128.0, 50.0, 32.0)));
            }
        }
        v
    }
    fn hit(&self, x: f32, y: f32) -> Option<(Hot, Rect)> {
        self.spots().into_iter().find(|s| s.1.contains(x, y))
    }
}

impl View for Hub {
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
        self.hot = None;
        if c.timer.get().active {
            self.page = Page::Timer;
        }
        c.system.send(Cmd::Refresh);
        let s = c.system.state.lock().unwrap().clone();
        self.on_state(c, s);
    }
    fn closed(&mut self) {
        (self.art, self.hovering) = (None, false);
    }
    fn on_state(&mut self, _: &Ctx, s: State) -> Do {
        let art = s.media.as_ref().and_then(|m| m.art.clone());
        let key = art.as_ref().map(|a| Arc::as_ptr(a) as usize);
        if key != self.art.as_ref().map(|a| a.0) {
            self.art = art.and_then(|a| Some((key?, self.pop.canvas.as_ref()?.upload(a.width, a.height, &a.pixels)?)));
        }
        self.state = s;
        Do::Paint
    }
    fn on_tick(&mut self, _: &Ctx) -> Do {
        Do::Paint
    }
    fn on_move(&mut self, _: &Ctx, x: f32, y: f32) -> Do {
        let hot = self.hit(x, y).map(|h| h.0);
        if std::mem::replace(&mut self.hot, hot) == hot { Do::Nothing } else { Do::Paint }
    }
    fn on_wheel(&mut self, c: &Ctx, _: f32, _: f32, up: bool) -> Do {
        if self.page != Page::Timer {
            return Do::Nothing;
        }
        self.shift(c, if up { 1 } else { -1 })
    }

    fn on_click(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        let Some((hot, r)) = self.hit(x, y) else { return Do::Nothing };
        let mut timer = c.timer.get();
        match hot {
            Hot::Tab(0) => self.page = Page::Music,
            Hot::Tab(1) => self.page = Page::Timer,
            Hot::Tab(i) => return Do::Open(TABS[i].1),
            Hot::Previous => c.system.send(Cmd::Previous),
            Hot::Play => c.system.send(Cmd::PlayPause),
            Hot::Next => c.system.send(Cmd::Next),
            Hot::Seek => {
                if let Some(m) = &mut self.state.media {
                    (m.at, m.seen) = (((x - r.x) / r.w).clamp(0.0, 1.0) as f64 * m.length, Some(Instant::now()));
                    c.system.send(Cmd::Seek(m.at));
                }
            }
            Hot::Preset(m) => timer = Countdown { left: Duration::from_secs(m * 60), ..Default::default() },
            Hot::Minute(m) => return self.shift(c, m),
            Hot::Start => timer.toggle(),
            Hot::Stop => timer = Countdown::default(),
        }
        if timer != c.timer.replace(timer) { Do::Timer } else { Do::Paint }
    }

    fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = &x.gfx;
        // Only the lower corners are round; the rest disappears above the edge.
        c.clip(rect(-MARGIN, 0.0, WIDTH + 2.0 * MARGIN, height + MARGIN), || {
            let all = rect(0.0, -RADIUS, WIDTH, height + RADIUS);
            c.panel(all, RADIUS, all);
            c.fill(all, RADIUS, rgba(0.0, 0.0, 0.0, 0.38));
        });
        for (hot, r) in self.spots() {
            let hover = self.hot == Some(hot);
            match hot {
                Hot::Tab(i) => {
                    let on = i == self.page as usize;
                    if on || hover {
                        c.fill(r, 16.0, white(if on { 0.20 } else { 0.10 }));
                    }
                    c.icon(g, TABS[i].0, r, 16.0, white(if on { 1.0 } else { 0.7 }));
                }
                Hot::Preset(m) => {
                    c.fill(r, 16.0, white(if hover { 0.20 } else { 0.10 }));
                    c.text(g, &format!("{m} min"), r, 13.5, 600, white(0.92), Align::Center);
                }
                Hot::Minute(m) => {
                    c.fill(r, 16.0, white(if hover { 0.20 } else { 0.10 }));
                    c.text(g, if m > 0 { "+1" } else { "−1" }, r, 13.5, 600, white(0.92), Align::Center);
                }
                Hot::Start | Hot::Stop => {
                    let start = hot == Hot::Start;
                    c.dot(r.x + 25.0, r.y + 25.0, 25.0, white(if start { 0.96 } else { 0.14 } - if hover { 0.08 } else { 0.0 }));
                    let icon = match (start, x.timer.get().running()) {
                        (true, true) => '\u{F8AE}',
                        (true, false) => '\u{F5B0}',
                        _ => '\u{E71A}',
                    };
                    c.icon(g, icon, r, 18.0, if start { INK } else { white(0.95) });
                }
                Hot::Previous | Hot::Play | Hot::Next => {
                    if hover {
                        c.fill(r, 22.0, white(0.14));
                    }
                    let playing = self.state.media.as_ref().is_some_and(|m| m.playing);
                    let icon = match hot {
                        Hot::Previous => '\u{F8AC}',
                        Hot::Next => '\u{F8AD}',
                        _ if playing => '\u{F8AE}',
                        _ => '\u{F5B0}',
                    };
                    c.icon(g, icon, r, 21.0, white(0.97));
                }
                Hot::Seek => {}
            }
        }
        match self.page {
            Page::Music => self.draw_music(g, c),
            Page::Timer => {
                let now = x.timer.get();
                c.dot_text(&now.text(), 28.0, 62.0, 7.2, if now.running() { c.accent } else { white(0.95) });
            }
        }
    }
}

impl Hub {
    fn shift(&self, c: &Ctx, minutes: i64) -> Do {
        let mut now = c.timer.get();
        let left = now.left().as_secs() as i64;
        // Lands on whole minutes unless the timer is running.
        let to = if now.running() { left + minutes * 60 } else { (left / 60 + minutes) * 60 };
        now.set(Duration::from_secs(to.max(60) as u64));
        c.timer.set(now);
        Do::Timer
    }

    fn draw_music(&self, g: &Gfx, c: &Canvas) {
        let pic = rect(26.0, 56.0, 72.0, 72.0);
        let Some(m) = &self.state.media else {
            c.fill(pic, 18.0, white(0.10));
            c.icon(g, '\u{EC4F}', pic, 24.0, white(0.6));
            let r = rect(116.0, 56.0, WIDTH - 150.0, 72.0);
            return c.text(g, t("Nothing is playing"), r, 16.0, 500, white(0.6), Align::Left);
        };
        match &self.art {
            Some((_, b)) => c.picture(b, pic, 18.0, 1.0, true),
            None => {
                c.fill(pic, 18.0, white(0.10));
                c.icon(g, '\u{EC4F}', pic, 24.0, white(0.8));
            }
        }
        let w = WIDTH - 116.0 - 180.0;
        c.text(g, &m.title, rect(116.0, 66.0, w, 28.0), 18.5, 600, white(1.0), Align::Left);
        c.text(g, &m.artist, rect(116.0, 93.0, w, 22.0), 14.5, 400, white(0.62), Align::Left);
        if m.length > 0.0 {
            let at = m.position();
            let clock = |s: f64| format!("{}:{:02}", s as u64 / 60, s as u64 % 60);
            c.text(g, &clock(at), rect(20.0, 136.0, 48.0, 22.0), 12.5, 500, white(0.7), Align::Right);
            c.text(g, &clock(m.length), rect(WIDTH - 68.0, 136.0, 48.0, 22.0), 12.5, 500, white(0.7), Align::Left);
            let bar = rect(76.0, 145.0, WIDTH - 152.0, 4.0);
            c.fill(bar, 2.0, white(0.22));
            c.fill(rect(bar.x, bar.y, (bar.w * (at / m.length) as f32).max(4.0), 4.0), 2.0, white(0.97));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn countdown() {
        let mut c = Countdown::default();
        assert_eq!(c.text(), "25:00");
        c.toggle();
        assert!(c.running() && c.active && !c.over());
        c.toggle();
        assert!(!c.running() && c.left() > Duration::from_secs(1499));
        c = Countdown { left: Duration::ZERO, since: Some(Instant::now()), active: true };
        assert!(c.over());
        assert_eq!(c.text(), "00:00");
    }
}
