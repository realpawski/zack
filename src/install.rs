//! Installing means: copy one file into the user's own program folder. No admin rights needed.

use crate::config;
use crate::rec::ui as rec;
use crate::sys::{RUN, autostart, registry, set_autostart, shell, taskbar};
use crate::text::{set_lang, t, wide};
use crate::ui::{self, MAIN_CLASS, MSG_COMMAND, Start};
use std::io;
use std::path::PathBuf;
use std::time::Duration;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Zack";

fn dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Programs").join("Zack"))
}
fn link() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Start Menu\Programs\Zack.lnk"))
}

/// Whether this very file is the installed one, and not a copy that runs from somewhere else.
pub fn is_installed() -> bool {
    let own = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    own.is_some() && own == dir().and_then(|d| d.join("zack.exe").canonicalize().ok())
}

fn ask(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let text = wide(text);
    let title = wide("Zack");
    // SAFETY: NUL-terminated strings.
    unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), style | MB_SETFOREGROUND) }
}

/// Sends a command to the running copy, if there is one.
pub fn tell_running(cmd: usize) -> bool {
    // SAFETY: plain window lookup and message.
    unsafe {
        let Ok(h) = FindWindowW(MAIN_CLASS, None) else { return false };
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        PostMessageW(Some(h), MSG_COMMAND, WPARAM(cmd), LPARAM(0)).is_ok()
    }
}

/// Two commands from the recorder: it is listening for a new shortcut, and it is done.
pub const KEYS_OFF: usize = 5;
pub const KEYS_ON: usize = 4;

/// Returns whether a copy was running.
fn stop_running() -> bool {
    let running = tell_running(2);
    // A recording that is still running is finished and kept.
    if rec::tell(rec::Ask::Quit) || running {
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(100));
            // SAFETY: plain window lookup.
            if unsafe { FindWindowW(MAIN_CLASS, None).is_err() && FindWindowW(rec::CLASS, None).is_err() } {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(300)); // until the file is free
    }
    running
}

/// The downloaded file is called ZackSetup.exe; that name alone turns it into the installer.
pub fn is_setup() -> bool {
    std::env::current_exe().ok().and_then(|p| Some(p.file_stem()?.to_string_lossy().to_lowercase().contains("setup"))).unwrap_or(false)
}

/// Lets the user choose the settings, installs, and starts the program. `silent` keeps things as they are.
pub fn run(silent: bool, updated: bool) -> io::Result<()> {
    let was_running = stop_running(); // its shortcuts would get in the way while choosing new ones
    let choice = if silent {
        Some((None, !dir().is_some_and(|d| d.join("zack.exe").exists()) || autostart()))
    } else {
        ui::run(Start::Setup).map_err(io::Error::other)?.map(|(c, a)| (Some(c), a))
    };
    let Some((settings, start_with_windows)) = choice else {
        if let Some(exe) = dir().map(|d| d.join("zack.exe")).filter(|e| was_running && e.exists()) {
            std::process::Command::new(exe).arg("--background").spawn()?;
        }
        return Ok(());
    };
    if let Some(c) = &settings {
        config::save(c)?;
        set_lang(c.lang);
    }
    let exe = install(start_with_windows)?;
    let mut start = std::process::Command::new(exe);
    if updated {
        start.args(["--background", "--updated"]);
    }
    start.spawn()?;
    Ok(())
}

fn install(start_with_windows: bool) -> io::Result<PathBuf> {
    let dir = dir().ok_or_else(|| io::Error::other("no user profile"))?;
    std::fs::create_dir_all(&dir)?;
    let exe = dir.join("zack.exe");
    // Swapped in one step, so a power cut never leaves half a program.
    let new = dir.join("zack.new");
    std::fs::copy(std::env::current_exe()?, &new)?;
    let mut tries = 0;
    while let Err(e) = std::fs::rename(&new, &exe) {
        // The old copy may need a moment to end.
        tries += 1;
        if tries > 50 {
            let _ = std::fs::remove_file(&new);
            return Err(e);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    shell::init_com();
    if let Some(l) = link() {
        shell::shortcut(&l, &exe, t("Files, apps and quick settings")).map_err(io::Error::other)?;
    }
    let p = exe.display().to_string();
    for (name, value) in [
        ("DisplayName", "Zack"),
        ("DisplayVersion", env!("CARGO_PKG_VERSION")),
        ("DisplayIcon", &p),
        ("InstallLocation", &dir.display().to_string()),
        ("UninstallString", &format!("\"{p}\" --uninstall")),
        ("QuietUninstallString", &format!("\"{p}\" --uninstall --silent")),
    ] {
        registry::set_text(UNINSTALL, name, value);
    }
    for (name, value) in [("NoModify", 1), ("NoRepair", 1), ("EstimatedSize", std::fs::metadata(&exe)?.len() as u32 / 1024)] {
        registry::set_u32(UNINSTALL, name, value);
    }
    set_autostart(false);
    if start_with_windows {
        registry::set_text(RUN, "Zack", &format!("\"{p}\" --background"));
    }
    Ok(exe)
}

pub fn uninstall(silent: bool) -> io::Result<()> {
    if !silent && ask(t("Remove Zack and its search index? Your week plan and board stay."), MB_YESNO | MB_ICONQUESTION) != IDYES {
        return Ok(());
    }
    stop_running();
    taskbar::restore();
    set_autostart(false);
    registry::delete_key(UNINSTALL);
    if let Some(l) = link() {
        let _ = std::fs::remove_file(l);
    }
    // Only files we created ourselves, by name.
    crate::update::clean_up();
    let data = config::data_dir();
    for e in std::fs::read_dir(&data).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with("index-") || matches!(n.as_str(), "welcomed" | "incomplete" | "next-update-check") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let _ = std::fs::remove_dir(&data);
    let _ = std::fs::remove_file(config::file());
    let _ = std::fs::remove_file(config::user_dir().join(crate::rec::setup::FILE));
    if let Some(d) = config::file().parent() {
        let _ = std::fs::remove_dir(d);
    }
    // A running program cannot delete itself; a hidden shell does it two seconds later.
    if let Some(d) = dir().filter(|d| d.join("zack.exe").exists()) {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let d = d.display();
        let line = format!("/d /c ping -n 3 127.0.0.1 >nul & del /q \"{d}\\zack.exe\" & rmdir \"{d}\"");
        std::process::Command::new("cmd.exe").raw_arg(line).current_dir(std::env::temp_dir()).creation_flags(CREATE_NO_WINDOW).spawn()?;
    }
    if !silent {
        ask(t("Zack has been removed."), MB_ICONINFORMATION);
    }
    Ok(())
}

pub fn report(e: &dyn std::fmt::Display) {
    ask(&format!("{}\n\n{e}", t("That did not work.")), MB_ICONERROR);
}
