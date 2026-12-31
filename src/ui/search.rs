//! The search window.

use super::gfx::*;
use super::{Ctx, Pop};
use crate::engine::{MAX_ROWS, Results, Row, Target};
use crate::index::{Filter, Kind};
use crate::sys::shell;
use crate::text::{number, t};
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
    text: String,
    caret: usize,
    all_selected: bool,
    filter: usize,
    results: Results,
    selected: usize,
    scroll: usize,
    hot: Option<Hot>,
    caret_on: bool,
    images: HashMap<String, Option<ID2D1Bitmap>>,
    copied: Option<usize>,
}

/// What the window wants the program to do after an input.
#[derive(PartialEq)]
pub enum Do {
    Nothing,
    Paint,
    Close,
    OpenPanel,
}

impl Search {
    pub fn new(pop: Pop) -> Search {
        Search {
            pop,
            text: String::new(),
            caret: 0,
            all_selected: false,
            filter: 0,
            results: Results::default(),
            selected: 0,
            scroll: 0,
            hot: None,
            caret_on: true,
            images: HashMap::new(),
            copied: None,
        }
    }

    pub fn reset(&mut self) {
        self.text.clear();
        self.caret = 0;
        self.all_selected = false;
        self.filter = 0;
        self.results = Results::default();
        (self.selected, self.scroll, self.hot, self.copied) = (0, 0, None, None);
        self.images.clear();
    }

    /// Made-up content for screenshots.
    pub(super) fn demo(&mut self, text: &str, results: Results) {
        self.text = text.to_owned();
        self.caret = text.len();
        self.results = results;
    }

    fn expanded(&self) -> bool {
        !self.text.trim().is_empty()
    }
    pub fn height(&self) -> f32 {
        if self.expanded() { HEIGHT } else { BAR }
    }

    fn ask(&mut self, c: &Ctx) {
        (self.selected, self.scroll, self.copied) = (0, 0, None);
        self.caret_on = true;
        if self.expanded() {
            c.engine.query(&self.text, Filter::ALL[self.filter]);
        } else {
            self.results = Results::default();
        }
    }

    /// Same question again because files changed in the meantime.
    pub fn refresh(&self, c: &Ctx) {
        if self.expanded() {
            c.engine.query(&self.text, Filter::ALL[self.filter]);
        }
    }

    pub fn on_results(&mut self, c: &Ctx, mut r: Results) {
        if r.query != self.text {
            return; // typed on in the meantime, newer results are on their way
        }
        let q = r.query.trim();
        r.rows.push(Row {
            title: q.to_owned(),
            sub: t("Im Web suchen", "Search the web").into(),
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
                Target::Web(_) => false,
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

    pub fn blink(&mut self) {
        self.caret_on = !self.caret_on;
    }

    // ---- keyboard ----

    fn insert(&mut self, c: &Ctx, s: &str) {
        if std::mem::take(&mut self.all_selected) {
            self.text.clear();
            self.caret = 0;
        }
        if self.text.len() + s.len() > 400 {
            return;
        }
        self.text.insert_str(self.caret, s);
        self.caret += s.len();
        self.ask(c);
    }

    pub fn on_char(&mut self, c: &Ctx, ch: char) -> Do {
        if ch.is_control() {
            return Do::Nothing;
        }
        self.insert(c, ch.encode_utf8(&mut [0; 4]));
        Do::Paint
    }

    fn left_of(&self, word: bool) -> usize {
        let before = &self.text[..self.caret];
        if word {
            let trimmed = before.trim_end();
            return trimmed.rfind(char::is_whitespace).map_or(0, |i| i + trimmed[i..].chars().next().unwrap().len_utf8());
        }
        before.char_indices().next_back().map_or(0, |x| x.0)
    }
    fn right_of(&self) -> usize {
        self.text[self.caret..].chars().next().map_or(self.caret, |c| self.caret + c.len_utf8())
    }

    pub fn on_key(&mut self, c: &Ctx, vk: u32, ctrl: bool, shift: bool) -> Do {
        const ESC: u32 = 0x1B;
        const ENTER: u32 = 0x0D;
        const TAB: u32 = 0x09;
        self.caret_on = true;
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
            0x25 | 0x27 | 0x24 | 0x23 => {
                self.all_selected = false;
                self.caret = match vk {
                    0x25 => self.left_of(ctrl),
                    0x27 => self.right_of(),
                    0x24 => 0,
                    _ => self.text.len(),
                };
                Do::Paint
            }
            0x08 | 0x2E => {
                if std::mem::take(&mut self.all_selected) {
                    self.text.clear();
                    self.caret = 0;
                } else if vk == 0x08 {
                    let from = self.left_of(ctrl);
                    self.text.replace_range(from..self.caret, "");
                    self.caret = from;
                } else {
                    let to = self.right_of();
                    self.text.replace_range(self.caret..to, "");
                }
                self.ask(c);
                Do::Paint
            }
            0x41 if ctrl => {
                self.all_selected = !self.text.is_empty();
                self.caret = self.text.len();
                Do::Paint
            }
            0x43 if ctrl => self.copy(self.selected),
            0x56 if ctrl => {
                if let Some(s) = shell::paste_text(self.pop.hwnd) {
                    let line = s.trim().lines().next().unwrap_or("").replace(char::is_control, "");
                    self.insert(c, line.trim_matches('"'));
                }
                Do::Paint
            }
            0xBC if ctrl => Do::OpenPanel, // Ctrl+comma
            _ => Do::Nothing,
        }
    }

    fn set_filter(&mut self, c: &Ctx, i: usize) -> Do {
        self.filter = i;
        self.ask(c);
        Do::Paint
    }

    fn open(&self, i: usize, in_folder: bool) -> Do {
        let Some(r) = self.results.rows.get(i) else { return Do::Nothing };
        match &r.target {
            Target::File(p) if in_folder => shell::show_in_folder(p),
            t => shell::open(t),
        }
        Do::Close
    }

    fn copy(&mut self, i: usize) -> Do {
        let Some(r) = self.results.rows.get(i) else { return Do::Nothing };
        let s = match &r.target {
            Target::File(p) | Target::Web(p) => p,
            Target::App(_) => &r.title,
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

    pub fn on_move(&mut self, g: &Gfx, x: f32, y: f32) -> Do {
        let hot = self.hit(g, x, y);
        if hot == self.hot {
            return Do::Nothing;
        }
        self.hot = hot;
        if let Some(Hot::Row(i) | Hot::Folder(i) | Hot::Copy(i)) = hot {
            self.selected = i;
        }
        Do::Paint
    }

    pub fn on_click(&mut self, c: &Ctx, x: f32, y: f32) -> Do {
        match self.hit(c.gfx, x, y) {
            Some(Hot::Settings) => Do::OpenPanel,
            Some(Hot::Chip(i)) => self.set_filter(c, i),
            Some(Hot::Row(i)) => self.open(i, false),
            Some(Hot::Folder(i)) => self.open(i, true),
            Some(Hot::Copy(i)) => self.copy(i),
            None => Do::Nothing,
        }
    }

    pub fn on_wheel(&mut self, c: &Ctx, up: bool) -> Do {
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

    // ---- drawing ----

    pub fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = x.gfx;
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

    fn draw_input(&self, x: &Ctx, c: &Canvas) {
        const SIZE: f32 = 21.0;
        let g = x.gfx;
        let area = rect(64.0, 0.0, WIDTH - 64.0 - 66.0, BAR);
        if self.text.is_empty() {
            let hint = match (x.engine.ready(), x.engine.scan_progress()) {
                (false, Some(n)) => format!("{} … {}", t("Lerne deine Dateien kennen", "Getting to know your files"), number(n as usize)),
                _ => t("Suche Dateien, Ordner und Apps", "Search files, folders and apps").to_owned(),
            };
            c.text(g, &hint, rect(area.x + 5.0, 0.0, area.w - 5.0, BAR), SIZE, 400, white(0.45), Align::Left);
        }
        let caret = g.measure(&self.text[..self.caret], SIZE, 500);
        let shift = (caret - area.w + 8.0).max(0.0);
        c.clip(area, || {
            if self.all_selected {
                let w = g.measure(&self.text, SIZE, 500);
                let a = c.accent;
                c.fill(rect(area.x - shift, BAR / 2.0 - 15.0, w, 30.0), 6.0, rgba(a.r, a.g, a.b, 0.35));
            }
            c.text(g, &self.text, rect(area.x - shift, 0.0, 4000.0, BAR), SIZE, 500, white(1.0), Align::Left);
        });
        if self.caret_on {
            c.fill(rect(area.x + caret - shift + 0.5, BAR / 2.0 - 13.0, 2.0, 26.0), 1.0, c.accent);
        }
    }

    fn draw_list(&self, x: &Ctx, c: &Canvas, height: f32) {
        let g = x.gfx;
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
                format!(
                    "{} {}  ·  {} {}",
                    number(self.results.total),
                    t("Treffer", "results"),
                    t("Index wird ergänzt:", "completing index:"),
                    number(n as usize)
                )
            }
            Some(n) => format!("{} {}", t("Erster Scan läuft:", "First scan:"), number(n as usize)),
            None => {
                let ms = self.results.took.as_secs_f64() * 1e3;
                let time = if ms < 10.0 { format!("{ms:.1}") } else { format!("{ms:.0}") };
                let time = if crate::text::german() { time.replace('.', ",") } else { time };
                format!("{} {}  ·  {time} ms", number(self.results.total), t("Treffer", "results"))
            }
        };
        c.text(g, &left, foot, 12.5, 400, white(0.5), Align::Left);
        let keys = t("Enter öffnen   Strg+Enter Ordner   Tab Filter", "Enter open   Ctrl+Enter folder   Tab filter");
        c.text(g, keys, foot, 12.5, 400, white(0.5), Align::Right);
    }

    fn draw_row(&self, x: &Ctx, c: &Canvas, i: usize) {
        let g = x.gfx;
        let row = &self.results.rows[i];
        let r = self.row_rect(i);
        let on = i == self.selected;
        if on {
            c.fill(r, 18.0, white(0.13));
        }
        let pic = rect(r.x + 12.0, r.y + 11.0, 36.0, 36.0);
        let image = match &row.target {
            Target::App(k) | Target::File(k) => self.images.get(k).and_then(|b| b.as_ref()),
            Target::Web(_) => None,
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

fn filter_name(f: Filter) -> &'static str {
    match f {
        Filter::All => t("Alles", "Everything"),
        Filter::Files => t("Dateien", "Files"),
        Filter::Folders => t("Ordner", "Folders"),
        Filter::Pictures => t("Bilder", "Pictures"),
        Filter::Videos => "Videos",
        Filter::Music => t("Musik", "Music"),
        Filter::Documents => t("Dokumente", "Documents"),
    }
}

fn glyph(r: &Row) -> char {
    if matches!(r.target, Target::Web(_)) {
        return '\u{E774}';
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
