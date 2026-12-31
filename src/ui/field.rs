//! A single line of text that can be edited.

use super::gfx::*;
use crate::sys::shell;
use windows::Win32::Foundation::HWND;

#[derive(Default, Clone)]
pub struct Field {
    pub text: String,
    caret: usize,
    all: bool,
}

#[derive(PartialEq, Debug)]
pub enum Edit {
    /// Not a key for a text field.
    No,
    Moved,
    Changed,
}

impl Field {
    pub fn new(text: &str) -> Field {
        Field { text: text.to_owned(), caret: text.len(), all: false }
    }

    pub fn insert(&mut self, s: &str) {
        if std::mem::take(&mut self.all) {
            self.text.clear();
            self.caret = 0;
        }
        if self.text.len() + s.len() <= 2000 {
            self.text.insert_str(self.caret, s);
            self.caret += s.len();
        }
    }

    pub fn paste(&mut self, hwnd: HWND) {
        if let Some(s) = shell::paste_text(hwnd) {
            let line = s.trim().lines().next().unwrap_or("").replace(char::is_control, "");
            self.insert(line.trim_matches('"'));
        }
    }

    fn left(&self, word: bool) -> usize {
        let before = &self.text[..self.caret];
        if word {
            let trimmed = before.trim_end();
            return trimmed.rfind(char::is_whitespace).map_or(0, |i| i + trimmed[i..].chars().next().unwrap().len_utf8());
        }
        before.char_indices().next_back().map_or(0, |x| x.0)
    }
    fn right(&self) -> usize {
        self.text[self.caret..].chars().next().map_or(self.caret, |c| self.caret + c.len_utf8())
    }

    pub fn key(&mut self, hwnd: HWND, vk: u32, ctrl: bool) -> Edit {
        match vk {
            0x25 | 0x27 | 0x24 | 0x23 => {
                self.all = false;
                self.caret = match vk {
                    0x25 => self.left(ctrl),
                    0x27 => self.right(),
                    0x24 => 0,
                    _ => self.text.len(),
                };
                Edit::Moved
            }
            0x08 | 0x2E => {
                if std::mem::take(&mut self.all) {
                    self.text.clear();
                    self.caret = 0;
                } else if vk == 0x08 {
                    let from = self.left(ctrl);
                    self.text.replace_range(from..self.caret, "");
                    self.caret = from;
                } else {
                    let to = self.right();
                    self.text.replace_range(self.caret..to, "");
                }
                Edit::Changed
            }
            0x41 if ctrl => {
                self.all = !self.text.is_empty();
                self.caret = self.text.len();
                Edit::Moved
            }
            0x56 if ctrl => {
                self.paste(hwnd);
                Edit::Changed
            }
            _ => Edit::No,
        }
    }

    pub fn draw(&self, c: &Canvas, g: &Gfx, area: Rect, size: f32, hint: &str, caret_on: bool) {
        if self.text.is_empty() {
            c.text(g, hint, rect(area.x + 5.0, area.y, area.w - 5.0, area.h), size, 400, white(0.45), Align::Left);
        }
        let caret = g.measure(&self.text[..self.caret], size, 500);
        let shift = (caret - area.w + 8.0).max(0.0);
        let (mid, tall) = (area.y + area.h / 2.0, size * 1.24);
        c.clip(area, || {
            if self.all {
                let a = c.accent;
                let w = g.measure(&self.text, size, 500);
                c.fill(rect(area.x - shift, mid - tall * 0.57, w, tall * 1.14), 6.0, rgba(a.r, a.g, a.b, 0.35));
            }
            c.text(g, &self.text, rect(area.x - shift, area.y, 9000.0, area.h), size, 500, white(1.0), Align::Left);
        });
        if caret_on {
            c.fill(rect(area.x + caret - shift + 0.5, mid - tall / 2.0, 2.0, tall), 1.0, c.accent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editing() {
        let none = HWND::default();
        let mut f = Field::new("grüße an");
        assert_eq!(f.key(none, 0x08, true), Edit::Changed);
        assert_eq!(f.text, "grüße ");
        (0..3).for_each(|_| assert_eq!(f.key(none, 0x25, false), Edit::Moved));
        f.key(none, 0x08, false);
        assert_eq!(f.text, "grße ");
        f.key(none, 0x41, true);
        f.insert("x");
        assert_eq!(f.text, "x");
        assert_eq!(f.key(none, 0x70, false), Edit::No);
    }
}
