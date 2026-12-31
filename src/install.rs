//! Installing means: copy one file into the user's own program folder. No admin rights needed.

use crate::config;
use crate::sys::{RUN, registry, set_autostart, shell, taskbar};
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

/// Returns whether a copy was running.
fn stop_running() -> bool {
    let running = tell_running(2);
    if running {
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(100));
            // SAFETY: plain window lookup.
            if unsafe { FindWindowW(MAIN_CLASS, None) }.is_err() {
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

/// Lets the user choose the settings, installs, and starts the program.
pub fn run(silent: bool) -> io::Result<()> {
    let was_running = stop_running(); // its shortcuts would get in the way while choosing new ones
    let choice = if silent { Some((None, true)) } else { ui::run(Start::Setup).map_err(io::Error::other)?.map(|(c, a)| (Some(c), a)) };
    let Some((settings, autostart)) = choice else {
        if let Some(exe) = dir().map(|d| d.join("zack.exe")).filter(|e| was_running && e.exists()) {
            std::process::Command::new(exe).arg("--background").spawn()?;
        }
        return Ok(());
    };
    if let Some(c) = &settings {
        config::save(c)?;
        set_lang(c.lang);
    }
    let exe = install(autostart)?;
    std::process::Command::new(exe).spawn()?;
    Ok(())
}

fn install(autostart: bool) -> io::Result<PathBuf> {
    let dir = dir().ok_or_else(|| io::Error::other("no user profile"))?;
    std::fs::create_dir_all(&dir)?;
    let exe = dir.join("zack.exe");
    std::fs::copy(std::env::current_exe()?, &exe)?;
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
    if autostart {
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
    let data = config::data_dir();
    for e in std::fs::read_dir(&data).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with("index-") || n == "welcomed" || n == "incomplete" {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let _ = std::fs::remove_dir(&data);
    let _ = std::fs::remove_file(config::file());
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
    Ok(())
}

pub fn report(e: &dyn std::fmt::Display) {
    ask(&format!("{}\n\n{e}", t("That did not work.")), MB_ICONERROR);
}
