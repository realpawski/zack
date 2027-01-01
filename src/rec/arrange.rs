//! Where camera and screen lie in the finished video, and what happens when somebody pulls at them.
//! Everything here is in pixels of the video, except for what is seen of a source, which is in its own pixels.

use super::gpu::{H, Part, W};

const WIDE: f32 = W as f32;
const HIGH: f32 = H as f32;
/// Something closer than this to a line snaps onto it.
const NEAR: f32 = 14.0;
/// How small and how large a frame can get.
pub const LEAST: f32 = 120.0;
pub const MOST: f32 = 4.0 * WIDE;
const CLOSEST: f32 = 10.0;

/// A frame in the video and the part of the source that fills it. Nothing is ever stretched.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pane {
    pub frame: Part,
    /// How close, from 1, and how far from the middle (-1 to 1).
    pub zoom: f32,
    pub shift: (f32, f32),
}

/// Camera and screen of the ready-made layouts.
pub const LAYOUTS: [[Part; 2]; 4] = [
    [part(0.0, 0.0, WIDE, 1312.0), part(0.0, 1312.0, WIDE, 608.0)],
    [part(0.0, 0.0, WIDE, 960.0), part(0.0, 960.0, WIDE, 960.0)],
    [part(0.0, 0.0, WIDE, 608.0), part(0.0, 608.0, WIDE, 1312.0)],
    [part(60.0, 150.0, 440.0, 440.0), part(0.0, 0.0, WIDE, HIGH)],
];

const fn part(x: f32, y: f32, w: f32, h: f32) -> Part {
    Part { x, y, w, h }
}

/// Lines on which things snap, across and down.
#[derive(Default)]
pub struct Lines {
    /// For the middle of what is moved.
    pub middles: [Vec<f32>; 2],
    pub edges: [Vec<f32>; 2],
}

/// The lines that were hit.
pub type Guides = (Option<f32>, Option<f32>);

impl Pane {
    pub const fn new(frame: Part) -> Pane {
        Pane { frame, zoom: 1.0, shift: (0.0, 0.0) }
    }
    pub fn aspect(&self) -> f32 {
        self.frame.w / self.frame.h
    }
    /// The part of a source of this size that can be seen.
    pub fn view(&self, size: (f32, f32)) -> Part {
        Part::crop(size.0, size.1, self.aspect(), self.zoom, self.shift.0, self.shift.1)
    }

    /// Shows a part of the source: around `x`, `y` and `w` wide, or as near to that as possible.
    fn show(self, size: (f32, f32), x: f32, y: f32, w: f32) -> Pane {
        let all = Part::crop(size.0, size.1, self.aspect(), 1.0, 0.0, 0.0);
        let zoom = (all.w / w).clamp(1.0, CLOSEST);
        let one = |middle: f32, seen: f32, size: f32| {
            let spare = size - seen;
            if spare < 1.0 { 0.0 } else { ((middle - seen / 2.0) / spare * 2.0 - 1.0).clamp(-1.0, 1.0) }
        };
        Pane { zoom, shift: (one(x, all.w / zoom, size.0), one(y, all.h / zoom, size.1)), ..self }
    }

    /// Moves the picture inside of its frame.
    pub fn pan(self, size: (f32, f32), dx: f32, dy: f32) -> Pane {
        let v = self.view(size);
        let k = v.w / self.frame.w;
        self.show(size, v.x + v.w / 2.0 - dx * k, v.y + v.h / 2.0 - dy * k, v.w)
    }

    /// Goes closer or further away. What is at `u`, `v` (0 to 1 inside the frame) stays there.
    pub fn zoomed(self, size: (f32, f32), k: f32, u: f32, v: f32) -> Pane {
        let old = self.view(size);
        let k = (self.zoom * k).clamp(1.0, CLOSEST) / self.zoom;
        let (w, h) = (old.w / k, old.h / k);
        self.show(size, old.x + u * (old.w - w) + w / 2.0, old.y + v * (old.h - h) + h / 2.0, w)
    }

    /// The whole source in a frame of its own shape, as wide as before.
    pub fn whole(self, size: (f32, f32)) -> Pane {
        let f = self.frame;
        let h = (f.w * size.1 / size.0).clamp(LEAST, MOST);
        let top = f.y <= 0.0; // stays at the edge it lies on
        let low = !top && f.y + f.h >= HIGH - 0.5;
        let y = if top {
            f.y
        } else if low {
            f.y + f.h - h
        } else {
            f.y + (f.h - h) / 2.0
        };
        Pane::new(whole_pixels(Part { y, h, ..f }))
    }

    pub fn render(&self) -> String {
        let f = self.frame;
        format!("{} {} {} {} {:.4} {:.4} {:.4}", f.x, f.y, f.w, f.h, self.zoom, self.shift.0, self.shift.1)
    }
    pub fn parse(s: &str) -> Option<Pane> {
        let n: Vec<f32> = s.split_whitespace().map(|x| x.parse().ok().filter(|x: &f32| x.is_finite())).collect::<Option<_>>()?;
        let [x, y, w, h, zoom, dx, dy] = n[..] else { return None };
        let (w, h) = (w.clamp(LEAST, MOST), h.clamp(LEAST, MOST));
        let one = |v: f32| v.clamp(-1.0, 1.0);
        Some(Pane { frame: inside(Part { x, y, w, h }), zoom: zoom.clamp(1.0, CLOSEST), shift: (one(dx), one(dy)) })
    }
}

/// Which of the two lies on top: the smaller one, as it would be hidden otherwise.
pub fn camera_in_front(cam: &Pane, screen: &Pane) -> bool {
    cam.frame.w * cam.frame.h <= screen.frame.w * screen.frame.h
}

/// Keeps the middle in the video, so that nothing can get lost outside.
pub fn inside(f: Part) -> Part {
    Part { x: f.x.clamp(-f.w / 2.0, WIDE - f.w / 2.0), y: f.y.clamp(-f.h / 2.0, HIGH - f.h / 2.0), ..f }
}

/// Edges between two pixels would be blurred.
pub fn whole_pixels(f: Part) -> Part {
    let (x, y) = (f.x.round(), f.y.round());
    Part { x, y, w: (f.x + f.w).round() - x, h: (f.y + f.h).round() - y }
}

/// Moves the middle of something onto a line of `middles`, or an edge of it onto one of `edges`, if one is near.
fn snapped(at: f32, half: f32, middles: &[f32], edges: &[f32]) -> (f32, Option<f32>) {
    let edges = edges.iter().flat_map(|&l| [(l + half, l), (l - half, l)]);
    let all = middles.iter().map(|&l| (l, l)).chain(edges);
    let best = all.min_by(|a, b| (a.0 - at).abs().total_cmp(&(b.0 - at).abs()));
    best.filter(|b| (b.0 - at).abs() < NEAR).map_or((at, None), |b| (b.0, Some(b.1)))
}

pub fn moved(f: Part, dx: f32, dy: f32, lines: &Lines) -> (Part, Guides) {
    let (x, gx) = snapped((f.x + f.w / 2.0 + dx).clamp(0.0, WIDE), f.w / 2.0, &lines.middles[0], &lines.edges[0]);
    let (y, gy) = snapped((f.y + f.h / 2.0 + dy).clamp(0.0, HIGH), f.h / 2.0, &lines.middles[1], &lines.edges[1]);
    (inside(Part { x: x - f.w / 2.0, y: y - f.h / 2.0, ..f }), (gx, gy))
}

/// Pulls an edge or a corner, `grip` being -1, 0 or 1 across and down. Corners keep the shape unless `free`.
pub fn sized(f: Part, grip: (i8, i8), d: (f32, f32), free: bool, limits: (f32, f32), lines: &Lines) -> (Part, Guides) {
    let (from, size, g, d) = ([f.x, f.y], [f.w, f.h], [grip.0 as f32, grip.1 as f32], [d.0, d.1]);
    // The opposite edge stays where it is.
    let fixed = |i: usize| if g[i] > 0.0 { from[i] } else { from[i] + size[i] };
    let near = |i: usize, at: f32| {
        let all = lines.edges[i].iter().chain(&lines.middles[i]).copied();
        all.min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs())).filter(|l| (l - at).abs() < NEAR)
    };
    let (mut new, mut guides) = (size, [None; 2]);
    if g[0] != 0.0 && g[1] != 0.0 && !free {
        let k = 1.0 + (g[0] * d[0] * f.w + g[1] * d[1] * f.h) / (f.w * f.w + f.h * f.h);
        let hit = [0, 1].map(|i| {
            let at = fixed(i) + g[i] * size[i] * k;
            near(i, at).map(|l| ((l - at).abs(), (l - fixed(i)) * g[i] / size[i], i, l))
        });
        let best = hit.into_iter().flatten().min_by(|a, b| a.0.total_cmp(&b.0));
        let wish = best.map_or(k, |b| b.1);
        let k = wish.max(limits.0 / f.w.min(f.h)).min(limits.1 / f.w.max(f.h));
        if let Some((_, _, i, l)) = best.filter(|_| k == wish) {
            guides[i] = Some(l);
        }
        new = [f.w * k, f.h * k];
    } else {
        for i in 0..2 {
            if g[i] != 0.0 {
                let at = fixed(i) + g[i] * size[i] + d[i];
                let hit = near(i, at);
                let wish = (hit.unwrap_or(at) - fixed(i)) * g[i];
                new[i] = wish.clamp(limits.0, limits.1);
                guides[i] = hit.filter(|_| new[i] == wish);
            }
        }
    }
    let start = |i: usize| if g[i] < 0.0 { from[i] + size[i] - new[i] } else { from[i] };
    (inside(Part { x: start(0), y: start(1), w: new[0], h: new[1] }), (guides[0], guides[1]))
}

#[cfg(test)]
mod tests {
    use super::*;
    const HD: (f32, f32) = (1920.0, 1080.0);

    fn near(a: Part, b: Part) -> bool {
        [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h].iter().all(|d| d.abs() < 0.6)
    }
    fn lines() -> Lines {
        Lines { middles: [vec![540.0], vec![960.0]], edges: [vec![0.0, 1080.0], vec![0.0, 1920.0]] }
    }

    #[test]
    fn layouts_lie_inside_the_video() {
        for [c, s] in LAYOUTS {
            for p in [c, s] {
                assert!(p.x >= 0.0 && p.y >= 0.0 && p.x + p.w <= WIDE && p.y + p.h <= HIGH, "{p:?}");
            }
            let apart = c.y + c.h == s.y && s.y + s.h == HIGH;
            assert!(apart || camera_in_front(&Pane::new(c), &Pane::new(s)), "the camera would be hidden");
        }
    }
    #[test]
    fn the_picture_follows_the_mouse() {
        let p = Pane::new(LAYOUTS[0][0]);
        let q = p.pan(HD, 90.0, 200.0);
        assert!(q.shift.0 < 0.0 && q.shift.1 == 0.0, "nothing to move up or down without zoom: {q:?}");
        // One step of the mouse is one step of the picture.
        assert!(((p.view(HD).x - q.view(HD).x) / q.view(HD).w * 1080.0 - 90.0).abs() < 0.1);
        assert_eq!(p.pan(HD, -9000.0, 0.0).shift.0, 1.0);
        let close = Pane { zoom: 2.0, ..p };
        assert!(close.pan(HD, 0.0, 10.0).shift.1 < 0.0);
    }
    #[test]
    fn zooming_keeps_what_is_below_the_mouse() {
        let p = Pane { zoom: 1.5, ..Pane::new(LAYOUTS[0][0]) };
        let (a, b) = (p.view(HD), p.zoomed(HD, 1.3, 0.3, 0.6).view(HD));
        assert!((a.x + 0.3 * a.w - b.x - 0.3 * b.w).abs() < 0.5 && (a.y + 0.6 * a.h - b.y - 0.6 * b.h).abs() < 0.5);
        assert_eq!(p.zoomed(HD, 0.01, 0.5, 0.5).zoom, 1.0);
        assert!((p.zoomed(HD, 99.0, 0.5, 0.5).zoom - CLOSEST).abs() < 0.001);
    }
    #[test]
    fn a_new_shape_shows_as_much_as_possible() {
        let p = Pane { frame: part(0.0, 0.0, 1080.0, 607.5), ..Pane::new(LAYOUTS[0][0]) };
        assert!(near(p.view(HD), part(0.0, 0.0, 1920.0, 1080.0)), "{:?}", p.view(HD));
        for (w, h) in [(1080.0, 130.0), (130.0, 1900.0)] {
            let b = Pane { frame: part(0.0, 0.0, w, h), zoom: 1.7, shift: (1.0, -1.0) }.view(HD);
            assert!(b.x >= 0.0 && b.y >= 0.0 && b.x + b.w <= 1920.1 && b.y + b.h <= 1080.1);
            assert!((b.w / b.h * h / w - 1.0).abs() < 0.01, "stretched: {b:?}");
        }
    }
    #[test]
    fn whole_shows_everything() {
        let p = Pane { zoom: 3.0, ..Pane::new(LAYOUTS[0][0]) }.whole(HD);
        assert!(near(p.frame, part(0.0, 0.0, 1080.0, 608.0)) && p.view(HD).w > 1918.0);
        let p = Pane::new(part(0.0, 960.0, 1080.0, 960.0)).whole(HD);
        assert_eq!(p.frame.y + p.frame.h, 1920.0);
    }
    #[test]
    fn moving_snaps_to_edges_and_the_middle() {
        let go = |x: f32| {
            let (p, g) = moved(part(0.0, 0.0, 200.0, 200.0), x, 300.0, &lines());
            (p.x, g.0)
        };
        assert_eq!(go(445.0), (440.0, Some(540.0)));
        assert_eq!(go(10.0), (0.0, Some(0.0)));
        assert_eq!(go(870.0), (880.0, Some(1080.0)));
        assert_eq!(go(340.0), (340.0, None), "an edge in the middle means nothing");
        assert_eq!(go(9000.0).0, 980.0, "the middle stays inside");
        assert_eq!(moved(part(0.0, 0.0, 200.0, 200.0), 445.0, 0.0, &Lines::default()).0.x, 445.0);
    }
    #[test]
    fn corners_keep_the_shape_and_edges_change_it() {
        let f = part(200.0, 300.0, 640.0, 360.0);
        let go = |grip, dx, dy, free| sized(f, grip, (dx, dy), free, (LEAST, MOST), &lines());
        for (grip, dx, dy) in [((1, 1), 90.0, 40.0), ((-1, -1), -90.0, 10.0), ((1, -1), 60.0, -99.0), ((-1, 1), 100.0, 0.0)] {
            let p = go(grip, dx, dy, false).0;
            assert!((p.w / p.h - 640.0 / 360.0).abs() < 0.001, "{p:?}");
            assert!(if grip.0 > 0 { p.x == f.x } else { (p.x + p.w - 840.0).abs() < 0.01 }, "the other side moved: {p:?}");
            assert!(if grip.1 > 0 { p.y == f.y } else { (p.y + p.h - 660.0).abs() < 0.01 }, "the other side moved: {p:?}");
        }
        assert_eq!(go((1, 0), 50.0, 70.0, false).0, part(200.0, 300.0, 690.0, 360.0));
        assert_eq!(go((0, -1), 50.0, 70.0, false).0, part(200.0, 370.0, 640.0, 290.0));
        assert_eq!(go((1, 1), 50.0, 70.0, true).0, part(200.0, 300.0, 690.0, 430.0));
        assert_eq!(go((1, 0), 230.0, 0.0, false), (part(200.0, 300.0, 880.0, 360.0), (Some(1080.0), None)));
        let (p, g) = go((-1, -1), -195.0, -110.0, false);
        assert!(p.x.abs() < 0.01 && g == (Some(0.0), None), "{p:?} {g:?}");
        assert_eq!(go((1, 0), -5000.0, 0.0, false).0.w, LEAST);
        assert!(go((1, 1), -5000.0, -5000.0, false).0.h >= LEAST - 0.01);
    }
    #[test]
    fn panes_survive_a_restart() {
        let p = Pane { frame: part(-20.0, 1312.0, 1080.0, 608.0), zoom: 1.25, shift: (-0.5, 1.0) };
        assert_eq!(Pane::parse(&p.render()), Some(p));
        for bad in ["", "1 2 3", "1 2 3 4 5 6 x", "NaN 0 1 1 1 0 0"] {
            assert_eq!(Pane::parse(bad), None);
        }
        let f = Pane::parse("99999 -99999 1 99999 0 5 -5").unwrap();
        assert!(f.frame.w == LEAST && f.frame.x < WIDE && f.zoom == 1.0 && f.shift == (1.0, -1.0));
    }
}
