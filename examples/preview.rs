//! `cargo run --example preview -- <folder>`: writes raw pictures of the windows (see assets/make_shots.py).
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("output folder"));
    if let Some(l) = std::env::args().nth(2).and_then(|l| zack::text::Lang::from_code(&l)) {
        zack::text::set_lang(l);
    }
    let scale = std::env::args().nth(3).map_or(2.0, |s| s.parse().unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    // A made-up evening sky, so no real desktop ends up in a screenshot.
    let sky = |x: f32, y: f32| {
        let glow = (1.0 - ((x - 0.25).powi(2) + (y - 0.2).powi(2)).sqrt() * 1.3).max(0.0);
        let dusk = (1.0 - ((x - 0.9).powi(2) + (y - 0.85).powi(2)).sqrt() * 1.2).max(0.0);
        let c = |a: f32, g: f32, d: f32| (a + g * glow + d * dusk).min(255.0) as u8;
        [c(70.0, 130.0, 90.0), c(45.0, 125.0, 10.0), c(28.0, 45.0, 120.0)]
    };
    for s in zack::ui::preview::shots(scale, sky).unwrap() {
        std::fs::write(dir.join(format!("{}-{}x{}.bgra", s.name, s.width, s.height)), &s.pixels).unwrap();
    }
}
