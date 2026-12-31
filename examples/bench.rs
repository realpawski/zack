//! Measures the engine on this machine: `cargo run --release --example bench -- <folder> [queries...]`
use std::sync::RwLock;
use std::time::{Duration, Instant};
use zack::index::*;

fn ms(d: Duration) -> String {
    format!("{:.2} ms", d.as_secs_f64() * 1e3)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(args.next().expect("folder for the index"));
    let queries: Vec<String> = args.collect();
    if open_latest(&dir).is_none() {
        let t = Instant::now();
        let quick = scan::Progress { quick: true, ..Default::default() };
        build(&dir.join("quick"), &quick).unwrap();
        println!("quick scan      {}   {} entries", ms(t.elapsed()), open_latest(&dir.join("quick")).unwrap().len());
        if std::env::var_os("QUICK_ONLY").is_some() {
            return;
        }
        let t = Instant::now();
        build(&dir, &Default::default()).unwrap();
        println!("first scan      {}", ms(t.elapsed()));
    }
    let t = Instant::now();
    let ix = open_latest(&dir).unwrap();
    println!("open            {}", ms(t.elapsed()));
    println!("entries         {}   file {} MB", ix.len(), ix.base.file_size() / 1_000_000);
    let t = Instant::now();
    let h = ix.search("readme", Filter::All, 60);
    println!("first search    {}   ({} hits)", ms(t.elapsed()), h.total);
    let ix = RwLock::new(ix);
    let t = Instant::now();
    let c = catch_up(&ix);
    println!("journal         {}   {:?}", ms(t.elapsed()), c);
    let g = ix.read().unwrap();
    let defaults = ["e", "mood", "readme", "main rs", ".mp4", "zzzqqq"].map(String::from).to_vec();
    for q in if queries.is_empty() { &defaults } else { &queries } {
        let mut times: Vec<Duration> = (0..20)
            .map(|_| {
                let t = Instant::now();
                std::hint::black_box(g.search(q, Filter::All, 60));
                t.elapsed()
            })
            .collect();
        times.sort();
        let h = g.search(q, Filter::All, 60);
        println!("{q:<15} median {}   worst {}   {} hits", ms(times[10]), ms(times[19]), h.total);
        if !queries.is_empty() {
            h.ids.iter().take(8).for_each(|&i| println!("    {}", g.full_path(i)));
        }
    }
}
