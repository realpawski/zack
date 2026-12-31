#![windows_subsystem = "windows"]

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::w;
use zack::ui::Start;
use zack::{install, ui};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);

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
        match install::install(has("--silent")) {
            Ok(Some(exe)) => {
                let _ = std::process::Command::new(exe).spawn();
            }
            Ok(None) => {}
            Err(e) => install::report(&e),
        }
        return;
    }

    // SAFETY: the mutex lives until the process ends.
    let running = unsafe { CreateMutexW(None, false, w!("Local\\ZackIsRunning")).is_ok() && GetLastError() == ERROR_ALREADY_EXISTS };
    if running {
        install::tell_running(has("--panel") as usize);
        return;
    }
    let start = if has("--background") {
        Start::Quiet
    } else if has("--panel") {
        Start::Panel
    } else {
        Start::Search
    };
    if let Err(e) = ui::run(start) {
        install::report(&e);
    }
}
