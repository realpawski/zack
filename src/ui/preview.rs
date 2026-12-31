//! Renders the windows with invented content, for the README and for checking the design.

use super::*;
use crate::engine::{Results, Row, Target};
use crate::index::Kind;
use crate::sys::audio::{Device, Level};
use crate::sys::{Media, State};

pub struct Shot {
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA.
    pub pixels: Vec<u8>,
}

/// `wallpaper` returns BGR for a position between 0 and 1.
pub fn shots(scale: f32, wallpaper: impl Fn(f32, f32) -> [u8; 3]) -> Result<Vec<Shot>> {
    let gfx = Gfx::new()?;
    let glass = |w: f32, h: f32| {
        let (sw, sh) = ((w / 10.0) as u32, (h / 10.0) as u32);
        let px = (0..sw * sh).flat_map(|i| {
            let [b, g, r] = wallpaper((i % sw) as f32 / sw as f32, (i / sw) as f32 / sh as f32);
            [b, g, r, 255]
        });
        Glass::from_pixels(sw, sh, px.collect())
    };
    let none = HWND::default();
    let canvas =
        |w: f32, h: f32| Canvas::new(&gfx, ((w + 2.0 * MARGIN) * scale) as i32, ((h + 2.0 * MARGIN) * scale) as i32, scale, &glass(w, h));
    let shot = |name, c: &Canvas| Shot { name, width: c.w as u32, height: c.h as u32, pixels: c.pixels() };
    let dir = std::env::temp_dir().join("zack-preview");
    let (engine, _) = Engine::start(none, dir.join("none-needed"));
    engine.quit();
    let system = System::start(Notify::new(none));
    let config = Config::default();
    let ctx = Ctx { gfx: &gfx, engine: &engine, system: &system, config: &config };
    let mut out = Vec::new();

    let mut s = Search::new(Pop::new(none, search::WIDTH, search::HEIGHT, false));
    s.pop.canvas = Some(canvas(search::WIDTH, search::HEIGHT)?);
    for (name, text) in [("bar", ""), ("search", "mood")] {
        let rows = [
            ("moodboard final.jpg", "Pictures › Room", Kind::Picture),
            ("Mood", "Pictures", Kind::Folder),
            ("mood edit.mp4", "Videos › January", Kind::Video),
            ("moody bass.wav", "Music › Samples", Kind::Music),
            ("mood for the kitchen.docx", "Documents › Home", Kind::Document),
            ("moodlight.rs", "Projects › lamp › src", Kind::Code),
        ];
        let mut rows: Vec<Row> = rows
            .iter()
            .map(|r| Row { title: r.0.into(), sub: r.1.into(), kind: r.2, target: Target::File(format!("C:\\{}", r.0)) })
            .collect();
        rows.push(Row {
            title: text.into(),
            sub: t("Im Web suchen", "Search the web").into(),
            kind: Kind::File,
            target: Target::Web(String::new()),
        });
        s.demo(text, Results { query: text.into(), rows, total: 185, took: Duration::from_micros(7100) });
        let c = s.pop.canvas.as_ref().unwrap();
        c.begin(0.0);
        s.draw(&ctx, s.height());
        c.finish();
        out.push(shot(name, c));
    }

    let mut p = Panel::new(Pop::new(none, panel::WIDTH, panel::MAX_HEIGHT, true));
    p.pop.canvas = Some(canvas(panel::WIDTH, panel::MAX_HEIGHT)?);
    let level = |name: &str, value| Some(Level { name: name.into(), value, muted: false });
    p.on_state(State {
        out: level(t("Kopfhörer", "Headphones"), 0.62),
        mic: level(t("Mikrofon", "Desk microphone"), 0.8),
        outputs: vec![
            Device { id: "a".into(), name: "A".into(), active: true },
            Device { id: "b".into(), name: "B".into(), active: false },
        ],
        brightness: Some(0.74),
        wifi: Some(true),
        bluetooth: Some(true),
        dark: true,
        awake: false,
        media: Some(Media { title: "Slow Bloom".into(), artist: "Mochi & the Rain".into(), playing: true, art: None }),
    });
    let c = p.pop.canvas.as_ref().unwrap();
    let h = p.height();
    c.begin(panel::MAX_HEIGHT - h);
    p.draw(&ctx, h);
    c.finish();
    out.push(shot("panel", c));
    Ok(out)
}
