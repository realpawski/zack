//! `cargo run --example preview -- <folder>`: writes raw pictures of the windows (see assets/make_shots.py).
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("output folder"));
    if let Some(l) = std::env::args().nth(2).and_then(|l| zack::text::Lang::from_code(&l)) {
        zack::text::set_lang(l);
    }
    let scale = std::env::args().nth(3).map_or(2.0, |s| s.parse().unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    // A made-up evening sky, so no real desktop ends up in a screenshot. The same one is in make_shots.py.
    let sky = |x: f32, y: f32| {
        let near = |cx: f32, cy: f32| 1.0 / ((x - cx).powi(2) + (y - cy).powi(2) + 0.05).powi(2);
        let (a, b, c) = (near(0.0, 0.0), near(0.75, 0.3), near(1.0, 1.1));
        let mix = |p: f32, q: f32, r: f32| ((a * p + b * q + c * r) / (a + b + c)) as u8;
        [mix(255.0, 246.0, 178.0), mix(92.0, 150.0, 188.0), mix(108.0, 196.0, 255.0)]
    };
    for s in zack::ui::preview::shots(scale, sky).unwrap() {
        std::fs::write(dir.join(format!("{}-{}x{}.bgra", s.name, s.width, s.height)), &s.pixels).unwrap();
    }
}
