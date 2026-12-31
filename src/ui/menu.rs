//! The list that opens on a right click, and the little name tag over an icon in the bar.

use super::gfx::*;
use super::{Act, Ctx, Do, Place, Pop, View};

const ROW: f32 = 36.0;
const LINE: f32 = 11.0;
const MAX: f32 = 520.0;

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub icon: char,
    pub label: String,
    /// `None` draws a separating line.
    pub act: Option<Act>,
}
pub fn item(icon: char, label: impl Into<String>, act: Act) -> Item {
    Item { icon, label: label.into(), act: Some(act) }
}
pub const SEPARATOR: Item = Item { icon: ' ', label: String::new(), act: None };

pub struct Menu {
    pub pop: Pop,
    items: Vec<Item>,
    hot: Option<usize>,
}

impl Menu {
    pub fn new(pop: Pop) -> Menu {
        Menu { pop, items: vec![], hot: None }
    }
    pub fn fill(&mut self, g: &Gfx, items: Vec<Item>, at: Place) {
        let widest = items.iter().map(|i| g.measure(&i.label, 14.0, 500)).fold(0.0, f32::max);
        self.pop.width = (widest + 76.0).clamp(190.0, 380.0);
        (self.items, self.hot, self.pop.place) = (items, None, at);
        self.pop.max_height = self.height();
    }
    fn rows(&self) -> impl Iterator<Item = (usize, Rect)> + '_ {
        let mut y = 8.0;
        self.items.iter().enumerate().map(move |(i, it)| {
            let h = if it.act.is_some() { ROW } else { LINE };
            y += h;
            (i, rect(8.0, y - h, self.pop.width - 16.0, h))
        })
    }
    fn pick(&self, i: usize) -> Do {
        self.items.get(i).and_then(|i| i.act.clone()).map_or(Do::Nothing, Do::Act)
    }
}

impl View for Menu {
    fn pop(&self) -> &Pop {
        &self.pop
    }
    fn pop_mut(&mut self) -> &mut Pop {
        &mut self.pop
    }
    fn height(&self) -> f32 {
        (16.0 + self.items.iter().map(|i| if i.act.is_some() { ROW } else { LINE }).sum::<f32>()).min(MAX)
    }
    fn on_key(&mut self, _: &Ctx, vk: u32, _: bool, _: bool) -> Do {
        let real: Vec<usize> = (0..self.items.len()).filter(|&i| self.items[i].act.is_some()).collect();
        let now = self.hot.and_then(|h| real.iter().position(|&i| i == h));
        match vk {
            0x1B => return Do::Close,
            0x0D => return self.hot.map_or(Do::Nothing, |i| self.pick(i)),
            0x26 => self.hot = real.get(now.map_or(real.len(), |n| n.max(1)) - 1).copied(),
            0x28 => self.hot = real.get(now.map_or(0, |n| (n + 1).min(real.len() - 1))).copied(),
            _ => return Do::Nothing,
        }
        Do::Paint
    }
    fn on_move(&mut self, _: &Ctx, x: f32, y: f32) -> Do {
        let hot = self.rows().find(|(i, r)| r.contains(x, y) && self.items[*i].act.is_some()).map(|r| r.0);
        if std::mem::replace(&mut self.hot, hot) == hot { Do::Nothing } else { Do::Paint }
    }
    fn on_click(&mut self, _: &Ctx, x: f32, y: f32) -> Do {
        self.rows().find(|r| r.1.contains(x, y)).map_or(Do::Nothing, |r| self.pick(r.0))
    }
    fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = &x.gfx;
        let all = rect(0.0, 0.0, self.pop.width, height);
        c.panel(all, 20.0, all);
        for (i, r) in self.rows() {
            let it = &self.items[i];
            if it.act.is_none() {
                c.fill(rect(r.x + 10.0, r.y + LINE / 2.0, r.w - 20.0, 1.0), 0.0, white(0.12));
                continue;
            }
            if self.hot == Some(i) {
                c.fill(r, 13.0, white(0.14));
            }
            c.icon(g, it.icon, rect(r.x + 6.0, r.y, 30.0, r.h), 14.0, white(0.85));
            c.text(g, &it.label, rect(r.x + 42.0, r.y, r.w - 52.0, r.h), 14.0, 500, white(0.95), Align::Left);
        }
    }
}

/// Shows the name of what the mouse points at. Never takes the focus.
pub struct Tip {
    pub pop: Pop,
    text: String,
}
impl Tip {
    pub fn new(pop: Pop) -> Tip {
        Tip { pop, text: String::new() }
    }
    pub fn fill(&mut self, g: &Gfx, text: &str, at: Place) {
        self.pop.width = (g.measure(text, 13.0, 500) + 28.0).min(360.0);
        (self.text, self.pop.place) = (text.to_owned(), at);
    }
}
impl View for Tip {
    fn pop(&self) -> &Pop {
        &self.pop
    }
    fn pop_mut(&mut self) -> &mut Pop {
        &mut self.pop
    }
    #[allow(clippy::misnamed_getters)] // a tip is always as high as it can be
    fn height(&self) -> f32 {
        self.pop.max_height
    }
    fn on_move(&mut self, _: &Ctx, _: f32, _: f32) -> Do {
        Do::Nothing
    }
    fn on_click(&mut self, _: &Ctx, _: f32, _: f32) -> Do {
        Do::Close
    }
    fn draw(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let all = rect(0.0, 0.0, self.pop.width, height);
        c.panel(all, 15.0, all);
        c.text(&x.gfx, &self.text, rect(12.0, 0.0, all.w - 24.0, height), 13.0, 500, white(0.95), Align::Center);
    }
}
