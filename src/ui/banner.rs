//! What a program has just said, for a few seconds at the top of the screen: at the edge, or below
//! the hub while that is open. Never takes the focus.

use super::gfx::*;
use super::pictures::Pictures;
use super::{Act, Ctx, Do, Pop, View};
use crate::engine::{Image, Notify};
use crate::sys::notes::{Note, Said};
use std::time::{Duration, Instant};

pub const WIDTH: f32 = 440.0;
pub const HEIGHT: f32 = MOST as f32 * (ROW + LINE);
/// More than this nobody reads in passing; the rest is in the notification centre.
const MOST: usize = 3;
const ROW: f32 = 68.0;
const LINE: f32 = 18.0;
const TEXT: f32 = 13.5;
const LEFT: f32 = 72.0;
const WIDE: f32 = WIDTH - LEFT - 48.0;

const STAY: Duration = Duration::from_secs(7);
/// How long it stays after the mouse has left.
const LINGER: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    Row(usize),
    Close(usize),
}

struct Entry {
    note: Note,
    title: String,
    lines: [String; 2],
    until: Instant,
}
impl Entry {
    fn height(&self) -> f32 {
        ROW + if self.lines[1].is_empty() { 0.0 } else { LINE }
    }
}

pub struct Banner {
    pub pop: Pop,
    /// The newest is on top.
    list: Vec<Entry>,
    pictures: Pictures,
    hot: Option<Hot>,
    /// Nothing disappears or moves under the mouse.
    pub held: bool,
}

/// Where the picture of an app is.
fn picture(n: &Note) -> String {
    format!("shell:AppsFolder\\{}", n.app)
}

/// Splits a text into what fits on the first line and the rest.
fn wrap(s: &str, fits: impl Fn(&str) -> bool) -> [String; 2] {
    if fits(s) {
        return [s.to_owned(), String::new()];
    }
    let cut = s.match_indices(' ').map(|x| x.0).take_while(|i| fits(&s[..*i])).last();
    // A single long word is cut off at the end of the line.
    cut.map_or_else(|| [s.to_owned(), String::new()], |i| [s[..i].to_owned(), s[i + 1..].to_owned()])
}

impl Banner {
    pub fn new(pop: Pop, n: Notify) -> Banner {
        Banner { pop, list: vec![], pictures: Pictures::new(n, 80), hot: None, held: false }
    }

    pub fn add(&mut self, g: &Gfx, new: Vec<Said>) {
        for s in new {
            let text = if s.text.is_empty() { s.note.name.clone() } else { s.text };
            let lines = wrap(&text, |l| g.measure(l, TEXT, 400) <= WIDE);
            self.pictures.want([picture(&s.note).as_str()].into_iter());
            self.list.insert(0, Entry { note: s.note, title: s.title, lines, until: Instant::now() + STAY });
        }
        self.list.truncate(MOST);
        self.hot = None;
    }

    /// Made-up content for screenshots.
    pub(super) fn demo(&mut self, g: &Gfx, list: &[(&str, &str, Image)]) {
        for (title, text, i) in list.iter().rev() {
            let note = Note { id: 0, app: (*title).into(), name: String::new() };
            self.pictures.put(&picture(&note), self.pop.canvas.as_ref(), i);
            self.add(g, vec![Said { note, title: (*title).into(), text: (*text).into() }]);
        }
    }

    fn rows(&self) -> impl Iterator<Item = (usize, &Entry, Rect)> {
        let mut y = 0.0;
        self.list.iter().enumerate().map(move |(i, e)| {
            let r = rect(0.0, y, WIDTH, e.height());
            y += r.h;
            (i, e, r)
        })
    }
    fn cross(r: Rect) -> Rect {
        rect(r.right() - 42.0, r.y + 10.0, 30.0, 30.0)
    }
    fn hit(&self, x: f32, y: f32) -> Option<Hot> {
        self.rows().find(|r| r.2.contains(x, y)).map(|(i, _, r)| if Self::cross(r).contains(x, y) { Hot::Close(i) } else { Hot::Row(i) })
    }
}

impl View for Banner {
    fn pop(&self) -> &Pop {
        &self.pop
    }
    fn pop_mut(&mut self) -> &mut Pop {
        &mut self.pop
    }
    fn height(&self) -> f32 {
        self.list.iter().map(Entry::height).sum()
    }
    fn closed(&mut self) {
        self.list.clear();
        self.pictures.clear();
        (self.hot, self.held) = (None, false);
    }
    fn on_news(&mut self, _: &Ctx) -> Do {
        if self.pictures.take(self.pop.canvas.as_ref()) { Do::Paint } else { Do::Nothing }
    }
    fn on_tick(&mut self, _: &Ctx) -> Do {
        let (now, before) = (Instant::now(), self.list.len());
        if !self.held {
            self.list.retain(|e| e.until > now);
        }
        match self.list.len() {
            0 => Do::Close,
            n if n != before => Do::Paint,
            _ => Do::Nothing,
        }
    }
    fn on_move(&mut self, _: &Ctx, x: f32, y: f32) -> Do {
        let hot = self.hit(x, y);
        let held = std::mem::replace(&mut self.held, hot.is_some());
        if held && !self.held {
            let least = Instant::now() + LINGER;
            self.list.iter_mut().for_each(|e| e.until = e.until.max(least));
        }
        if std::mem::replace(&mut self.hot, hot) == hot { Do::Nothing } else { Do::Paint }
    }
    fn on_click(&mut self, _: &Ctx, x: f32, y: f32) -> Do {
        match self.hit(x, y) {
            Some(Hot::Row(i)) => Do::Act(Act::Sender(self.list[i].note.clone())),
            Some(Hot::Close(i)) => {
                self.list.remove(i);
                self.hot = self.hit(x, y);
                if self.list.is_empty() { Do::Close } else { Do::Paint }
            }
            None => Do::Nothing,
        }
    }

    fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = &x.gfx;
        let all = rect(0.0, 0.0, WIDTH, height);
        c.panel(all, 24.0, all);
        c.fill(all, 24.0, rgba(0.0, 0.0, 0.0, 0.46));
        // Rows that are still growing into view end at the lower edge.
        c.clip(all, || {
            for (i, e, r) in self.rows() {
                let over = matches!(self.hot, Some(Hot::Row(n) | Hot::Close(n)) if n == i);
                if over {
                    c.fill(rect(r.x + 6.0, r.y + 6.0, r.w - 12.0, r.h - 12.0), 18.0, white(0.08));
                }
                if i > 0 {
                    c.fill(rect(LEFT, r.y, WIDTH - LEFT - 22.0, 1.0), 0.0, white(0.10));
                }
                let pic = rect(20.0, r.y + (r.h - 36.0) / 2.0, 36.0, 36.0);
                match self.pictures.get(&picture(&e.note)) {
                    Some(b) => c.icon_picture(b, pic),
                    None => {
                        c.fill(pic, 12.0, white(0.13));
                        c.icon(g, '\u{EA8F}', pic, 17.0, white(0.9));
                    }
                }
                c.text(g, &e.title, rect(LEFT, r.y + 13.0, WIDE, 22.0), 15.0, 600, white(1.0), Align::Left);
                for (n, l) in e.lines.iter().enumerate() {
                    let line = rect(LEFT, r.y + 34.0 + n as f32 * LINE, WIDE, 20.0);
                    c.text(g, l, line, TEXT, 400, white(0.72), Align::Left);
                }
                let (cross, on) = (Self::cross(r), self.hot == Some(Hot::Close(i)));
                if on {
                    c.fill(cross, 15.0, white(0.16));
                }
                if over {
                    c.icon(g, '\u{E8BB}', cross, 9.5, white(if on { 0.98 } else { 0.66 }));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_texts_take_two_lines() {
        let to = |n: usize| move |s: &str| s.chars().count() <= n;
        assert_eq!(wrap("short", to(9)), ["short", ""]);
        assert_eq!(wrap("one two three four", to(9)), ["one two", "three four"]);
        assert_eq!(wrap("überüberüber", to(5)), ["überüberüber", ""]);
        assert_eq!(wrap("", to(5)), ["", ""]);
    }
}
