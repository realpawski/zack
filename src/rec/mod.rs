//! The recorder, an optional extra: camera above, a part of the screen below, as one tall video.
//!
//! It runs as a process of its own (`zack --recorder`). While it is switched off or not in use it
//! costs nothing, and a camera driver that crashes cannot take search or taskbar with it.

pub mod arrange;
pub mod camera;
pub mod file;
pub mod gpu;
pub mod layer;
pub mod screen;
pub mod session;
pub mod setup;
pub mod sound;
pub mod ui;
mod webm;

use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// The clock that screen, camera and sound share, in units of 100 ns.
pub fn now() -> i64 {
    let (mut t, mut f) = (0, 1);
    // SAFETY: valid out pointers; neither call can fail on a supported Windows.
    unsafe {
        let _ = QueryPerformanceCounter(&mut t);
        let _ = QueryPerformanceFrequency(&mut f);
    }
    (t as i128 * 10_000_000 / f.max(1) as i128) as i64
}
