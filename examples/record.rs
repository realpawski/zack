//! `cargo run --release --example record -- <window title> <video as camera> <pid for sound> <output.mp4> <seconds>`
//! More words: `30`, `half`, and overlays as `<x>,<y>,<width>,<file>`.
//! Records without touching anybody's screen, camera or microphone: a window and a video stand in for them.
use std::path::PathBuf;
use std::time::Duration;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
use windows::core::{HSTRING, PCWSTR};
use zack::engine::Notify;
use zack::rec::screen::Source;
use zack::rec::session::{Cmd, Session};
use zack::rec::setup::{NONE, Over, Setup};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [title, video, pid, out, seconds, rest @ ..] = a.as_slice() else { panic!("see the first line of this file") };
    // SAFETY: NUL-terminated string.
    let window = unsafe { FindWindowW(PCWSTR::null(), &HSTRING::from(title)) }.expect("window");
    let setup = Setup {
        camera: if video.is_empty() { NONE.into() } else { format!("file:{video}") },
        mic: NONE.into(),
        sound_gain: 1.0,
        fps: if rest.iter().any(|r| r == "30") { 30 } else { 60 },
        half: rest.iter().any(|r| r == "half"),
        over: rest
            .iter()
            .filter_map(|r| {
                let p: Vec<&str> = r.splitn(4, ',').collect();
                let [x, y, w, file] = p[..] else { return None };
                Some(Over { file: file.into(), on: true, x: x.parse().ok()?, y: y.parse().ok()?, w: w.parse().ok()? })
            })
            .collect(),
        ..Default::default()
    };
    let s = Session::start(setup, Notify::new(HWND::default()), 0, 0);
    s.send(Cmd::Area(Some(Source::Window(window.0 as isize)), pid.parse().ok()));
    std::thread::sleep(Duration::from_millis(1500));
    println!("{:?}", s.shared.status.lock().unwrap());
    s.send(Cmd::Record(PathBuf::from(out)));
    std::thread::sleep(Duration::from_secs_f32(seconds.parse().unwrap()));
    println!("{:?}", s.shared.status.lock().unwrap());
    s.send(Cmd::Stop);
    std::thread::sleep(Duration::from_millis(1200));
    println!("{:?}", s.shared.status.lock().unwrap());
    if let Some(i) = s.shared.preview.lock().unwrap().take() {
        std::fs::write(format!("{out}-{}x{}.bgra", i.width, i.height), i.pixels).unwrap();
    }
}
