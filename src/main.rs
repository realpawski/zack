#![windows_subsystem = "windows"]

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::w;
use zack::sys::taskbar;
use zack::ui::Start;
use zack::{config, install, rec, text, ui};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    if let Some(pid) = args.iter().position(|a| a == "--guard").and_then(|i| args.get(i + 1)?.parse().ok()) {
        return taskbar::guard(pid);
    }
    if let Some(c) = config::load() {
        text::set_lang(c.lang);
    }

    if has("--recorder") {
        let ask = if has("setup") { rec::ui::Ask::Setup } else { rec::ui::Ask::Area };
        if let Err(e) = rec::ui::run(ask) {
            install::report(&e);
        }
        return;
    }
    if has("--uninstall") {
        if let Err(e) = install::uninstall(has("--silent")) {
            install::report(&e);
        }
        return;
    }
    if has("--quit") {
        install::tell_running(2);
        return;
    }
    if has("--install") || install::is_setup() {
        if let Err(e) = install::run(has("--silent"), has("--updated")) {
            install::report(&e);
        }
        return;
    }

    // A test version may run next to the installed one.
    let name = if cfg!(debug_assertions) { w!("Local\\ZackTestIsRunning") } else { w!("Local\\ZackIsRunning") };
    // SAFETY: the mutex lives until the process ends.
    let running = unsafe { CreateMutexW(None, false, name).is_ok() && GetLastError() == ERROR_ALREADY_EXISTS };
    if running {
        install::tell_running(if has("--settings") { 3 } else { has("--panel") as usize });
        return;
    }
    let start = if has("--updated") {
        Start::Updated
    } else if has("--background") {
        Start::Quiet
    } else if has("--panel") {
        Start::Panel
    } else if has("--settings") {
        Start::Settings
    } else {
        Start::Search
    };
    if let Err(e) = ui::run(start) {
        install::report(&e);
    }
}
