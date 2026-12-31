//! Entries per second for one drive: `cargo run --release --example scanbench -- C 16 20` (drive, threads, max seconds)
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use zack::index::{scan, volume};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let letter = a[0].as_bytes()[0];
    let (threads, max) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let v: Vec<_> = volume::fixed_volumes().into_iter().filter(|v| v.letter == letter).collect();
    let p = scan::Progress::default();
    let t = Instant::now();
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Relaxed) && t.elapsed() < Duration::from_secs(max) {
                std::thread::sleep(Duration::from_millis(50));
            }
            p.cancel.store(true, Relaxed);
        });
        scan::scan(&v, &p, threads);
        let (n, s) = (p.count.load(Relaxed), t.elapsed().as_secs_f64());
        println!("{} threads={threads}: {n} entries in {s:.1}s = {:.0}/s", a[0], n as f64 / s);
        done.store(true, Relaxed);
    });
}
