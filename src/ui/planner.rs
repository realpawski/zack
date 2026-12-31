//! A week at a glance: seven columns, a card for everything planned.

use super::field::{Edit, Field};
use super::gfx::*;
use super::pictures::{Pictures, is_picture};
use super::{Ctx, Do, Pop, View};
use crate::config;
use crate::engine::{Image, Notify};
use crate::text::{month, t, weekday};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::GetLocalTime;

const COL: f32 = 134.0;
const PAD: f32 = 18.0;
pub const WIDTH: f32 = COL * 7.0 + PAD * 2.0;
pub const HEIGHT: f32 = 580.0;
const TOP: f32 = 146.0;
const CARD: f32 = 96.0;
const GAP: f32 = 8.0;
const FIT: usize = 4;
const STEPS: u8 = 4;

#[derive(Clone, PartialEq, Debug)]
struct Card {
    day: i64,
    done: u8,
    picture: String,
    text: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    Close,
    Before,
    Today,
    After,
    Column(usize),
    Card(usize),
    Step(usize, u8),
    Remove(usize),
}

type Point = (f32, f32);

pub struct Planner {
    pub pop: Pop,
    cards: Vec<Card>,
    /// Day number of the Monday on the left.
    monday: i64,
    editing: Option<(usize, Field)>,
    /// Card, where it was grabbed, and where the mouse is now.
    /// Which card, where it was taken and where it is now.
    drag: Option<(usize, Point, Point)>,
    pictures: Pictures,
    hot: Option<Hot>,
}

/// Days since 1 January 1970.
fn day_number(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn date_of(day: i64) -> SYSTEMTIME {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    SYSTEMTIME {
        wYear: (yoe + era * 400 + (m <= 2) as i64) as u16,
        wMonth: m as u16,
        wDay: (doy - (153 * mp + 2) / 5 + 1) as u16,
        wDayOfWeek: (day + 4).rem_euclid(7) as u16,
        ..Default::default()
    }
}

fn today() -> i64 {
    // SAFETY: no arguments.
    let n = unsafe { GetLocalTime() };
    day_number(n.wYear as i64, n.wMonth as i64, n.wDay as i64)
}
fn monday_of(day: i64) -> i64 {
    day - (day + 3).rem_euclid(7)
}

fn parse(s: &str) -> Vec<Card> {
    let line = |l: &str| {
        let mut p = l.splitn(4, '\t');
        let mut d = p.next()?.split('-').map(|x| x.parse::<i64>());
        let day = day_number(d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
        let done = p.next()?.parse::<u8>().ok()?.min(STEPS);
        Some(Card { day, done, picture: p.next()?.to_owned(), text: p.next()?.to_owned() })
    };
    s.lines().filter_map(line).collect()
}
fn render(cards: &[Card]) -> String {
    let line = |c: &Card| {
        let d = date_of(c.day);
        format!("{:04}-{:02}-{:02}\t{}\t{}\t{}\n", d.wYear, d.wMonth, d.wDay, c.done, c.picture, c.text.replace(['\t', '\n', '\r'], " "))
    };
    cards.iter().map(line).collect()
}

const FILE: &str = "week.txt";

impl Planner {
    pub fn new(pop: Pop, notify: Notify) -> Planner {
        Planner {
            pop,
            cards: vec![],
            monday: monday_of(today()),
            editing: None,
            drag: None,
            pictures: Pictures::new(notify, 256),
            hot: None,
        }
    }

    /// Made-up content for screenshots.
    pub(super) fn demo(&mut self, list: &[(i64, u8, &str)], art: &dyn Fn(u32) -> Image) {
        let card = |c: &(i64, u8, &str)| Card { day: self.monday + c.0, done: c.1, picture: c.2.into(), text: c.2.into() };
        self.cards = list.iter().map(card).collect();
        for (i, c) in list.iter().enumerate().filter(|c| c.0 % 3 != 2) {
            self.pictures.put(c.2, self.pop.canvas.as_ref(), &art(i as u32));
        }
    }

    fn save(&self) {
        let _ = config::write_file(FILE, &render(&self.cards));
    }
    fn wanted(&mut self) {
        let days = self.monday..self.monday + 7;
        self.pictures.want(self.cards.iter().filter(|c| days.contains(&c.day)).map(|c| c.picture.as_str()));
    }

    /// Card indices of one day, in order.
    fn day(&self, col: usize) -> impl Iterator<Item = usize> + '_ {
        let day = self.monday + col as i64;
        (0..self.cards.len()).filter(move |&i| self.cards[i].day == day)
    }
    fn card_rects(&self) -> Vec<(usize, Rect)> {
        (0..7)
            .flat_map(|c| {
                let place = move |(n, i)| (i, rect(PAD + c as f32 * COL + 8.0, TOP + n as f32 * (CARD + GAP), COL - 16.0, CARD));
                self.day(c).take(FIT).enumerate().map(place).collect::<Vec<_>>()
            })
            .collect()
    }
    fn column(c: usize) -> Rect {
        rect(PAD + c as f32 * COL, 78.0, COL, HEIGHT - 78.0 - 14.0)
    }
    fn buttons() -> [(Hot, Rect); 4] {
        let r = WIDTH - PAD;
        [
            (Hot::Close, rect(r - 36.0, 18.0, 36.0, 36.0)),
            (Hot::After, rect(r - 80.0, 18.0, 36.0, 36.0)),
            (Hot::Today, rect(r - 168.0, 20.0, 84.0, 32.0)),
            (Hot::Before, rect(r - 208.0, 18.0, 36.0, 36.0)),
        ]
    }
    fn step_rect(r: Rect, s: u8) -> Rect {
        rect(r.x + 11.0 + s as f32 * 14.0, r.bottom() - 21.0, 14.0, 16.0)
    }
    fn remove_rect(r: Rect) -> Rect {
        rect(r.right() - 28.0, r.y + 4.0, 24.0, 24.0)
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hot> {
        if let Some(b) = Self::buttons().into_iter().find(|b| b.1.contains(x, y)) {
            return Some(b.0);
        }
        if let Some((i, r)) = self.card_rects().into_iter().find(|c| c.1.contains(x, y)) {
            if Self::remove_rect(r).contains(x, y) {
                return Some(Hot::Remove(i));
            }
            let s = (0..STEPS).find(|s| Self::step_rect(r, *s).contains(x, y));
            return Some(s.map_or(Hot::Card(i), |s| Hot::Step(i, s)));
        }
        (0..7).find(|c| Self::column(*c).contains(x, y)).map(Hot::Column)
    }

    /// Ends editing; an empty card disappears.
    fn commit(&mut self) {
        if let Some((i, f)) = self.editing.take() {
            let text = f.text.trim();
            if text.is_empty() {
                self.cards.remove(i);
            } else {
                self.cards[i].text = text.to_owned();
            }
            self.save();
        }
    }
    fn go(&mut self, monday: i64) {
        self.commit();
        self.monday = monday;
        self.wanted();
    }
}

impl View for Planner {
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
        self.cards = std::fs::read_to_string(config::user_dir().join(FILE)).map(|s| parse(&s)).unwrap_or_default();
        self.go(monday_of(today()));
    }
    fn closed(&mut self) {
        self.commit();
        self.pictures.clear();
        (self.drag, self.hot) = (None, None);
    }
    fn on_news(&mut self, _: &Ctx) -> Do {
        if self.pictures.take(self.pop.canvas.as_ref()) { Do::Paint } else { Do::Nothing }
    }
    fn typing(&self) -> bool {
        self.editing.is_some()
    }
    fn draggable(&self, x: f32, y: f32) -> bool {
        y < 66.0 && x < WIDTH - 240.0
    }

    fn on_key(&mut self, _: &Ctx, vk: u32, ctrl: bool, _: bool) -> Do {
        let hwnd = self.pop.hwnd;
        match (vk, &mut self.editing) {
            (0x1B | 0x0D, Some(_)) => self.commit(),
            (_, Some((_, f))) => {
                if f.key(hwnd, vk, ctrl) == Edit::No {
                    return Do::Nothing;
                }
            }
            (0x1B, None) => return Do::Close,
            (0x25, None) => self.go(self.monday - 7),
            (0x27, None) => self.go(self.monday + 7),
            (0x24, None) => self.go(monday_of(today())),
            _ => return Do::Nothing,
        }
        Do::Paint
    }
    fn on_char(&mut self, _: &Ctx, ch: char) -> Do {
        if ch.is_control() {
            return Do::Nothing;
        }
        if let Some((_, f)) = &mut self.editing {
            f.insert(ch.encode_utf8(&mut [0; 4]));
        }
        Do::Paint
    }

    fn on_move(&mut self, _: &Ctx, x: f32, y: f32) -> Do {
        if let Some(d) = &mut self.drag {
            d.2 = (x, y);
            return Do::Paint;
        }
        let hot = self.hit(x, y);
        if std::mem::replace(&mut self.hot, hot) == hot { Do::Nothing } else { Do::Paint }
    }

    fn on_click(&mut self, _: &Ctx, x: f32, y: f32) -> Do {
        let was_editing = self.editing.is_some();
        self.commit();
        match self.hit(x, y) {
            Some(Hot::Close) => return Do::Close,
            Some(Hot::Before) => self.go(self.monday - 7),
            Some(Hot::After) => self.go(self.monday + 7),
            Some(Hot::Today) => self.go(monday_of(today())),
            Some(Hot::Remove(i)) => {
                self.cards.remove(i);
                self.save();
            }
            Some(Hot::Step(i, s)) => {
                let c = &mut self.cards[i];
                c.done = if c.done == s + 1 { s } else { s + 1 };
                self.save();
            }
            Some(Hot::Card(i)) => self.drag = Some((i, (x, y), (x, y))),
            // The first click beside a card only ends the editing.
            Some(Hot::Column(c)) if !was_editing && self.day(c).count() < FIT => {
                self.cards.push(Card { day: self.monday + c as i64, done: 0, picture: String::new(), text: String::new() });
                self.editing = Some((self.cards.len() - 1, Field::default()));
            }
            _ => {}
        }
        Do::Paint
    }

    fn on_release(&mut self, _: &Ctx, x: f32, y: f32) -> Do {
        let Some((i, from, _)) = self.drag.take() else { return Do::Nothing };
        if (x - from.0).abs() + (y - from.1).abs() < 8.0 {
            self.editing = Some((i, Field::new(&self.cards[i].text)));
        } else if let Some(c) = (0..7).find(|c| Self::column(*c).contains(x, y)) {
            let day = self.monday + c as i64;
            if self.cards[i].day == day || self.day(c).count() < FIT {
                // Goes in front of the card it was dropped on, otherwise to the end of the day.
                let target = self.card_rects().into_iter().find(|r| r.0 != i && r.1.contains(x, y)).map(|r| r.0);
                let mut card = self.cards.remove(i);
                card.day = day;
                let at = target.map_or(self.cards.len(), |n| if n > i { n - 1 } else { n });
                self.cards.insert(at, card);
                self.save();
            }
        }
        Do::Paint
    }

    /// A picture dropped on a card becomes its background, elsewhere it makes a new card.
    fn on_drop(&mut self, _: &Ctx, files: Vec<String>, x: f32, y: f32) -> Do {
        self.commit();
        let Some(f) = files.into_iter().find(|f| is_picture(f)) else { return Do::Nothing };
        match self.hit(x, y) {
            Some(Hot::Card(i) | Hot::Step(i, _) | Hot::Remove(i)) => self.cards[i].picture = f,
            Some(Hot::Column(c)) if self.day(c).count() < FIT => {
                let name = std::path::Path::new(&f).file_stem().unwrap_or_default().to_string_lossy().into_owned();
                self.cards.push(Card { day: self.monday + c as i64, done: 0, picture: f, text: name });
            }
            _ => return Do::Nothing,
        }
        self.save();
        self.wanted();
        Do::Paint
    }

    fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = &x.gfx;
        let all = rect(0.0, 0.0, WIDTH, height);
        c.panel(all, 30.0, all);
        let now = today();
        let title = if self.monday == monday_of(now) { t("This week").to_owned() } else { month(&date_of(self.monday + 3)) };
        c.text(g, &title, rect(PAD + 10.0, 16.0, 420.0, 40.0), 23.0, 600, white(1.0), Align::Left);
        for (hot, r) in Self::buttons() {
            let hover = self.hot == Some(hot);
            if hover || hot == Hot::Today {
                c.fill(r, 18.0, white(if hover { 0.17 } else { 0.09 }));
            }
            match hot {
                Hot::Today => c.text(g, t("Today"), r, 13.5, 600, white(0.92), Align::Center),
                Hot::Before => c.icon(g, '\u{E76B}', r, 12.0, white(0.85)),
                Hot::After => c.icon(g, '\u{E76C}', r, 12.0, white(0.85)),
                _ => c.icon(g, '\u{E8BB}', r, 11.0, white(0.85)),
            }
        }
        let over = self.drag.as_ref().and_then(|d| (0..7).find(|i| Self::column(*i).contains(d.2.0, d.2.1)));
        for i in 0..7 {
            let r = Self::column(i);
            let day = self.monday + i as i64;
            let d = date_of(day);
            if day == now {
                c.fill(r.inset(1.0), 18.0, white(0.08));
            }
            if over == Some(i) {
                c.fill(r.inset(1.0), 18.0, white(0.08));
            }
            if i > 0 {
                c.fill(rect(r.x, r.y + 14.0, 1.0, r.h - 28.0), 0.0, white(0.07));
            }
            let ink = if day == now { c.accent } else { white(if day < now { 0.55 } else { 0.95 }) };
            let w = c.dot_text(&d.wDay.to_string(), r.x + 14.0, r.y + 16.0, 4.2, ink);
            c.text(g, &weekday(&d), rect(r.x + w + 22.0, r.y + 19.0, 60.0, 24.0), 14.0, 500, white(0.65), Align::Left);
            let n = self.day(i).count();
            if self.hot == Some(Hot::Column(i)) && n < FIT && self.editing.is_none() && self.drag.is_none() {
                let spot = rect(r.x + 8.0, TOP + n as f32 * (CARD + GAP), COL - 16.0, CARD);
                c.stroke(spot.inset(0.5), 16.0, white(0.18), 1.0);
                c.icon(g, '\u{E710}', spot, 16.0, white(0.6));
            }
        }
        for (i, r) in self.card_rects() {
            if self.drag.as_ref().is_none_or(|d| d.0 != i) {
                self.draw_card(x, c, i, r);
            }
        }
        if let Some((i, from, to)) = &self.drag
            && let Some((_, r)) = self.card_rects().into_iter().find(|r| r.0 == *i)
        {
            self.draw_card(x, c, *i, rect(r.x + to.0 - from.0, r.y + to.1 - from.1, r.w, r.h));
        }
    }
}

impl Planner {
    fn draw_card(&self, x: &Ctx, c: &Canvas, i: usize, r: Rect) {
        let g = &x.gfx;
        let card = &self.cards[i];
        let hover = matches!(self.hot, Some(Hot::Card(h) | Hot::Step(h, _) | Hot::Remove(h)) if h == i);
        match self.pictures.get(&card.picture) {
            Some(b) => {
                c.picture(b, r, 16.0, 0.95, true);
                c.fill(r, 16.0, rgba(0.0, 0.0, 0.0, 0.38));
            }
            None => c.fill(r, 16.0, white(if hover { 0.17 } else { 0.12 })),
        }
        c.stroke(r.inset(0.5), 16.0, white(if hover { 0.30 } else { 0.10 }), 1.0);
        let text = rect(r.x + 11.0, r.y + 9.0, r.w - 20.0, 58.0);
        match &self.editing {
            Some((e, f)) if *e == i => {
                c.stroke(r.inset(0.5), 16.0, c.accent, 1.5);
                f.draw(c, g, rect(text.x - 2.0, r.y + 8.0, text.w + 2.0, 26.0), 14.0, t("What is planned?"), x.caret_on.get());
            }
            _ => c.clip(text, || c.block(g, &card.text, text, 14.0, 600, white(if card.done == STEPS { 0.6 } else { 0.97 }))),
        }
        for s in 0..STEPS {
            let q = Self::step_rect(r, s);
            c.fill(rect(q.x, q.y + 4.0, 9.0, 9.0), 2.0, if s < card.done { c.accent } else { white(0.24) });
        }
        if hover && self.drag.is_none() {
            let q = Self::remove_rect(r);
            c.dot(q.x + 12.0, q.y + 12.0, 11.0, rgba(0.0, 0.0, 0.0, if self.hot == Some(Hot::Remove(i)) { 0.7 } else { 0.35 }));
            c.icon(g, '\u{E8BB}', q, 9.0, white(0.95));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar() {
        assert_eq!(day_number(1970, 1, 1), 0);
        assert_eq!(day_number(2027, 1, 13), 20_831);
        for day in [-1, 0, 59, 11_016, 20_831, 40_000] {
            let d = date_of(day);
            assert_eq!(day_number(d.wYear as i64, d.wMonth as i64, d.wDay as i64), day);
        }
        assert_eq!(date_of(20_831).wDayOfWeek, 3); // a Wednesday
        assert_eq!(date_of(monday_of(20_831)).wDay, 11);
        assert_eq!(monday_of(monday_of(5)), monday_of(5));
    }
    #[test]
    fn cards_survive_a_restart() {
        let cards = vec![
            Card { day: 20_831, done: 3, picture: r"C:\a b.jpg".into(), text: "Study with me".into() },
            Card { day: 20_900, done: 0, picture: String::new(), text: "Grüße".into() },
        ];
        assert_eq!(parse(&render(&cards)), cards);
        assert!(parse("nonsense\n2027-01\t1\t\tx").is_empty());
    }
}
