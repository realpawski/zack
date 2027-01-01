//! Renders the windows with invented content, for the README and for checking the design.

use super::*;
use crate::discord::{Call, Person, Stage};
use crate::engine::{Image, Results, Row};
use crate::index::Kind;
use crate::sys::Media;
use crate::sys::audio::{Device, Level, Voice};
use crate::sys::clipboard::Content;

pub struct Shot {
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA.
    pub pixels: Vec<u8>,
}

/// A soft abstract picture, so no real photo is needed.
fn art(seed: u32) -> Image {
    const N: u32 = 240;
    let s = seed as f32;
    let px = (0..N * N).flat_map(|i| {
        let (x, y) = ((i % N) as f32 / N as f32, (i / N) as f32 / N as f32);
        let hill = |at: f32, f: f32| ((x * f + s * 1.7).sin() * 0.08 + at - y < 0.0) as u8 as f32;
        let sun = (1.0 - ((x - 0.3 - s * 0.13 % 0.4).powi(2) + (y - 0.32).powi(2)).sqrt() * 3.2).clamp(0.0, 1.0);
        let c = |p: f32| 0.42 + 0.34 * (s * 1.9 + p + y * 1.6).sin() + sun * 0.4 - 0.16 * hill(0.62, 5.0) - 0.16 * hill(0.8, 9.0);
        [c(0.4), c(2.1), c(3.9)].map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8).into_iter().chain([255])
    });
    Image { width: N, height: N, pixels: px.collect() }
}

fn clips() -> Vec<Content> {
    let i = art(6);
    vec![
        Content::Text("Meet at the north entrance, 18:30".into()),
        Content::Picture { png: Arc::default(), width: 1920, height: 1080, small: Arc::new(i) },
        Content::Text("https://github.com/realpawski/zack".into()),
        Content::Files(vec!["C:\\floor plan.pdf".into(), "C:\\lamp.png".into()]),
    ]
}

/// Something see-through that can lie on a recording: a ring, a star or a bar.
fn sticker(kind: u32) -> Image {
    const N: u32 = 240;
    let px = (0..N * N).flat_map(|i| {
        let (x, y) = ((i % N) as f32 / 120.0 - 1.0, (i / N) as f32 / 120.0 - 1.0);
        let (r, a) = (x.hypot(y), y.atan2(x));
        let (inside, c) = match kind {
            0 => (0.14 - (r - 0.8).abs(), [1.0, 0.72, 0.45]),
            1 => (0.72 + 0.2 * (a * 5.0 + std::f32::consts::PI).sin() - r, [0.25, 0.8, 1.0]),
            _ => (0.3 - ((x.abs() - 0.62).max(0.0)).hypot(y), [0.45, 0.35, 1.0]),
        };
        let k = (inside * 60.0).clamp(0.0, 1.0);
        c.map(|v: f32| (v * k * 255.0) as u8).into_iter().chain([(k * 255.0) as u8])
    });
    Image { width: N, height: N, pixels: px.collect() }
}

/// What the recorder makes of a camera above, a program below and a star on the seam.
fn vertical() -> Image {
    const W: u32 = 486;
    const H: u32 = 864;
    let (a, b) = (art(3), art(8));
    let px = (0..W * H).flat_map(|i| {
        let (x, y) = (i % W, i / W);
        let (from, x, y) = if y < 590 { (&a, x * 199 / W + 20, y * 239 / 590) } else { (&b, x * 239 / W, (y - 590) * 134 / 274 + 60) };
        let at = ((y * 240 + x) * 4) as usize;
        from.pixels[at..at + 4].to_vec()
    });
    let mut i = Image { width: W, height: H, pixels: px.collect() };
    let star = sticker(1);
    for y in 0..150 {
        for x in 0..150 {
            let from = &star.pixels[((y * 240 / 150 * 240 + x * 240 / 150) * 4) as usize..][..4];
            let to = &mut i.pixels[(((y + 515) * W + x + 300) * 4) as usize..][..4];
            (0..3).for_each(|c| to[c] = from[c] + (to[c] as u32 * (255 - from[3] as u32) / 255) as u8);
        }
    }
    i
}

/// `wallpaper` returns BGR for a position between 0 and 1.
pub fn shots(scale: f32, wallpaper: impl Fn(f32, f32) -> [u8; 3]) -> Result<Vec<Shot>> {
    let gfx = Gfx::new()?;
    let glass = |w: f32, h: f32| {
        let (sw, sh) = ((w / 10.0) as u32, ((h / 10.0) as u32).max(4));
        let px = (0..sw * sh).flat_map(|i| {
            let [b, g, r] = wallpaper((i % sw) as f32 / sw as f32, (i / sw) as f32 / sh as f32);
            [b, g, r, 255]
        });
        Glass::from_pixels(sw, sh, px.collect())
    };
    let canvas = |g: &Gfx, w: f32, h: f32, m: f32| {
        let mut c = Canvas::new(g, ((w + 2.0 * m) * scale) as i32, ((h + 2.0 * m) * scale) as i32, scale, &glass(w, h))?;
        c.margin = m;
        Ok::<_, windows::core::Error>(c)
    };
    let shot = |name, c: &Canvas| Shot { name, width: c.w as u32, height: c.h as u32, pixels: c.pixels() };
    let none = HWND::default();
    let config = Config { win_key: true, bar: true, notch: true, lyrics: true, ..Default::default() };
    let mut views = make_views(none, &config, false, &|_, _| Ok(none))?;
    let mut ctx = Ctx {
        gfx,
        engine: Engine::idle(none),
        system: System::start(Notify::new(none)),
        config: config.clone(),
        clipboard: Some(Clipboard::demo(clips())),
        discord: None,
        timer: Cell::default(),
        caret_on: Cell::new(true),
    };
    let mut out = Vec::new();
    let mut take = |name, v: &mut dyn View| {
        let c = v.pop().canvas.as_ref().unwrap();
        c.begin(0.0);
        v.draw(&ctx, v.height());
        c.finish();
        out.push(shot(name, c));
    };
    (views.peek.pop.width, views.peek.pop.max_height) = peek::Peek::size_for(3);
    for w in Which::WINDOWS {
        let p = views.get(w).pop_mut();
        p.canvas = Some(canvas(&ctx.gfx, p.width, p.max_height, MARGIN)?);
    }

    for (name, text) in [("start", ""), ("search", "mood")] {
        let rows = [
            ("moodboard final.jpg", "Pictures › Room", Kind::Picture),
            ("Mood", "Pictures", Kind::Folder),
            ("mood edit.mp4", "Videos › January", Kind::Video),
            ("moody bass.wav", "Music › Samples", Kind::Music),
            ("mood for the kitchen.docx", "Documents › Home", Kind::Document),
            ("moodlight.rs", "Projects › lamp › src", Kind::Code),
        ];
        let row =
            |r: &(&str, &str, Kind)| Row { title: r.0.into(), sub: r.1.into(), kind: r.2, target: Target::File(format!("C:\\{}", r.0)) };
        let mut rows: Vec<Row> = rows.iter().map(row).collect();
        let web = Target::Web(String::new());
        rows.push(Row { title: text.into(), sub: t("Search the web").into(), kind: Kind::File, target: web });
        views.search.demo(text, Results { query: text.into(), rows, total: 185, took: Duration::from_micros(7100) });
        take(name, &mut views.search);
    }

    let level = |name: &str, value| Some(Level { name: name.into(), value, muted: false });
    let media = Media {
        title: "Slow Bloom".into(),
        artist: "Mochi & the Rain".into(),
        playing: true,
        at: 64.0,
        length: 180.0,
        seen: None,
        art: Some(Arc::new(art(3))),
    };
    let voices = [("Browser", 0.45), ("Games", 0.3), ("Music", 0.8)];
    let state = State {
        battery: Some((80, false)),
        out: level("Headphones", 0.62),
        mic: level("Desk microphone", 0.8),
        outputs: vec![
            Device { id: "a".into(), name: "A".into(), active: true },
            Device { id: "b".into(), name: "B".into(), active: false },
        ],
        brightness: Some(0.74),
        wifi: Some(true),
        bluetooth: Some(true),
        dark: true,
        awake: false,
        media: Some(media),
        voices: voices
            .map(|(name, value)| Voice { key: name.into(), name: name.into(), icon: name.into(), value, muted: value == 0.3 })
            .into(),
    };
    views.panel.on_state(&ctx, state.clone());
    take("panel", &mut views.panel);
    views.settings.installed = true;
    views.settings.draft.lyrics = false; // as it comes
    take("settings", &mut views.settings);
    views.settings.draft.recorder = true;
    views.settings.area_key = Some(Setup::default().pick_key);
    take("settings-recorder", &mut views.settings);
    views.news.demo("0.3.0");
    take("update", &mut views.news);

    views.hub.on_state(&ctx, state.clone());
    let files = ["moodboard final.jpg", "floor plan.pdf", "lamp.png", "rain loop.wav"];
    let files: Vec<_> = files.into_iter().zip(5..).map(|(f, i)| (f, art(i))).collect();
    let apps: Vec<_> = voices.iter().zip([2, 8, 3]).map(|(v, i)| (v.0, art(i))).collect();
    let words = [(60.0, "Petals on the window, counting every drop"), (68.0, "we were never in a hurry anyway"), (75.0, "")];
    let tasks = [(false, "Water the plants"), (false, "Send Mia the photos"), (true, "Pick a lamp"), (false, "Book the train")];
    views.hub.demo(&words, &tasks, &files, &apps);
    take("music", &mut views.hub);
    for (name, page) in [
        ("mixer", Page::Mixer),
        ("timer", Page::Timer),
        ("list", Page::List),
        ("clipboard", Page::Clips),
        ("shelf", Page::Files),
        ("more", Page::More),
    ] {
        views.hub.turn_to(&ctx, page);
        take(name, &mut views.hub);
    }

    let week = [
        (0, 4, "Desk tour"),
        (1, 3, "Book club"),
        (2, 3, "Study with me"),
        (3, 2, "Room makeover"),
        (4, 1, "Tokyo list"),
        (4, 2, "Playlist night"),
        (6, 0, "Call grandma"),
    ];
    views.planner.demo(&week, &art);
    take("planner", &mut views.planner);

    views.loader.demo(&art);
    take("downloader", &mut views.loader);

    let cat = "270 300 262 262 280 274 300 274 318 262 310 300 316 340 312 380 268 380 264 340 270 300";
    let board = format!(
        "box\t0\t330 130 330 220\t\nbox\t0\t450 350 90 34\t\nbox\t1\t200 384 560 34\t\nbox\t2\t220 320 64 64\t\npen\t1\t{}\t\n\
         note\t2\t120 470 220 100\tlamp that looks like the moon\ntext\t1\t560 500 160 36\tcat goes here\narrow\t0\t640 490 690 430\t\npicture\t0\t800 110 190 190\ta\n",
        cat.split(' ')
            .enumerate()
            .map(|(i, n)| (n.parse::<f32>().unwrap() + if i % 2 == 0 { 400.0 } else { 4.0 }).to_string())
            .collect::<Vec<_>>()
            .join(" ")
    );
    views.board.demo(&board, &art);
    take("board", &mut views.board);

    views.peek.demo(&["Pictures", "Floor plans", "Room ideas"], &art(98), &[art(4), art(11), art(9)]);
    take("windows", &mut views.peek);

    // The recorder, which is not one of the windows above because it is a program of its own.
    {
        use crate::rec::camera::{Device, Seen};
        use crate::rec::layer::{GRID, Look, Why};
        use crate::rec::session::Status;
        use crate::rec::setup::Over;
        use crate::rec::ui::{form, live};
        let pop = |w, h| -> Result<Pop> {
            let mut p = Pop::new(none, w, h, Place::Middle);
            p.canvas = Some(canvas(&ctx.gfx, w, h, MARGIN)?);
            Ok(p)
        };
        let mut s = Setup { done: true, ..Default::default() };
        let status = Status { camera: Seen::On(1920, 1080, 60), ..Default::default() };
        let mut l = live::Live::new(pop(live::Live::size(false).0, live::Live::size(false).1)?);
        l.draw(&ctx.gfx, &s, true);
        out.push(shot("recorder-empty", l.pop.canvas.as_ref().unwrap()));
        (l.chosen, l.program, l.status, l.levels) = (true, "Games".into(), status.clone(), [0.3, 0.12]);
        l.show_picture(&vertical());
        l.draw(&ctx.gfx, &s, true);
        out.push(shot("recorder", l.pop.canvas.as_ref().unwrap()));
        l.started = Instant::now().checked_sub(Duration::from_secs(83));
        l.hot = Some(live::Hot::Record);
        l.draw(&ctx.gfx, &s, true);
        out.push(shot("recorder-running", l.pop.canvas.as_ref().unwrap()));
        // Moving the star while the setup is open.
        let file = |n: &str| format!("C:\\{n}");
        let star = Over { file: file("star.webm"), on: true, x: 833.0, y: 1311.0, w: 333.0 };
        s.over = vec![star];
        l.status.looks = vec![Look { file: file("star.webm"), size: (240, 240), grid: [u32::MAX; GRID], failed: None }];
        let mut big = live::Live::new(pop(live::Live::size(true).0, live::Live::size(true).1)?);
        (big.chosen, big.program, big.status, big.levels) = (true, "Games".into(), l.status.clone(), l.levels);
        (big.editing, big.with_form, big.picked) = (true, true, Some(live::Item::Over(0)));
        big.hot = Some(live::Hot::Item(live::Item::Over(0)));
        big.show_picture(&vertical());
        big.draw(&ctx.gfx, &s, true);
        out.push(shot("recorder-overlay", big.pop.canvas.as_ref().unwrap()));
        (big.picked, big.hot) = (Some(live::Item::Camera), Some(live::Hot::Item(live::Item::Camera)));
        big.draw(&ctx.gfx, &s, true);
        out.push(shot("recorder-arrange", big.pop.canvas.as_ref().unwrap()));
        (s.cam.frame, big.pulling) = (crate::rec::gpu::Part { x: 130.0, y: 210.0, w: 820.0, h: 560.0 }, true);
        big.guides = (Some(540.0), None);
        big.draw(&ctx.gfx, &s, true);
        out.push(shot("recorder-pulling", big.pop.canvas.as_ref().unwrap()));
        s.set_layout(0);
        (l.started, l.hot) = (None, None);
        l.note = Some(live::Note::Saved("C:\\Videos\\Zack 2027-01-01 18-30-12.mp4".into()));
        l.draw(&ctx.gfx, &s, true);
        out.push(shot("recorder-done", l.pop.canvas.as_ref().unwrap()));
        let mut f = form::Form::new(pop(form::WIDTH, form::HEIGHT)?);
        f.cameras = vec![Device { id: "a".into(), name: "Desk camera".into() }];
        (f.status, f.levels, s.camera) = (status, l.levels, "a".into());
        s.over.clear();
        f.draw(&ctx.gfx, &s);
        out.push(shot("recorder-setup-empty", f.pop.canvas.as_ref().unwrap()));
        for (i, n) in ["ring.png", "star.webm", "bar.gif", "photo.jpg"].into_iter().enumerate() {
            s.over.push(Over { file: file(n), on: i != 2, x: 0.0, y: 0.0, w: 100.0 });
            f.thumbs.push((file(n), Ok(if i < 3 { sticker(i as u32) } else { art(5) })));
        }
        f.draw(&ctx.gfx, &s);
        out.push(shot("recorder-setup", f.pop.canvas.as_ref().unwrap()));
        s.over.extend((0..4).map(|_| Over { file: file("gone.mov"), on: true, x: 0.0, y: 0.0, w: 100.0 }));
        f.thumbs.push((file("gone.mov"), Err(Why::Missing)));
        let r = f.place_of(&ctx.gfx, &s, form::Hot::Over(6));
        f.on_move(&ctx.gfx, &mut s, r.x + 9.0, r.y + 20.0);
        f.draw(&ctx.gfx, &s);
        out.push(shot("recorder-setup-full", f.pop.canvas.as_ref().unwrap()));
    }

    views.banner.demo(
        &ctx.gfx,
        &[
            ("Claude is finished", "The lamp page is ready. Have a look before it goes online.", art(2)),
            ("Mia (#garden)", "@you are we still on for tonight? I can bring the projector and something to eat", art(8)),
        ],
    );
    let mut take = |ctx: &Ctx, name, v: &mut dyn View| {
        let c = v.pop().canvas.as_ref().unwrap();
        c.begin(0.0);
        v.draw(ctx, v.height());
        c.finish();
        out.push(shot(name, c));
    };
    take(&ctx, "banner", &mut views.banner);

    ctx.config.discord = true;
    views.hub.turn_to(&ctx, Page::Discord);
    take(&ctx, "discord-steps", &mut views.hub);
    let person = |(i, (name, mute, speaking)): (usize, (&str, bool, bool))| Person {
        id: i.to_string(),
        name: name.into(),
        face: name.into(),
        mute,
        deaf: i == 5,
        speaking,
    };
    let names = [("You", false, false), ("Mia", false, true), ("Jonas", true, false), ("Aiko", false, false), ("Sam", false, true)];
    let more = [("Noor", true, false), ("Leo from next door", false, false)];
    views.hub.demo(&[], &[], &[], &[("Mia", art(8)), ("Jonas", art(2)), ("Aiko", art(5)), ("Sam", art(12))]);
    let call = |stage, n: usize| Call {
        stage,
        channel: if n > 0 { "1".into() } else { String::new() },
        name: if n > 0 { "Garden talk".into() } else { String::new() },
        people: names.into_iter().chain(more).take(n).enumerate().map(person).collect(),
        me: "0".into(),
        mute: n > 5,
        deaf: n > 5,
    };
    for (name, c) in [
        ("discord", call(Stage::Ready, 5)),
        ("discord-full", call(Stage::Ready, 7)),
        ("discord-alone", call(Stage::Ready, 0)),
        ("discord-ask", call(Stage::Ask, 0)),
        ("discord-trouble", call(Stage::Trouble("Invalid Client ID".into()), 0)),
        ("discord-off", call(Stage::Absent, 0)),
    ] {
        ctx.discord = Discord::demo(c);
        views.hub.refresh(&ctx);
        take(&ctx, name, &mut views.hub);
    }

    let c = canvas(&ctx.gfx, 1440.0, bar::STRIP + 6.0, 0.0)?;
    let mut c = c;
    c.shadow = 5.0;
    let apps = [("a", 1, 0), ("b", 3, 0), ("c", 0, 0), ("d", 1, 3), ("e", 0, 0), ("f", 1, 1)];
    Bar::demo(&ctx, &c, state, &apps, &|k| {
        let i = art(k.as_bytes()[0] as u32);
        c.upload(i.width, i.height, &i.pixels)
    });
    out.push(shot("bar", &c));
    Ok(out)
}
