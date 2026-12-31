//! The search window.

use super::field::{Edit, Field};
use super::gfx::*;
use super::{Ctx, Do, Pop, View, Which};
use crate::engine::{MAX_ROWS, Results, Row, Target};
use crate::index::{Filter, Kind};
use crate::sys::shell;
use crate::text::{decimal, number, t};
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;

pub const WIDTH: f32 = 760.0;
const BAR: f32 = 66.0;
const CHIPS: f32 = 50.0;
const ROW: f32 = 58.0;
const VISIBLE: usize = 7;
const FOOT: f32 = 40.0;
pub const HEIGHT: f32 = BAR + CHIPS + ROW * VISIBLE as f32 + FOOT;
const RADIUS: f32 = 28.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    Chip(usize),
    Row(usize),
    Folder(usize),
    Copy(usize),
    Settings,
}

pub struct Search {
    pub pop: Pop,
    field: Field,
    filter: usize,
    results: Results,
    selected: usize,
    scroll: usize,
    hot: Option<Hot>,
    images: HashMap<String, Option<ID2D1Bitmap>>,
    copied: Option<usize>,
}

impl Search {
    pub fn new(pop: Pop) -> Search {
        Search {
            pop,
            field: Field::default(),
            filter: 0,
            results: Results::default(),
            selected: 0,
            scroll: 0,
            hot: None,
            images: HashMap::new(),
            copied: None,
        }
    }

    fn reset(&mut self) {
        self.field = Field::default();
        self.filter = 0;
        self.results = Results::default();
        (self.selected, self.scroll, self.hot, self.copied) = (0, 0, None, None);
        self.images.clear();
    }

    /// Made-up content for screenshots.
    pub(super) fn demo(&mut self, text: &str, results: Results) {
        self.field = Field::new(text);
        self.results = results;
    }

    fn expanded(&self) -> bool {
        !self.field.text.trim().is_empty()
    }
    fn current_height(&self) -> f32 {
        if self.expanded() { HEIGHT } else { BAR }
    }

    fn ask(&mut self, c: &Ctx) {
        (self.selected, self.scroll, self.copied) = (0, 0, None);
        if self.expanded() {
            c.engine.query(&self.field.text, Filter::ALL[self.filter]);
        } else {
            self.results = Results::default();
        }
    }

    /// Same question again because files changed in the meantime.
    pub fn refresh(&self, c: &Ctx) {
        if self.expanded() {
            c.engine.query(&self.field.text, Filter::ALL[self.filter]);
        }
    }

    pub fn on_results(&mut self, c: &Ctx, mut r: Results) {
        if r.query != self.field.text {
            return; // typed on in the meantime, newer results are on their way
        }
        let q = r.query.trim();
        r.rows.push(Row {
            title: q.to_owned(),
            sub: t("Search the web").into(),
            kind: Kind::File,
            target: Target::Web(format!("{}{}", c.config.web_search, shell::url_encode(q))),
        });
        let keep = self.results.rows.get(self.selected).map(|r| r.target.clone()).filter(|_| self.selected > 0);
        self.selected = keep.and_then(|k| r.rows.iter().position(|r| r.target == k)).unwrap_or(0);
        self.results = r;
        self.scroll_to_selection();
        self.want_images(c);
    }

    fn want_images(&self, c: &Ctx) {
        let rows = self.results.rows.iter().skip(self.scroll).take(VISIBLE + 3);
        let list = rows
            .filter(|r| match &r.target {
                Target::App(k) | Target::File(k) => !self.images.contains_key(k),
                Target::Web(_) | Target::Tool(_) => false,
            })
            .map(|r| (r.target.clone(), r.kind))
            .collect();
        c.engine.want_images(list);
    }

    pub fn on_images(&mut self, c: &Ctx) {
        for (k, i) in c.engine.take_images() {
            let b = i.and_then(|i| self.pop.canvas.as_ref()?.upload(i.width, i.height, &i.pixels));
            self.images.insert(k, b);
        }
        for gone in c.engine.take_missing() {
            if let Some(i) = self.results.rows.iter().position(|r| r.target == Target::File(gone.clone())) {
                self.results.rows.remove(i);
                self.results.total = self.results.total.saturating_sub(1);
                self.selected = self.selected.min(self.results.rows.len().saturating_sub(1));
            }
        }
    }

    // ---- keyboard ----

    fn set_filter(&mut self, c: &Ctx, i: usize) -> Do {
        self.filter = i;
        self.ask(c);
        Do::Paint
    }

    fn open(&self, i: usize, in_folder: bool) -> Do {
        let Some(r) = self.results.rows.get(i) else { return Do::Nothing };
        match &r.target {
            Target::Tool(w) => return Do::Open(*w),
            Target::File(p) if in_folder => shell::show_in_folder(p),
            t => shell::open(t),
        }
        Do::Close
    }

    fn copy(&mut self, i: usize) -> Do {
        let Some(r) = self.results.rows.get(i) else { return Do::Nothing };
        let s = match &r.target {
            Target::File(p) | Target::Web(p) => p,
            Target::App(_) | Target::Tool(_) => &r.title,
        };
        shell::copy_text(self.pop.hwnd, s);
        self.copied = Some(i);
        Do::Paint
    }

    fn scroll_to_selection(&mut self) {
        let max = self.results.rows.len().saturating_sub(VISIBLE);
        self.scroll = self.scroll.clamp((self.selected + 1).saturating_sub(VISIBLE), self.selected).min(max);
    }

    // ---- mouse ----

    fn chip_rects(&self, g: &Gfx) -> Vec<Rect> {
        let mut x = 14.0;
        Filter::ALL
            .iter()
            .map(|f| {
                let w = g.measure(filter_name(*f), 14.0, 500) + 28.0;
                let r = rect(x, BAR + 8.0, w, 34.0);
                x += w + 4.0;
                r
            })
            .collect()
    }
    fn row_rect(&self, i: usize) -> Rect {
        rect(10.0, BAR + CHIPS + (i - self.scroll) as f32 * ROW, WIDTH - 20.0, ROW)
    }
    fn folder_button(r: Rect) -> Rect {
        rect(r.right() - 92.0, r.y + 11.0, 36.0, 36.0)
    }
    fn copy_button(r: Rect) -> Rect {
        rect(r.right() - 48.0, r.y + 11.0, 36.0, 36.0)
    }
    const SETTINGS: Rect = rect(WIDTH - 54.0, 13.0, 40.0, 40.0);

    fn hit(&self, g: &Gfx, x: f32, y: f32) -> Option<Hot> {
        if Self::SETTINGS.contains(x, y) {
            return Some(Hot::Settings);
        }
        if !self.expanded() {
            return None;
        }
        if let Some(i) = self.chip_rects(g).iter().position(|r| r.contains(x, y)) {
            return Some(Hot::Chip(i));
        }
        let end = self.results.rows.len().min(self.scroll + VISIBLE);
        let i = (self.scroll..end).find(|&i| self.row_rect(i).contains(x, y))?;
        let r = self.row_rect(i);
        if matches!(self.results.rows[i].target, Target::File(_)) {
            if Self::folder_button(r).contains(x, y) {
                return Some(Hot::Folder(i));
            }
            if Self::copy_button(r).contains(x, y) {
                return Some(Hot::Copy(i));
            }
        }
        Some(Hot::Row(i))
    }

    // ---- drawing ----

    fn draw_input(&self, x: &Ctx, c: &Canvas) {
        const SIZE: f32 = 21.0;
        let g = &x.gfx;
        let area = rect(64.0, 0.0, WIDTH - 64.0 - 66.0, BAR);
        let hint = match (x.engine.ready(), x.engine.scan_progress()) {
            (false, Some(n)) => format!("{} … {}", t("Getting to know your files"), number(n as usize)),
            _ => t("Search files, folders and apps").to_owned(),
        };
        self.field.draw(c, g, area, SIZE, &hint, x.caret_on.get());
    }

    fn draw_list(&self, x: &Ctx, c: &Canvas, height: f32) {
        let g = &x.gfx;
        c.fill(rect(22.0, BAR, WIDTH - 44.0, 1.0), 0.0, white(0.10));
        for (i, r) in self.chip_rects(g).iter().enumerate() {
            let on = i == self.filter;
            if on || self.hot == Some(Hot::Chip(i)) {
                c.fill(*r, 17.0, white(if on { 0.17 } else { 0.08 }));
            }
            c.text(g, filter_name(Filter::ALL[i]), *r, 14.0, 500, white(if on { 1.0 } else { 0.62 }), Align::Center);
        }
        let end = self.results.rows.len().min(self.scroll + VISIBLE);
        for i in self.scroll..end {
            self.draw_row(x, c, i);
        }
        self.draw_scrollbar(c);

        let foot = rect(24.0, height.max(HEIGHT) - FOOT, WIDTH - 48.0, FOOT);
        let left = match x.engine.scan_progress() {
            Some(n) if x.engine.ready() => {
                format!("{} {}  ·  {} {}", number(self.results.total), t("results"), t("completing index:"), number(n as usize))
            }
            Some(n) => format!("{} {}", t("First scan:"), number(n as usize)),
            None => {
                let ms = self.results.took.as_secs_f64() * 1e3;
                let time = decimal(ms, (ms < 10.0) as usize);
                format!("{} {}  ·  {time} ms", number(self.results.total), t("results"))
            }
        };
        c.text(g, &left, foot, 12.5, 400, white(0.5), Align::Left);
        let keys = t("Enter open   Ctrl+Enter folder   Tab filter");
        c.text(g, keys, foot, 12.5, 400, white(0.5), Align::Right);
    }

    fn draw_row(&self, x: &Ctx, c: &Canvas, i: usize) {
        let g = &x.gfx;
        let row = &self.results.rows[i];
        let r = self.row_rect(i);
        let on = i == self.selected;
        if on {
            c.fill(r, 18.0, white(0.13));
        }
        let pic = rect(r.x + 12.0, r.y + 11.0, 36.0, 36.0);
        let image = match &row.target {
            Target::App(k) | Target::File(k) => self.images.get(k).and_then(|b| b.as_ref()),
            Target::Web(_) | Target::Tool(_) => None,
        };
        match image {
            Some(b) if matches!(row.kind, Kind::Picture | Kind::Video) => c.picture(b, pic, 8.0, 1.0, true),
            Some(b) => c.icon_picture(b, pic.inset(2.0)),
            None => c.icon(g, glyph(row), pic, 20.0, white(0.85)),
        }
        let is_file = matches!(row.target, Target::File(_));
        let w = r.w - 62.0 - if on && is_file { 104.0 } else { 16.0 };
        c.text(g, &row.title, rect(r.x + 62.0, r.y + 8.0, w, 23.0), 15.5, 600, white(0.97), Align::Left);
        c.text(g, &row.sub, rect(r.x + 62.0, r.y + 30.0, w, 19.0), 12.5, 400, white(0.55), Align::Left);
        if on && is_file {
            let done = self.copied == Some(i);
            let copy = if done { '\u{E73E}' } else { '\u{E8C8}' };
            for (b, icon, hot) in [(Self::folder_button(r), '\u{E838}', Hot::Folder(i)), (Self::copy_button(r), copy, Hot::Copy(i))] {
                c.fill(b, 18.0, white(if self.hot == Some(hot) { 0.26 } else { 0.10 }));
                c.icon(g, icon, b, 15.0, if done && icon == copy { c.accent } else { white(0.92) });
            }
        }
    }

    fn draw_scrollbar(&self, c: &Canvas) {
        let n = self.results.rows.len();
        if n <= VISIBLE {
            return;
        }
        let track = ROW * VISIBLE as f32 - 16.0;
        let h = (track * VISIBLE as f32 / n as f32).max(28.0);
        let y = BAR + CHIPS + 8.0 + (track - h) * self.scroll as f32 / (n - VISIBLE) as f32;
        c.fill(rect(WIDTH - 7.0, y, 3.0, h), 1.5, white(0.28));
        debug_assert!(n <= MAX_ROWS + 9);
    }
}

impl View for Search {
    fn pop(&self) -> &Pop {
        &self.pop
    }
    fn pop_mut(&mut self) -> &mut Pop {
        &mut self.pop
    }
    fn height(&self) -> f32 {
        self.current_height()
    }
    fn opened(&mut self, c: &Ctx) {
        self.reset();
        c.engine.set_visible(true);
    }
    fn closed(&mut self) {
        self.reset();
    }
    fn typing(&self) -> bool {
        true
    }
    fn on_char(&mut self, c: &Ctx, ch: char) -> Do {
        if ch.is_control() {
            return Do::Nothing;
        }
        self.field.insert(ch.encode_utf8(&mut [0; 4]));
        self.ask(c);
        Do::Paint
    }

    fn on_key(&mut self, c: &Ctx, vk: u32, ctrl: bool, shift: bool) -> Do {
        const ESC: u32 = 0x1B;
        const ENTER: u32 = 0x0D;
        const TAB: u32 = 0x09;
        match vk {
            ESC if self.expanded() && ctrl => self.on_key(c, 0x41, true, false),
            ESC => Do::Close,
            ENTER => self.open(self.selected, ctrl),
            TAB => {
                let n = Filter::ALL.len();
                self.set_filter(c, (self.filter + if shift { n - 1 } else { 1 }) % n)
            }
            0x26 | 0x28 | 0x21 | 0x22 => {
                let last = self.results.rows.len().saturating_sub(1);
                self.selected = match vk {
                    0x26 => self.selected.saturating_sub(1),
                    0x28 => self.selected + 1,
                    0x21 => self.selected.saturating_sub(VISIBLE),
                    _ => self.selected + VISIBLE,
                }
                .min(last);
                self.scroll_to_selection();
                self.want_images(c);
                Do::Paint
            }
            0x43 if ctrl => self.copy(self.selected),
            0xBC if ctrl => Do::Open(Which::Panel), // Ctrl+comma
            _ => match self.field.key(self.pop.hwnd, vk, ctrl) {
                Edit::No => Do::Nothing,
                Edit::Moved => Do::Paint,
                Edit::Changed => {
                    self.ask(c);
                    Do::Paint
                }
            },
        }
    }

    fn on_move(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        let hot = self.hit(&c.gfx, x, y);
        if hot == self.hot {
            return Do::Nothing;
        }
        self.hot = hot;
        if let Some(Hot::Row(i) | Hot::Folder(i) | Hot::Copy(i)) = hot {
            self.selected = i;
        }
        Do::Paint
    }

    fn on_click(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        match self.hit(&c.gfx, x, y) {
            Some(Hot::Settings) => Do::Open(Which::Panel),
            Some(Hot::Chip(i)) => self.set_filter(c, i),
            Some(Hot::Row(i)) => self.open(i, false),
            Some(Hot::Folder(i)) => self.open(i, true),
            Some(Hot::Copy(i)) => self.copy(i),
            None => Do::Nothing,
        }
    }

    fn on_wheel(&mut self, c: &Ctx, _: f32, _: f32, up: bool) -> Do {
        let max = self.results.rows.len().saturating_sub(VISIBLE);
        let s = if up { self.scroll.saturating_sub(2) } else { (self.scroll + 2).min(max) };
        if s == self.scroll {
            return Do::Nothing;
        }
        self.scroll = s;
        self.selected = self.selected.clamp(s, s + VISIBLE - 1);
        self.want_images(c);
        Do::Paint
    }

    fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = &x.gfx;
        c.panel(rect(0.0, 0.0, WIDTH, height), RADIUS, rect(0.0, 0.0, WIDTH, HEIGHT));
        c.icon(g, '\u{E721}', rect(20.0, 0.0, 32.0, BAR), 20.0, white(0.92));
        self.draw_input(x, c);
        let s = Self::SETTINGS;
        if self.hot == Some(Hot::Settings) {
            c.fill(s, 20.0, white(0.14));
        }
        c.icon(g, '\u{E9E9}', s, 18.0, white(0.8));
        if height <= BAR + 1.0 {
            return;
        }
        c.clip(rect(0.0, BAR, WIDTH, height - BAR - 1.0), || self.draw_list(x, c, height));
    }
}

fn filter_name(f: Filter) -> &'static str {
    match f {
        Filter::All => t("Everything"),
        Filter::Files => t("Files"),
        Filter::Folders => t("Folders"),
        Filter::Pictures => t("Pictures"),
        Filter::Videos => t("Videos"),
        Filter::Music => t("Music"),
        Filter::Documents => t("Documents"),
    }
}

fn glyph(r: &Row) -> char {
    match r.target {
        Target::Web(_) => return '\u{E774}',
        Target::Tool(w) => return w.icon(),
        _ => {}
    }
    match r.kind {
        Kind::Folder => '\u{E8B7}',
        Kind::Picture => '\u{E8B9}',
        Kind::Video => '\u{E714}',
        Kind::Music => '\u{EC4F}',
        Kind::Document => '\u{E8A5}',
        Kind::App | Kind::StartMenuLink => '\u{ECAA}',
        Kind::Archive => '\u{E7B8}',
        Kind::Code => '\u{E943}',
        Kind::File => '\u{E7C3}',
    }
}
