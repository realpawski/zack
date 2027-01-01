//! What the pages of the hub look like.

use super::*;

const BIG: f32 = 18.5;

/// The light at the lower edge, a different one on every page.
fn light(p: Page) -> Color {
    match p {
        Page::Music => rgba(0.72, 0.75, 0.82, 1.0),
        Page::Mixer => rgba(0.32, 0.36, 1.0, 1.0),
        Page::Timer => rgba(1.0, 0.22, 0.20, 1.0),
        Page::List => rgba(0.10, 0.85, 0.45, 1.0),
        Page::Clips => rgba(1.0, 0.58, 0.16, 1.0),
        Page::Files => rgba(0.16, 0.62, 1.0, 1.0),
        Page::Discord => rgba(0.36, 0.42, 1.0, 1.0),
        Page::More => rgba(0.68, 0.30, 1.0, 1.0),
    }
}

const RED: Color = rgba(0.93, 0.26, 0.28, 1.0);
/// Speaking.
const GREEN: Color = rgba(0.20, 0.86, 0.48, 1.0);

/// "now", "5 min", "2 h"
fn age(since: Instant) -> String {
    match since.elapsed().as_secs() / 60 {
        0 => t("now").to_owned(),
        m if m < 60 => format!("{m} min"),
        m => format!("{} h", m / 60),
    }
}

fn file_name(path: &str) -> &str {
    path.trim_end_matches('\\').rsplit('\\').next().unwrap_or(path)
}

/// The beginning of a text on a single line.
fn gist(s: &str) -> String {
    let mut out = String::new();
    for w in s.split_whitespace() {
        out += if out.is_empty() { "" } else { " " };
        out += w;
        if out.len() > 200 {
            return out.chars().take(200).collect();
        }
    }
    out
}

impl Hub {
    pub(super) fn paint(&self, x: &Ctx, height: f32) {
        let Some(c) = &self.pop.canvas else { return };
        let g = &x.gfx;
        // Only the lower corners are round; the rest disappears above the edge.
        c.clip(rect(-MARGIN, 0.0, WIDTH + 2.0 * MARGIN, height + MARGIN), || {
            let all = rect(0.0, -RADIUS, WIDTH, height + RADIUS);
            c.panel(all, RADIUS, all);
            c.fill(all, RADIUS, rgba(0.0, 0.0, 0.0, 0.52));
            let tint = self.tint.filter(|_| self.page == Page::Music).unwrap_or(light(self.page));
            c.glow(all.inset(1.0), RADIUS - 1.0, tint, 0.30);
        });
        // Rows that are still growing into view end at the lower edge.
        c.clip(rect(0.0, 0.0, WIDTH, height), || {
            for (hot, r) in self.spots(x) {
                self.spot(x, g, c, hot, r);
            }
            match self.page {
                Page::Music => self.music(x, g, c),
                Page::Mixer => self.mixer(g, c),
                Page::Timer => {
                    let now = x.timer.get();
                    c.dot_text(&now.text(), 28.0, 62.0, 7.2, if now.running() { c.accent } else { white(0.95) });
                }
                Page::List => self.list(x, g, c),
                Page::Clips => self.clips(x, g, c),
                Page::Files => self.files(g, c),
                Page::Discord => self.discord(x, g, c),
                Page::More => {}
            }
            self.scrollbar(c);
        });
    }

    fn spot(&self, x: &Ctx, g: &Gfx, c: &Canvas, hot: Hot, r: Rect) {
        let hover = self.hot == Some(hot);
        let soft = |a: f32| white(if hover { 0.20 } else { a });
        match hot {
            Hot::Tab(p) => {
                let on = p == self.page;
                if on || hover {
                    c.fill(r, 16.0, white(if on { 0.20 } else { 0.10 }));
                }
                c.icon(g, p.icon(), r, 16.0, white(if on { 1.0 } else { 0.66 }));
                if p == Page::Discord && self.in_call() {
                    c.dot(r.right() - 9.0, r.y + 8.0, 3.5, if self.call.mute || self.call.deaf { RED } else { GREEN });
                }
            }
            Hot::Lyrics | Hot::Clear => {
                let Some((_, label, on)) = self.corner(&x.config) else { return };
                c.fill(r, 16.0, if on { white(if hover { 0.86 } else { 0.96 }) } else { soft(0.10) });
                c.text(g, label, r, 13.0, 600, if on { INK } else { white(0.88) }, Align::Center);
            }
            Hot::Add => {
                c.fill(r, 16.0, soft(0.14));
                c.icon(g, if self.adding.is_some() { '\u{E711}' } else { '\u{E710}' }, r, 13.0, white(0.95));
            }
            Hot::SwitchOn => {
                c.fill(r, 18.0, white(if hover { 0.86 } else { 0.96 }));
                c.text(g, t("Switch on"), r, 14.0, 600, INK, Align::Center);
            }
            Hot::Connect => {
                c.fill(r, 18.0, white(if hover { 0.86 } else { 0.96 }));
                c.text(g, self.connect_label(), r, 14.0, 600, INK, Align::Center);
            }
            Hot::Step(i) => {
                c.fill(r, 16.0, soft(0.12));
                c.text(g, self.step_label(i), r, 13.0, 600, white(0.95), Align::Center);
            }
            Hot::Mic | Hot::Headset | Hot::Leave => {
                let (icon, on) = match hot {
                    Hot::Mic if self.call.mute || self.call.deaf => ('\u{EC54}', true),
                    Hot::Mic => ('\u{E720}', false),
                    Hot::Headset => ('\u{E95B}', self.call.deaf),
                    _ => ('\u{E778}', false),
                };
                let (x, y) = (r.x + 22.0, r.y + 22.0);
                let red = rgba(RED.r, RED.g, RED.b, if hover { 0.82 } else { 1.0 });
                c.dot(x, y, 22.0, if on { red } else { soft(0.13) });
                c.icon(g, icon, r, 18.0, white(0.98));
                if hot == Hot::Headset && on {
                    c.line(g, &[(x - 9.0, y - 9.0), (x + 9.0, y + 9.0)], 4.6, red);
                    c.line(g, &[(x - 9.0, y - 9.0), (x + 9.0, y + 9.0)], 1.8, white(0.98));
                }
            }
            Hot::Tool(i) => {
                c.fill(r, 16.0, soft(0.09));
                let w = TOOLS[i];
                let name = match w {
                    Which::Planner => t("Week planner"),
                    Which::Loader => t("Downloader"),
                    Which::Board => t("Board"),
                    Which::Search => t("Search"),
                    Which::Panel => t("Quick settings"),
                    Which::Recorder => t("Recorder"),
                    _ => t("Settings"),
                };
                c.icon(g, w.icon(), rect(r.x + 10.0, r.y, 30.0, r.h), 17.0, white(0.92));
                c.text(g, name, rect(r.x + 46.0, r.y, r.w - 52.0, r.h), 13.0, 600, white(0.92), Align::Left);
            }
            Hot::Preset(m) => {
                c.fill(r, 16.0, soft(0.10));
                c.text(g, &format!("{m} min"), r, 13.5, 600, white(0.92), Align::Center);
            }
            Hot::Minute(m) => {
                c.fill(r, 16.0, soft(0.10));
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
            // Drawn together with their rows.
            Hot::Seek | Hot::Mute(_) | Hot::Level(_) | Hot::Row(_) | Hot::Remove(_) => {}
        }
    }

    fn nothing(&self, g: &Gfx, c: &Canvas, text: &str) {
        c.text(g, text, rect(24.0, TOP, WIDTH - 48.0, EMPTY - TOP - 16.0), 15.5, 500, white(0.6), Align::Center);
    }

    fn scrollbar(&self, c: &Canvas) {
        let (len, seen) = (self.len(), self.shown().len());
        if seen == 0 || len <= self.fits() {
            return;
        }
        let area = rect(WIDTH - 9.0, TOP + 4.0, 3.0, self.height() - TOP - 24.0);
        let part = area.h * seen as f32 / len as f32;
        let at = area.y + (area.h - part) * self.first as f32 / self.last().max(1) as f32;
        c.fill(rect(area.x, at, area.w, part), 1.5, white(0.32));
    }

    fn music(&self, x: &Ctx, g: &Gfx, c: &Canvas) {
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
        c.text(g, &m.title, rect(116.0, 66.0, w, 28.0), BIG, 600, white(1.0), Align::Left);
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
        if self.wordy {
            self.lyrics(x, g, c, m.position());
        }
    }

    fn lyrics(&self, x: &Ctx, g: &Gfx, c: &Canvas, at: f64) {
        let (first, second) = (rect(28.0, 166.0, WIDTH - 56.0, 30.0), rect(28.0, 196.0, WIDTH - 56.0, 24.0));
        let say = |s: &str| c.text(g, s, first, 14.5, 500, white(0.55), Align::Left);
        let lines = match self.words(x) {
            Some(Found::Lines(l)) => l,
            Some(Found::Nothing) => return say(t("No lyrics for this song")),
            Some(Found::Offline) => return say(t("lrclib.net does not answer")),
            _ => return say(t("Asking lrclib.net …")),
        };
        // Long lines get a little smaller before they are cut off.
        let line = |i: usize, r: Rect, size: f32, weight: i32, color: Color| {
            let Some((_, text)) = lines.get(i) else { return };
            let text = if text.is_empty() { "· · ·" } else { text };
            let fit = (r.w / g.measure(text, size, weight).max(1.0)).clamp(0.78, 1.0);
            c.text(g, text, r, size * fit, weight, color, Align::Left);
        };
        match line_at(&lines, at) {
            Some(i) => {
                line(i, first, BIG, 600, white(1.0));
                line(i + 1, second, 15.0, 500, white(0.48));
            }
            None => line(0, first, BIG, 600, white(0.48)),
        }
    }

    fn mixer(&self, g: &Gfx, c: &Canvas) {
        let list = self.channels();
        if list.is_empty() {
            return self.nothing(g, c, t("No sound device"));
        }
        for (n, i) in self.shown().enumerate() {
            let Some(x) = list.get(i) else { continue };
            let r = self.place(n);
            let (hover, moving) = (self.hot == Some(Hot::Mute(i)), self.hot == Some(Hot::Level(i)) || self.drag == Some(i));
            let a = if x.muted { 0.42 } else { 1.0 };
            let pic = rect(r.x + 10.0, r.y + 6.0, 28.0, 28.0);
            if hover {
                c.fill(rect(r.x, r.y, 178.0, r.h), 14.0, white(0.09));
            }
            match &x.icon {
                Icon::Named(name) => match self.pictures.get(name) {
                    Some(b) => c.picture(b, pic, 6.0, a, false),
                    None => c.icon(g, '\u{E74C}', pic, 18.0, white(0.8 * a)),
                },
                Icon::Glyph(i) => c.icon(g, *i, pic, 18.0, white(0.95 * a)),
            }
            let name = rect(r.x + 50.0, r.y, 126.0, r.h);
            c.text(g, &x.name, name, 14.5, 600, white(0.96 * a), Align::Left);
            let line = rect(r.x + 194.0, r.y + r.h / 2.0 - 3.0, 256.0, 6.0);
            let at = line.x + line.w * x.value.clamp(0.0, 1.0);
            c.fill(line, 3.0, white(0.18));
            c.fill(rect(line.x, line.y, at - line.x, line.h), 3.0, white(if x.muted { 0.25 } else { 0.62 }));
            c.dot(at, line.y + 3.0, if moving { 9.5 } else { 8.0 }, white(if x.muted { 0.5 } else { 1.0 }));
            let number = rect(r.right() - 56.0, r.y, 40.0, r.h);
            c.text(g, &format!("{}", (x.value * 100.0).round()), number, 14.0, 500, white(0.72 * a), Align::Right);
        }
    }

    /// Background of a row and the cross that appears on it.
    fn row(&self, g: &Gfx, c: &Canvas, r: Rect, i: usize) -> bool {
        let over = matches!(self.hot, Some(Hot::Row(x) | Hot::Remove(x)) if x == i);
        if over {
            c.fill(r, 14.0, white(0.09));
            let x = rect(r.right() - 38.0, r.y + 4.0, 32.0, 32.0);
            if self.hot == Some(Hot::Remove(i)) {
                c.fill(x, 16.0, white(0.14));
            }
            c.icon(g, '\u{E711}', x, 11.0, white(0.85));
        }
        over
    }

    fn list(&self, x: &Ctx, g: &Gfx, c: &Canvas) {
        let ring = |y: f32, color: Color| c.ellipse(rect(29.0, y + 12.0, 16.0, 16.0), color, Some(1.6));
        if let Some(f) = &self.adding {
            c.fill(rect(16.0, TOP, WIDTH - 32.0, ROW - 4.0), 14.0, white(0.10));
            ring(TOP, white(0.4));
            f.draw(c, g, rect(58.0, TOP, WIDTH - 58.0 - 32.0, ROW - 4.0), 15.0, t("What is to do?"), x.caret_on.get());
        } else if self.tasks.is_empty() {
            return self.nothing(g, c, t("Nothing on your list"));
        }
        for (n, i) in self.shown().enumerate() {
            let (Some(task), r) = (self.tasks.get(i), self.place(n)) else { continue };
            self.row(g, c, r, i);
            let words = rect(58.0, r.y, r.w - 90.0, r.h);
            if task.done {
                let green = light(Page::List);
                c.dot(37.0, r.y + 20.0, 9.0, green);
                c.icon(g, '\u{E73E}', rect(27.0, r.y + 10.0, 20.0, 20.0), 10.0, INK);
                let w = g.measure(&task.text, 15.0, 500).min(words.w);
                c.fill(rect(words.x, r.y + r.h / 2.0 + 1.0, w, 1.2), 0.0, white(0.4));
            } else {
                ring(r.y, white(0.75));
            }
            c.text(g, &task.text, words, 15.0, 500, white(if task.done { 0.42 } else { 0.96 }), Align::Left);
        }
    }

    fn clips(&self, x: &Ctx, g: &Gfx, c: &Canvas) {
        if x.clipboard.is_none() {
            return c.text(
                g,
                t("Zack can remember what you copy"),
                rect(24.0, TOP, WIDTH - 48.0, 34.0),
                15.0,
                500,
                white(0.7),
                Align::Center,
            );
        }
        if self.clips.is_empty() {
            return self.nothing(g, c, t("Nothing copied yet"));
        }
        for (n, i) in self.shown().enumerate() {
            let (Some(clip), r) = (self.clips.get(i), self.place(n)) else { continue };
            let over = self.row(g, c, r, i);
            let pic = rect(r.x + 8.0, r.y + 5.0, 44.0, 30.0);
            let (icon, text) = match &clip.content {
                Content::Text(s) if s.starts_with("https://") || s.starts_with("http://") => ('\u{E71B}', gist(s)),
                Content::Text(s) => ('\u{E8D2}', gist(s)),
                Content::Files(f) => {
                    let more = if f.len() > 1 { format!("  +{}", f.len() - 1) } else { String::new() };
                    ('\u{E8B7}', format!("{}{more}", file_name(&f[0])))
                }
                Content::Picture { width, height, .. } => ('\u{E8B9}', format!("{width} × {height}")),
            };
            match self.small.get(&clip.id) {
                Some(b) => c.picture(b, pic, 6.0, 1.0, true),
                None => {
                    c.fill(pic, 8.0, white(0.08));
                    c.icon(g, icon, pic, 15.0, white(0.75));
                }
            }
            c.text(g, &text, rect(r.x + 64.0, r.y, r.w - 138.0, r.h), 14.5, 500, white(0.95), Align::Left);
            if !over {
                c.text(g, &age(clip.when), rect(r.right() - 74.0, r.y, 62.0, r.h), 12.5, 500, white(0.5), Align::Right);
            }
        }
    }

    fn files(&self, g: &Gfx, c: &Canvas) {
        if self.shelf.is_empty() {
            let r = rect(TILE.x, TILE.y, WIDTH - 48.0, TILE.h);
            c.fill(r, 18.0, white(0.05));
            c.stroke(r.inset(0.5), 18.0, white(0.16), 1.0);
            return c.text(g, t("Drop files here"), r, 15.5, 500, white(0.65), Align::Center);
        }
        for (n, i) in self.shown().enumerate() {
            let (Some(f), r) = (self.shelf.get(i), self.place(n)) else { continue };
            let over = matches!(self.hot, Some(Hot::Row(x) | Hot::Remove(x)) if x == i);
            c.fill(r, 16.0, white(if over { 0.15 } else { 0.07 }));
            let pic = rect(r.x + 12.0, r.y + 10.0, r.w - 24.0, 58.0);
            match self.pictures.get(f) {
                Some(b) => c.icon_picture(b, pic),
                None => c.icon(g, '\u{E8A5}', pic, 26.0, white(0.7)),
            }
            c.text(g, file_name(f), rect(r.x + 8.0, r.y + 74.0, r.w - 16.0, 22.0), 12.0, 500, white(0.9), Align::Center);
            if over {
                let x = rect(r.right() - 28.0, r.y + 4.0, 24.0, 24.0);
                c.dot(x.x + 12.0, x.y + 12.0, 11.0, rgba(0.0, 0.0, 0.0, if self.hot == Some(Hot::Remove(i)) { 0.85 } else { 0.55 }));
                c.icon(g, '\u{E711}', x, 9.0, white(0.95));
            }
        }
    }
}

impl Hub {
    fn discord(&self, x: &Ctx, g: &Gfx, c: &Canvas) {
        if !self.known {
            return self.steps(g, c);
        }
        match &self.call.stage {
            Stage::Absent => self.nothing(g, c, t("Discord is not running")),
            Stage::Waiting => self.nothing(g, c, t("Say yes in the Discord window")),
            Stage::Ask => self.question(g, c, t("Discord asks you once whether Zack may do this")),
            Stage::Trouble(why) => self.question(g, c, &format!("Discord: {why}")),
            Stage::Ready => self.talk(x, g, c),
        }
    }
    fn question(&self, g: &Gfx, c: &Canvas, s: &str) {
        c.text(g, s, rect(24.0, TOP, WIDTH - 48.0, 34.0), 15.0, 500, white(0.7), Align::Center);
    }

    /// What has to be done once before Discord lets Zack in.
    fn steps(&self, g: &Gfx, c: &Canvas) {
        let head = if self.wrong {
            t("That is no application ID. It has 17 to 20 digits.")
        } else {
            t("Discord wants to know an app of yours first. It is free.")
        };
        let color = if self.wrong { rgba(1.0, 0.55, 0.52, 1.0) } else { white(0.62) };
        c.text(g, head, rect(26.0, TOP, WIDTH - 52.0, 30.0), 14.0, 500, color, Align::Left);
        let list = [
            (t("Create an application"), t("New Application, any name")),
            (t("Open its page OAuth2"), t("Switch on Public Client, add this address under Redirects")),
            (t("Copy the application ID"), t("It is on the page General Information")),
        ];
        for (i, (name, about)) in list.into_iter().enumerate() {
            let y = TOP + 36.0 + i as f32 * ROW;
            c.dot(40.0, y + 20.0, 13.0, white(0.13));
            c.text(g, &(i + 1).to_string(), rect(27.0, y + 7.0, 26.0, 26.0), 13.0, 600, white(0.95), Align::Center);
            let w = WIDTH - 66.0 - 24.0 - g.measure(self.step_label(i), 13.0, 600) - 42.0;
            c.text(g, name, rect(66.0, y + 1.0, w, 21.0), 14.5, 600, white(0.96), Align::Left);
            c.text(g, about, rect(66.0, y + 21.0, w, 17.0), 12.0, 400, white(0.56), Align::Left);
        }
    }

    fn talk(&self, _: &Ctx, g: &Gfx, c: &Canvas) {
        let inside = self.in_call();
        let w = WIDTH - 52.0 - if inside { 156.0 } else { 106.0 };
        let (name, about) = if inside {
            let n = self.call.people.len();
            (discord::title(&self.call), if n > 1 { format!("{n} {}", t("people")) } else { t("Nobody else is here").to_owned() })
        } else {
            (t("You are not in a call").to_owned(), t("Microphone and headset work all the same").to_owned())
        };
        c.text(g, &name, rect(26.0, TOP - 1.0, w, 27.0), BIG, 600, white(1.0), Align::Left);
        c.text(g, &about, rect(26.0, TOP + 25.0, w, 20.0), 13.5, 400, white(0.6), Align::Left);
        if !inside {
            return;
        }
        for (n, i) in self.shown().enumerate() {
            let (Some(p), r) = (self.call.people.get(i), self.place(n)) else { continue };
            let pic = rect(r.x + (r.w - 50.0) / 2.0, r.y + 5.0, 50.0, 50.0);
            let quiet = if p.deaf || p.mute { 0.55 } else { 1.0 };
            if p.speaking {
                c.ellipse(pic.inset(-4.0), GREEN, Some(2.6));
            }
            match self.pictures.get(&p.face) {
                Some(b) => c.picture(b, pic, 25.0, quiet, true),
                None => {
                    c.dot(pic.x + 25.0, pic.y + 25.0, 25.0, white(0.15 * quiet));
                    let first = p.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
                    c.text(g, &first, pic, 21.0, 600, white(0.95 * quiet), Align::Center);
                }
            }
            if p.mute || p.deaf {
                let (x, y) = (pic.right() - 7.0, pic.bottom() - 7.0);
                c.dot(x, y, 11.0, rgba(0.09, 0.09, 0.11, 1.0));
                c.dot(x, y, 9.0, RED);
                let icon = if p.deaf { '\u{E74F}' } else { '\u{EC54}' };
                c.icon(g, icon, rect(x - 9.0, y - 9.0, 18.0, 18.0), 9.5, white(1.0));
            }
            let a = if p.speaking { 1.0 } else { 0.78 * quiet.max(0.75) };
            c.text(g, &p.name, rect(r.x, r.y + 60.0, r.w, 20.0), 12.5, 600, white(a), Align::Center);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_texts() {
        assert_eq!(gist("  fn main() {\r\n\t  x\n}"), "fn main() { x }");
        assert_eq!(gist(&"ü".repeat(999)).chars().count(), 200);
        assert_eq!((file_name(r"C:\a\b.txt"), file_name(r"C:\a\"), file_name(r"D:\")), ("b.txt", "a", "D:"));
    }
}
