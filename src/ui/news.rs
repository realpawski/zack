//! "A new version is here": a small window in the corner that never takes the focus.

use super::gfx::*;
use super::{Ctx, Do, Pop, View};
use crate::engine::{MSG_NEWS, Notify, Target};
use crate::sys::shell;
use crate::text::t;
use crate::update::{self, Version};
use std::sync::{Arc, Mutex};

pub const WIDTH: f32 = 396.0;
pub const HEIGHT: f32 = 148.0;
const PAD: f32 = 20.0;

#[derive(Clone, PartialEq, Debug)]
enum Stage {
    Offer,
    Loading(f32),
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    Update,
    Later,
    Close,
    Page,
}

pub struct News {
    pub pop: Pop,
    pub found: Arc<Mutex<Option<Version>>>,
    stage: Arc<Mutex<Stage>>,
    notify: Notify,
    /// A copy without installation cannot replace itself; it leads to the download page.
    installed: bool,
    hot: Option<Hot>,
}

impl News {
    pub fn new(pop: Pop, notify: Notify) -> News {
        let installed = crate::install::is_installed();
        News { pop, found: Default::default(), stage: Arc::new(Mutex::new(Stage::Offer)), notify, installed, hot: None }
    }

    /// Made-up content for screenshots.
    pub(super) fn demo(&mut self, v: &str) {
        *self.found.lock().unwrap() = Version::parse(v);
        self.installed = true;
    }

    /// A newer version is being downloaded right now.
    pub fn busy(&self) -> bool {
        matches!(*self.stage.lock().unwrap(), Stage::Loading(_))
    }

    fn spots(&self, g: &Gfx) -> Vec<(Hot, Rect)> {
        let y = HEIGHT - 56.0;
        let page = g.measure(t("What’s new"), 13.5, 500) + 20.0;
        let mut v = vec![(Hot::Page, rect(WIDTH - PAD - page + 10.0, y, page, 36.0))];
        v.push((Hot::Close, rect(WIDTH - 44.0, 12.0, 32.0, 32.0)));
        if self.busy() {
            return v;
        }
        let w = g.measure(self.main_label(), 14.0, 600) + 36.0;
        v.push((Hot::Update, rect(PAD, y, w, 36.0)));
        v.push((Hot::Later, rect(PAD + w + 8.0, y, g.measure(t("Later"), 14.0, 600) + 32.0, 36.0)));
        v
    }
    fn main_label(&self) -> &'static str {
        match *self.stage.lock().unwrap() {
            _ if !self.installed => t("Download"),
            Stage::Failed(_) => t("Try again"),
            _ => t("Update now"),
        }
    }
    fn hit(&self, g: &Gfx, x: f32, y: f32) -> Option<Hot> {
        self.spots(g).into_iter().find(|s| s.1.contains(x, y)).map(|s| s.0)
    }

    fn start(&self, v: Version) {
        let (stage, notify) = (self.stage.clone(), self.notify);
        *stage.lock().unwrap() = Stage::Loading(0.0);
        std::thread::spawn(move || {
            let mut shown = 0.0;
            let r = update::install(v, &mut |p| {
                if p - shown > 0.01 {
                    shown = p;
                    *stage.lock().unwrap() = Stage::Loading(p);
                    notify.send(MSG_NEWS);
                }
            });
            // On success the new version is already on its way to replace this one.
            *stage.lock().unwrap() = match r {
                Ok(()) => Stage::Loading(1.0),
                Err(e) => Stage::Failed(e.to_string()),
            };
            notify.send(MSG_NEWS);
        });
    }
}

impl View for News {
    fn pop(&self) -> &Pop {
        &self.pop
    }
    fn pop_mut(&mut self) -> &mut Pop {
        &mut self.pop
    }
    fn height(&self) -> f32 {
        HEIGHT
    }
    fn closed(&mut self) {
        self.hot = None;
        if self.busy() {
            return; // goes on without the window
        }
        *self.stage.lock().unwrap() = Stage::Offer;
        if let Some(v) = self.found.lock().unwrap().take() {
            update::skip(v);
        }
    }
    fn on_news(&mut self, _: &Ctx) -> Do {
        Do::Paint
    }
    fn on_move(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        let hot = self.hit(&c.gfx, x, y);
        if std::mem::replace(&mut self.hot, hot) == hot { Do::Nothing } else { Do::Paint }
    }
    fn on_click(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        let found = *self.found.lock().unwrap();
        let (Some(hot), Some(v)) = (self.hit(&c.gfx, x, y), found) else { return Do::Nothing };
        match hot {
            Hot::Update if self.installed => {
                self.start(v);
                return Do::Paint;
            }
            Hot::Later | Hot::Close => {}
            Hot::Page => {
                shell::open(&Target::Web(v.page()));
                return Do::Nothing;
            }
            Hot::Update => shell::open(&Target::Web(v.page())),
        }
        Do::Close
    }

    fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = &x.gfx;
        let all = rect(0.0, 0.0, WIDTH, height);
        c.panel(all, 26.0, all);
        let tile = rect(PAD, 20.0, 44.0, 44.0);
        c.fill(tile, 14.0, white(0.13));
        let (cx, cy) = (tile.x + 22.0, tile.y + 22.0);
        c.line(g, &[(cx - 8.0, cy - 8.5), (cx + 8.0, cy - 8.5), (cx - 8.0, cy + 8.5), (cx + 8.0, cy + 8.5)], 4.4, white(0.98));

        let v = self.found.lock().unwrap().map_or(String::new(), |v| v.to_string());
        let stage = self.stage.lock().unwrap().clone();
        let left = PAD + 58.0;
        let line = |y: f32, h: f32, s: &str, size: f32, weight: i32, a: f32| {
            c.text(g, s, rect(left, y, WIDTH - left - PAD - 24.0, h), size, weight, white(a), Align::Left);
        };
        let (title, about) = match &stage {
            Stage::Offer => (format!("Zack {v} {}", t("is here")), format!("{} {}", t("You have"), Version::own())),
            Stage::Loading(p) if *p >= 1.0 => (t("Installing …").to_owned(), t("Zack restarts in a moment.").to_owned()),
            Stage::Loading(p) => (t("Downloading …").to_owned(), format!("{:.0} %", p * 100.0)),
            Stage::Failed(e) => (t("The update did not work").to_owned(), format!("{} ({e})", t("Nothing was changed."))),
        };
        line(20.0, 24.0, &title, 16.5, 600, 1.0);
        line(44.0, 20.0, &about, 13.0, 400, 0.62);
        if let Stage::Loading(p) = stage {
            let bar = rect(PAD, HEIGHT - 40.0, 220.0, 4.0);
            c.fill(bar, 2.0, white(0.18));
            c.fill(rect(bar.x, bar.y, (bar.w * p.min(1.0)).max(4.0), 4.0), 2.0, c.accent);
        }
        for (hot, r) in self.spots(g) {
            let hover = self.hot == Some(hot);
            match hot {
                Hot::Update => {
                    c.fill(r, 18.0, white(if hover { 0.85 } else { 0.97 }));
                    c.text(g, self.main_label(), r, 14.0, 600, INK, Align::Center);
                }
                Hot::Later => {
                    c.fill(r, 18.0, white(if hover { 0.2 } else { 0.11 }));
                    c.text(g, t("Later"), r, 14.0, 600, white(0.92), Align::Center);
                }
                Hot::Close => {
                    if hover {
                        c.fill(r, 16.0, white(0.14));
                    }
                    c.icon(g, '\u{E8BB}', r, 10.0, white(if hover { 0.95 } else { 0.6 }));
                }
                Hot::Page => c.text(g, t("What’s new"), r, 13.5, 500, white(if hover { 0.95 } else { 0.6 }), Align::Center),
            }
        }
    }
}
