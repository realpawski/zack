//! A board for ideas: draw, write, and drop pictures on it.

use super::field::{Edit, Field};
use super::gfx::*;
use super::pictures::{Pictures, is_picture};
use super::{Ctx, Do, Pop, View};
use crate::config;
use crate::engine::{Image, Notify};
use crate::sys::shell;
use crate::text::t;

pub const WIDTH: f32 = 1040.0;
pub const HEIGHT: f32 = 680.0;
const HEAD: f32 = 62.0;
const FILE: &str = "board.txt";
const TEXT: f32 = 24.0;

const COLORS: [Color; 5] = [
    rgba(0.97, 0.97, 0.97, 1.0),
    rgba(1.0, 0.86, 0.38, 1.0),
    rgba(1.0, 0.42, 0.44, 1.0),
    rgba(0.45, 0.88, 0.95, 1.0),
    rgba(0.55, 0.90, 0.56, 1.0),
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    Select,
    Pen,
    Box,
    Oval,
    Arrow,
    Note,
    Text,
}
const TOOLS: [Tool; 7] = [Tool::Select, Tool::Pen, Tool::Box, Tool::Oval, Tool::Arrow, Tool::Note, Tool::Text];

#[derive(Clone, PartialEq, Debug)]
enum Shape {
    Pen(Vec<(f32, f32)>),
    Box(Rect),
    Oval(Rect),
    /// From here to there.
    Arrow((f32, f32), (f32, f32)),
    Note(Rect, String),
    Text(Rect, String),
    Picture(Rect, String),
}

#[derive(Clone, PartialEq, Debug)]
struct Item {
    color: usize,
    shape: Shape,
}

impl Item {
    fn bounds(&self) -> Rect {
        match &self.shape {
            Shape::Box(r) | Shape::Oval(r) | Shape::Note(r, _) | Shape::Text(r, _) | Shape::Picture(r, _) => *r,
            Shape::Arrow(a, b) => around(&[*a, *b]),
            Shape::Pen(p) => around(p),
        }
    }
    fn shift(&mut self, dx: f32, dy: f32) {
        let go = |p: &mut (f32, f32)| *p = (p.0 + dx, p.1 + dy);
        match &mut self.shape {
            Shape::Box(r) | Shape::Oval(r) | Shape::Note(r, _) | Shape::Text(r, _) | Shape::Picture(r, _) => {
                (r.x, r.y) = (r.x + dx, r.y + dy)
            }
            Shape::Arrow(a, b) => {
                go(a);
                go(b);
            }
            Shape::Pen(p) => p.iter_mut().for_each(go),
        }
    }
    /// Drags the lower right corner. Pictures keep their proportions.
    fn resize(&mut self, x: f32, y: f32) {
        match &mut self.shape {
            Shape::Picture(r, _) => {
                let k = ((x - r.x) / r.w).max(0.05).max(40.0 / r.w);
                (r.w, r.h) = (r.w * k, r.h * k);
            }
            Shape::Box(r) | Shape::Oval(r) | Shape::Note(r, _) => (r.w, r.h) = ((x - r.x).max(24.0), (y - r.y).max(24.0)),
            _ => {}
        }
    }
    fn resizable(&self) -> bool {
        matches!(self.shape, Shape::Box(_) | Shape::Oval(_) | Shape::Note(..) | Shape::Picture(..))
    }
    fn words(&mut self) -> Option<&mut String> {
        match &mut self.shape {
            Shape::Note(_, s) | Shape::Text(_, s) => Some(s),
            _ => None,
        }
    }
}

fn around(p: &[(f32, f32)]) -> Rect {
    let min = p.iter().fold((f32::MAX, f32::MAX), |m, p| (m.0.min(p.0), m.1.min(p.1)));
    let max = p.iter().fold((f32::MIN, f32::MIN), |m, p| (m.0.max(p.0), m.1.max(p.1)));
    rect(min.0, min.1, max.0 - min.0, max.1 - min.1)
}

fn parse(s: &str) -> Vec<Item> {
    let line = |l: &str| {
        let mut p = l.splitn(4, '\t');
        let (kind, color) = (p.next()?, p.next()?.parse::<usize>().ok()? % COLORS.len());
        let n: Vec<f32> = p.next()?.split(' ').map(str::parse).collect::<Result<_, _>>().ok()?;
        if n.iter().any(|x| !x.is_finite()) {
            return None;
        }
        let words = p.next().unwrap_or("").to_owned();
        let r = || (n.len() == 4).then(|| rect(n[0], n[1], n[2], n[3]));
        let shape = match kind {
            "pen" if n.len() >= 2 => Shape::Pen(n.chunks_exact(2).map(|c| (c[0], c[1])).collect()),
            "box" => Shape::Box(r()?),
            "oval" => Shape::Oval(r()?),
            "arrow" if n.len() == 4 => Shape::Arrow((n[0], n[1]), (n[2], n[3])),
            "note" => Shape::Note(r()?, words),
            "text" => Shape::Text(r()?, words),
            "picture" => Shape::Picture(r()?, words),
            _ => return None,
        };
        Some(Item { color, shape })
    };
    s.lines().filter_map(line).collect()
}

fn render(items: &[Item]) -> String {
    let nums = |n: &[f32]| n.iter().map(|x| format!("{x:.1}")).collect::<Vec<_>>().join(" ");
    let line = |i: &Item| {
        let of = |r: &Rect| nums(&[r.x, r.y, r.w, r.h]);
        let (kind, n, words) = match &i.shape {
            Shape::Pen(p) => ("pen", nums(&p.iter().flat_map(|p| [p.0, p.1]).collect::<Vec<_>>()), ""),
            Shape::Box(r) => ("box", of(r), ""),
            Shape::Oval(r) => ("oval", of(r), ""),
            Shape::Arrow(a, b) => ("arrow", nums(&[a.0, a.1, b.0, b.1]), ""),
            Shape::Note(r, s) => ("note", of(r), s.as_str()),
            Shape::Text(r, s) => ("text", of(r), s.as_str()),
            Shape::Picture(r, s) => ("picture", of(r), s.as_str()),
        };
        format!("{kind}\t{}\t{n}\t{}\n", i.color, words.replace(['\n', '\r', '\t'], " "))
    };
    items.iter().map(line).collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    Close,
    Tool(usize),
    Color(usize),
    Undo,
}

enum Drag {
    /// Drawing a new item from this corner.
    New((f32, f32)),
    Move((f32, f32)),
    Resize,
}

pub struct Board {
    pub pop: Pop,
    items: Vec<Item>,
    past: Vec<Vec<Item>>,
    tool: Tool,
    color: usize,
    selected: Option<usize>,
    editing: Option<(usize, Field)>,
    drag: Option<Drag>,
    pictures: Pictures,
    hot: Option<Hot>,
}

impl Board {
    pub fn new(pop: Pop, notify: Notify) -> Board {
        Board {
            pop,
            items: vec![],
            past: vec![],
            tool: Tool::Pen,
            color: 0,
            selected: None,
            editing: None,
            drag: None,
            pictures: Pictures::new(notify, 768),
            hot: None,
        }
    }

    /// Made-up content for screenshots.
    pub(super) fn demo(&mut self, s: &str, art: &dyn Fn(u32) -> Image) {
        self.items = parse(s);
        self.pictures.put("a", self.pop.canvas.as_ref(), &art(2));
    }

    fn save(&self) {
        let _ = config::write_file(FILE, &render(&self.items));
    }
    fn remember(&mut self) {
        self.past.push(self.items.clone());
        if self.past.len() > 60 {
            self.past.remove(0);
        }
    }
    fn wanted(&mut self) {
        let of = |i: &Item| if let Shape::Picture(_, p) = &i.shape { Some(p.clone()) } else { None };
        let list: Vec<String> = self.items.iter().filter_map(of).collect();
        self.pictures.want(list.iter().map(String::as_str));
    }

    fn commit(&mut self, g: Option<&Gfx>) {
        let Some((i, f)) = self.editing.take() else { return };
        let text = f.text.trim().to_owned();
        if text.is_empty() {
            self.items.remove(i);
            self.selected = None;
        } else {
            if let (Shape::Text(r, _), Some(g)) = (&mut self.items[i].shape, g) {
                (r.w, r.h) = (g.measure(&text, TEXT, 600) + 8.0, TEXT * 1.5);
            }
            if let Some(w) = self.items[i].words() {
                *w = text;
            }
        }
        self.save();
    }

    fn spots() -> Vec<(Hot, Rect)> {
        let mut v = vec![(Hot::Close, rect(WIDTH - 54.0, 14.0, 36.0, 36.0)), (Hot::Undo, rect(WIDTH - 98.0, 14.0, 36.0, 36.0))];
        let x = WIDTH / 2.0 - 256.0;
        v.extend((0..TOOLS.len()).map(|i| (Hot::Tool(i), rect(x + 8.0 + i as f32 * 44.0, HEIGHT - 66.0, 40.0, 40.0))));
        v.extend((0..COLORS.len()).map(|i| (Hot::Color(i), rect(x + 334.0 + i as f32 * 34.0, HEIGHT - 62.0, 32.0, 32.0))));
        v
    }
    fn hit(x: f32, y: f32) -> Option<Hot> {
        Self::spots().into_iter().find(|s| s.1.contains(x, y)).map(|s| s.0)
    }
    fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        self.items.iter().rposition(|i| i.bounds().inset(-6.0).contains(x, y))
    }
    fn handle(r: Rect) -> Rect {
        rect(r.right() - 9.0, r.bottom() - 9.0, 18.0, 18.0)
    }

    fn undo(&mut self) {
        self.editing = None;
        if let Some(p) = self.past.pop() {
            self.items = p;
            self.selected = None;
            self.save();
            self.wanted();
        }
    }

    fn add_pictures(&mut self, files: Vec<String>, x: f32, y: f32) -> Do {
        let files: Vec<String> = files.into_iter().filter(|f| is_picture(f)).collect();
        if files.is_empty() {
            return Do::Nothing;
        }
        self.commit(None);
        self.remember();
        for (n, f) in files.into_iter().enumerate() {
            let d = n as f32 * 26.0;
            // The real proportions follow as soon as the picture is loaded.
            let r = rect((x - 120.0 + d).max(20.0), (y - 80.0 + d).max(HEAD), 240.0, 0.0);
            self.items.push(Item { color: 0, shape: Shape::Picture(r, f) });
        }
        self.selected = Some(self.items.len() - 1);
        self.tool = Tool::Select;
        self.wanted();
        self.save();
        Do::Paint
    }
}

impl View for Board {
    fn pop(&self) -> &Pop {
        &self.pop
    }
    fn pop_mut(&mut self) -> &mut Pop {
        &mut self.pop
    }
    fn height(&self) -> f32 {
        HEIGHT
    }
    fn opened(&mut self, _: &Ctx) {
        self.items = std::fs::read_to_string(config::user_dir().join(FILE)).map(|s| parse(&s)).unwrap_or_default();
        self.past.clear();
        self.wanted();
    }
    fn closed(&mut self) {
        self.commit(None);
        self.pictures.clear();
        (self.drag, self.hot, self.selected) = (None, None, None);
    }
    fn on_news(&mut self, _: &Ctx) -> Do {
        if !self.pictures.take(self.pop.canvas.as_ref()) {
            return Do::Nothing;
        }
        for i in &mut self.items {
            if let Shape::Picture(r, p) = &mut i.shape
                && let Some(b) = self.pictures.get(p).filter(|_| r.h <= 0.0)
            {
                // SAFETY: plain COM call.
                let s = unsafe { b.GetSize() };
                r.h = r.w * s.height / s.width.max(1.0);
            }
        }
        Do::Paint
    }
    fn typing(&self) -> bool {
        self.editing.is_some()
    }
    fn draggable(&self, x: f32, y: f32) -> bool {
        y < HEAD - 8.0 && x < WIDTH - 110.0
    }

    fn on_key(&mut self, c: &Ctx, vk: u32, ctrl: bool, _: bool) -> Do {
        let hwnd = self.pop.hwnd;
        match (vk, &mut self.editing) {
            (0x1B | 0x0D, Some(_)) => self.commit(Some(&c.gfx)),
            (_, Some((_, f))) => {
                if f.key(hwnd, vk, ctrl) == Edit::No {
                    return Do::Nothing;
                }
            }
            (0x1B, None) if self.selected.take().is_some() => {}
            (0x1B, None) => return Do::Close,
            (0x5A, None) if ctrl => self.undo(),
            (0x56, None) if ctrl => return self.add_pictures(shell::paste_files(hwnd), WIDTH / 2.0, HEIGHT / 2.0),
            (0x2E | 0x08, None) if self.selected.is_some() => {
                self.remember();
                self.items.remove(self.selected.take().unwrap());
                self.save();
            }
            _ => return Do::Nothing,
        }
        Do::Paint
    }
    fn on_char(&mut self, _: &Ctx, ch: char) -> Do {
        match &mut self.editing {
            Some((_, f)) if !ch.is_control() => f.insert(ch.encode_utf8(&mut [0; 4])),
            _ => return Do::Nothing,
        }
        Do::Paint
    }

    fn on_click(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        if let Some(hot) = Self::hit(x, y) {
            self.commit(Some(&c.gfx));
            match hot {
                Hot::Close => return Do::Close,
                Hot::Undo => self.undo(),
                Hot::Tool(i) => (self.tool, self.selected) = (TOOLS[i], None),
                Hot::Color(i) => {
                    self.color = i;
                    if let Some(s) = self.selected {
                        self.remember();
                        self.items[s].color = i;
                        self.save();
                    }
                }
            }
            return Do::Paint;
        }
        let was_editing = self.editing.is_some();
        self.commit(Some(&c.gfx));
        if y < HEAD {
            return Do::Paint;
        }
        if self.tool == Tool::Select {
            if let Some(s) = self.selected.filter(|s| self.items[*s].resizable())
                && Self::handle(self.items[s].bounds()).contains(x, y)
            {
                self.remember();
                self.drag = Some(Drag::Resize);
                return Do::Paint;
            }
            let hit = self.item_at(x, y);
            // A second click on words edits them.
            if let Some(i) = hit.filter(|_| hit == self.selected && !was_editing)
                && let Some(w) = self.items[i].words().cloned()
            {
                self.remember();
                self.editing = Some((i, Field::new(&w)));
                return Do::Paint;
            }
            self.selected = hit;
            if hit.is_some() {
                self.remember();
                self.drag = Some(Drag::Move((x, y)));
            }
            return Do::Paint;
        }
        if was_editing {
            return Do::Paint;
        }
        self.remember();
        let r = rect(x, y, 0.0, 0.0);
        let shape = match self.tool {
            Tool::Pen => Shape::Pen(vec![(x, y)]),
            Tool::Box => Shape::Box(r),
            Tool::Oval => Shape::Oval(r),
            Tool::Arrow => Shape::Arrow((x, y), (x, y)),
            Tool::Note => Shape::Note(rect(x - 20.0, y - 20.0, 210.0, 130.0), String::new()),
            _ => Shape::Text(rect(x, y - TEXT * 0.75, 300.0, TEXT * 1.5), String::new()),
        };
        self.items.push(Item { color: self.color, shape });
        if matches!(self.tool, Tool::Note | Tool::Text) {
            self.editing = Some((self.items.len() - 1, Field::default()));
        } else {
            self.drag = Some(Drag::New((x, y)));
        }
        Do::Paint
    }

    fn on_move(&mut self, _: &Ctx, x: f32, y: f32) -> Do {
        let (cx, cy) = (x.clamp(8.0, WIDTH - 8.0), y.clamp(HEAD, HEIGHT - 8.0));
        match &mut self.drag {
            Some(Drag::New(from)) => {
                let Some(i) = self.items.last_mut() else { return Do::Nothing };
                match &mut i.shape {
                    Shape::Pen(p) => {
                        let l = p[p.len() - 1];
                        if (l.0 - cx).abs() + (l.1 - cy).abs() < 2.0 {
                            return Do::Nothing;
                        }
                        p.push((cx, cy));
                    }
                    Shape::Box(r) | Shape::Oval(r) => *r = around(&[*from, (cx, cy)]),
                    Shape::Arrow(_, to) => *to = (cx, cy),
                    _ => {}
                }
                Do::Paint
            }
            Some(Drag::Move(last)) => {
                let d = (cx - last.0, cy - last.1);
                *last = (cx, cy);
                if let Some(s) = self.selected {
                    self.items[s].shift(d.0, d.1);
                }
                Do::Paint
            }
            Some(Drag::Resize) => {
                if let Some(s) = self.selected {
                    self.items[s].resize(cx, cy);
                }
                Do::Paint
            }
            None => {
                let hot = Self::hit(x, y);
                if std::mem::replace(&mut self.hot, hot) == hot { Do::Nothing } else { Do::Paint }
            }
        }
    }

    fn on_release(&mut self, _: &Ctx, _: f32, _: f32) -> Do {
        let Some(d) = self.drag.take() else { return Do::Nothing };
        if let Drag::New(_) = d {
            // A click without a movement draws nothing, except for a dot with the pen.
            let b = self.items.last().map(|i| (i.bounds(), matches!(i.shape, Shape::Pen(_))));
            if b.is_some_and(|(r, pen)| !pen && r.w + r.h < 8.0) {
                self.items.pop();
            }
        }
        if self.past.last() == Some(&self.items) {
            self.past.pop(); // nothing happened, so there is nothing to undo
        } else {
            self.save();
        }
        Do::Paint
    }

    fn on_drop(&mut self, _: &Ctx, files: Vec<String>, x: f32, y: f32) -> Do {
        self.add_pictures(files, x, y)
    }

    fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = &x.gfx;
        let all = rect(0.0, 0.0, WIDTH, height);
        c.panel(all, 30.0, all);
        for i in 1..(WIDTH / 40.0) as i32 {
            c.fill(rect(i as f32 * 40.0, HEAD, 1.0, height - HEAD - 14.0), 0.0, white(if i % 4 == 0 { 0.09 } else { 0.04 }));
        }
        for i in 0..((height - HEAD) / 40.0) as i32 {
            c.fill(rect(14.0, HEAD + i as f32 * 40.0, WIDTH - 28.0, 1.0), 0.0, white(if i % 4 == 0 { 0.09 } else { 0.04 }));
        }
        c.text(g, t("Board"), rect(28.0, 12.0, 300.0, 40.0), 21.0, 600, white(1.0), Align::Left);
        if self.items.is_empty() {
            let r = rect(0.0, height / 2.0 - 60.0, WIDTH, 60.0);
            c.text(g, t("Draw something, or drop pictures here"), r, 19.0, 500, white(0.4), Align::Center);
        }
        c.clip(rect(1.0, HEAD, WIDTH - 2.0, height - HEAD - 2.0), || {
            for (i, item) in self.items.iter().enumerate() {
                let edit = self.editing.as_ref().filter(|e| e.0 == i).map(|e| &e.1);
                self.draw_item(x, c, item, edit);
            }
            if let Some(i) = self.selected.and_then(|s| self.items.get(s)) {
                let r = i.bounds();
                c.stroke(r.inset(-5.0), 8.0, c.accent, 1.3);
                if i.resizable() {
                    c.dot(r.right() + 1.0, r.bottom() + 1.0, 6.5, c.accent);
                }
            }
        });
        let bar = rect(WIDTH / 2.0 - 256.0, HEIGHT - 74.0, 512.0, 56.0);
        c.fill(bar, 28.0, rgba(0.05, 0.06, 0.08, 0.86));
        c.stroke(bar.inset(0.5), 27.5, white(0.13), 1.0);
        c.fill(rect(bar.x + 322.0, bar.y + 16.0, 1.0, 24.0), 0.0, white(0.16));
        for (hot, r) in Self::spots() {
            let hover = self.hot == Some(hot);
            match hot {
                Hot::Color(i) => {
                    let (x, y) = (r.x + 16.0, r.y + 16.0);
                    if i == self.color {
                        c.ellipse(rect(x - 13.0, y - 13.0, 26.0, 26.0), white(0.9), Some(1.6));
                    }
                    c.dot(x, y, if hover { 10.0 } else { 8.5 }, COLORS[i]);
                }
                Hot::Tool(i) => {
                    let on = TOOLS[i] == self.tool;
                    if on || hover {
                        c.fill(r, 20.0, white(if on { 0.95 } else { 0.14 }));
                    }
                    let ink = if on { INK } else { white(0.88) };
                    let mid = rect(r.x + 12.0, r.y + 12.0, 16.0, 16.0);
                    match TOOLS[i] {
                        Tool::Select => c.icon(g, '\u{E8B0}', r, 16.0, ink),
                        Tool::Pen => c.icon(g, '\u{E70F}', r, 16.0, ink),
                        Tool::Box => c.stroke(mid, 4.0, ink, 1.7),
                        Tool::Oval => c.ellipse(mid, ink, Some(1.7)),
                        Tool::Arrow => arrow(c, g, (mid.x, mid.bottom()), (mid.right(), mid.y), 1.7, 7.0, ink),
                        Tool::Note => c.icon(g, '\u{E70B}', r, 16.0, ink),
                        Tool::Text => c.icon(g, '\u{E8D2}', r, 16.0, ink),
                    }
                }
                Hot::Close | Hot::Undo => {
                    if hover {
                        c.fill(r, 18.0, white(0.14));
                    }
                    let dim = hot == Hot::Undo && self.past.is_empty();
                    c.icon(
                        g,
                        if hot == Hot::Close { '\u{E8BB}' } else { '\u{E7A7}' },
                        r,
                        if hot == Hot::Close { 11.0 } else { 15.0 },
                        white(if dim { 0.3 } else { 0.85 }),
                    );
                }
            }
        }
    }
}

fn arrow(c: &Canvas, g: &Gfx, a: (f32, f32), b: (f32, f32), width: f32, head: f32, color: Color) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt().max(0.01);
    let (ux, uy) = (dx / len, dy / len);
    let side = |s: f32| (b.0 - ux * head - uy * head * 0.62 * s, b.1 - uy * head + ux * head * 0.62 * s);
    c.line(g, &[a, b], width, color);
    c.line(g, &[side(1.0), b, side(-1.0)], width, color);
}

impl Board {
    fn draw_item(&self, x: &Ctx, c: &Canvas, i: &Item, edit: Option<&Field>) {
        let g = &x.gfx;
        let color = COLORS[i.color];
        match &i.shape {
            Shape::Pen(p) => c.line(g, p, 4.0, color),
            Shape::Box(r) => {
                c.fill(*r, 16.0, rgba(color.r, color.g, color.b, 0.12));
                c.stroke(*r, 16.0f32.min(r.w / 2.0).min(r.h / 2.0), color, 4.0);
            }
            Shape::Oval(r) => {
                c.ellipse(*r, rgba(color.r, color.g, color.b, 0.12), None);
                c.ellipse(*r, color, Some(4.0));
            }
            Shape::Arrow(a, b) => arrow(c, g, *a, *b, 4.0, 18.0, color),
            Shape::Note(r, s) => {
                c.fill(*r, 14.0, color);
                let inner = r.inset(14.0);
                match edit {
                    Some(f) => {
                        c.fill(rect(r.x + 8.0, r.y + 10.0, r.w - 16.0, 34.0), 9.0, rgba(0.05, 0.06, 0.08, 0.88));
                        f.draw(c, g, rect(r.x + 14.0, r.y + 10.0, r.w - 28.0, 34.0), 16.0, t("Write a note"), x.caret_on.get());
                    }
                    None => c.clip(inner, || c.block(g, s, inner, 18.0, 600, INK)),
                }
            }
            Shape::Text(r, s) => match edit {
                Some(f) => f.draw(c, g, rect(r.x, r.y, (WIDTH - r.x - 20.0).max(80.0), r.h), TEXT, t("Write something"), x.caret_on.get()),
                None => c.text(g, s, rect(r.x, r.y, r.w + 20.0, r.h), TEXT, 600, color, Align::Left),
            },
            Shape::Picture(r, p) => {
                let r = if r.h <= 0.0 { rect(r.x, r.y, r.w, 150.0) } else { *r };
                match self.pictures.get(p) {
                    Some(b) => c.picture(b, r, 14.0, 1.0, true),
                    None => {
                        c.fill(r, 14.0, white(0.10));
                        c.icon(g, '\u{E8B9}', r, 24.0, white(0.5));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn items_survive_a_restart() {
        let items = vec![
            Item { color: 1, shape: Shape::Pen(vec![(1.0, 2.0), (3.5, 4.0)]) },
            Item { color: 0, shape: Shape::Box(rect(1.0, 2.0, 30.0, 40.0)) },
            Item { color: 2, shape: Shape::Arrow((1.0, 2.0), (3.0, 4.0)) },
            Item { color: 4, shape: Shape::Note(rect(1.0, 2.0, 30.0, 40.0), "lamp that looks like the moon".into()) },
            Item { color: 0, shape: Shape::Picture(rect(1.0, 2.0, 30.0, 40.0), r"C:\new b\c.png".into()) },
        ];
        assert_eq!(parse(&render(&items)), items);
        assert!(parse("box\t0\t1 2\t\npen\tx\t1 2\nbox\t0\tNaN 1 2 3\t").is_empty());
    }
}
