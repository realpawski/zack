//! Everything the quick settings can read and change.

pub mod audio;
pub mod brightness;
pub mod registry;
pub mod shell;

use crate::engine::{Image, MSG_SYSTEM, Notify};
use audio::{Device, Level};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Media::Control::*;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::WinRT::CreateStreamOverRandomAccessStream;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

#[derive(Clone, Default)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub art: Option<Arc<Image>>,
}

#[derive(Clone, Default)]
pub struct State {
    pub out: Option<Level>,
    pub mic: Option<Level>,
    pub outputs: Vec<Device>,
    pub brightness: Option<f32>,
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub dark: bool,
    pub awake: bool,
    pub media: Option<Media>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Cmd {
    Refresh,
    Output(f32),
    Mic(f32),
    MuteOutput,
    MuteMic,
    Device(String),
    Wifi,
    Bluetooth,
    Dark,
    Awake,
    Previous,
    PlayPause,
    Next,
}

pub struct System {
    pub state: Arc<Mutex<State>>,
    cmds: Sender<Cmd>,
    bright: Sender<Option<f32>>,
}

impl System {
    pub fn start(n: Notify) -> System {
        let state = Arc::new(Mutex::new(State::default()));
        let (cmds, rx) = channel();
        let (bright, brx) = channel();
        let (a, b) = (state.clone(), state.clone());
        std::thread::spawn(move || run(rx, a, n));
        // Monitors answer slowly over DDC, so they get their own thread.
        std::thread::spawn(move || run_brightness(brx, b, n));
        System { state, cmds, bright }
    }
    pub fn send(&self, c: Cmd) {
        let _ = self.cmds.send(c);
    }
    /// `None` reads the current value.
    pub fn brightness(&self, x: Option<f32>) {
        let _ = self.bright.send(x);
    }
}

fn run_brightness(rx: Receiver<Option<f32>>, state: Arc<Mutex<State>>, n: Notify) {
    while let Ok(mut x) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            x = newer.or(x);
        }
        match x {
            Some(x) => brightness::set(x),
            None => {
                let b = brightness::get();
                state.lock().unwrap().brightness = b;
                n.send(MSG_SYSTEM);
            }
        }
    }
}

fn run(rx: Receiver<Cmd>, state: Arc<Mutex<State>>, n: Notify) {
    // SAFETY: once, on our own thread.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut art_of = (String::new(), None);
    while let Ok(c) = rx.recv() {
        let mut list = vec![c];
        list.extend(rx.try_iter());
        for (i, c) in list.iter().enumerate() {
            // While a slider moves only its latest position matters.
            let same = |o: &Cmd| std::mem::discriminant(o) == std::mem::discriminant(c);
            if matches!(c, Cmd::Output(_) | Cmd::Mic(_) | Cmd::Refresh) && list[i + 1..].iter().any(same) {
                continue;
            }
            handle(c, &state);
        }
        if !list.iter().all(|c| matches!(c, Cmd::Output(_) | Cmd::Mic(_))) {
            refresh(&state, &mut art_of);
            n.send(MSG_SYSTEM);
        }
    }
}

const THEME: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

fn handle(c: &Cmd, state: &Mutex<State>) {
    match c {
        Cmd::Refresh => {}
        Cmd::Output(x) => audio::set_output(*x),
        Cmd::Mic(x) => audio::set_input(*x),
        Cmd::MuteOutput => audio::mute_output(),
        Cmd::MuteMic => audio::mute_input(),
        Cmd::Device(id) => audio::select_output(id),
        Cmd::Wifi => toggle_radio(RadioKind::WiFi),
        Cmd::Bluetooth => toggle_radio(RadioKind::Bluetooth),
        Cmd::Dark => {
            let light = u32::from(is_dark());
            registry::set_u32(THEME, "AppsUseLightTheme", light);
            registry::set_u32(THEME, "SystemUsesLightTheme", light);
            // SAFETY: broadcast with a short timeout so a hung window cannot block us.
            unsafe {
                let area = w!("ImmersiveColorSet");
                SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(area.0 as isize), SMTO_ABORTIFHUNG, 100, None);
            }
        }
        Cmd::Awake => {
            let on = {
                let mut s = state.lock().unwrap();
                s.awake = !s.awake;
                s.awake
            };
            // SAFETY: the request belongs to this thread, which lives as long as the program.
            unsafe {
                SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { ES_CONTINUOUS });
            }
        }
        Cmd::Previous => with_media(|s| s.TrySkipPreviousAsync()?.join()),
        Cmd::PlayPause => with_media(|s| s.TryTogglePlayPauseAsync()?.join()),
        Cmd::Next => with_media(|s| s.TrySkipNextAsync()?.join()),
    }
}

fn is_dark() -> bool {
    registry::get_u32(THEME, "AppsUseLightTheme") == Some(0)
}

fn refresh(state: &Mutex<State>, art_of: &mut (String, Option<Arc<Image>>)) {
    let (out, mic, outputs) = (audio::output(), audio::input(), audio::outputs());
    let (wifi, bluetooth) = (radio_state(RadioKind::WiFi), radio_state(RadioKind::Bluetooth));
    let media = media(art_of).ok().flatten();
    let mut s = state.lock().unwrap();
    (s.out, s.mic, s.outputs, s.wifi, s.bluetooth, s.media, s.dark) = (out, mic, outputs, wifi, bluetooth, media, is_dark());
}

fn radio(kind: RadioKind) -> Option<Radio> {
    let all = Radio::GetRadiosAsync().ok()?.join().ok()?;
    all.into_iter().find(|r| r.Kind().is_ok_and(|k| k == kind))
}

fn radio_state(kind: RadioKind) -> Option<bool> {
    match radio(kind)?.State().ok()? {
        RadioState::On => Some(true),
        RadioState::Off => Some(false),
        _ => None,
    }
}

fn toggle_radio(kind: RadioKind) {
    let Some(r) = radio(kind) else { return };
    let to = if r.State().is_ok_and(|s| s == RadioState::On) { RadioState::Off } else { RadioState::On };
    if let Ok(op) = r.SetStateAsync(to) {
        let _ = op.join();
    }
}

fn session() -> windows::core::Result<GlobalSystemMediaTransportControlsSession> {
    GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?.GetCurrentSession()
}

fn with_media(f: impl Fn(&GlobalSystemMediaTransportControlsSession) -> windows::core::Result<bool>) {
    if let Ok(s) = session() {
        let _ = f(&s);
        std::thread::sleep(std::time::Duration::from_millis(120)); // let the player report its new state
    }
}

fn media(art_of: &mut (String, Option<Arc<Image>>)) -> windows::core::Result<Option<Media>> {
    let Ok(s) = session() else { return Ok(None) };
    let p = s.TryGetMediaPropertiesAsync()?.join()?;
    let (title, artist) = (p.Title()?.to_string_lossy(), p.Artist()?.to_string_lossy());
    if title.is_empty() {
        return Ok(None);
    }
    let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    let key = format!("{title}\0{artist}");
    if art_of.0 != key || art_of.1.is_none() {
        let art = p.Thumbnail().and_then(|t| t.OpenReadAsync()?.join()).ok().and_then(|s| {
            // SAFETY: wraps the WinRT stream as a COM stream for the decoder.
            let s: IStream = unsafe { CreateStreamOverRandomAccessStream(&s) }.ok()?;
            crate::ui::gfx::decode(&s, 128)
        });
        *art_of = (key, art.map(Arc::new));
    }
    Ok(Some(Media { title, artist, playing, art: art_of.1.clone() }))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Power {
    Sleep,
    Restart,
    ShutDown,
}

pub fn power(p: Power) {
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()) + r"\System32\shutdown.exe";
    let run = |flag: &str| {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new(&system).args([flag, "/t", "0"]).creation_flags(CREATE_NO_WINDOW).spawn();
    };
    match p {
        // SAFETY: plain call; Windows refuses it when sleep is not available.
        Power::Sleep => unsafe {
            let _ = SetSuspendState(0, 0, 0);
        },
        Power::Restart => run("/r"),
        Power::ShutDown => run("/s"),
    }
}

pub fn lock() {
    // SAFETY: plain call.
    unsafe {
        let _ = windows::Win32::System::Shutdown::LockWorkStation();
    }
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn autostart() -> bool {
    registry::exists(RUN, "Zack")
}

pub fn set_autostart(on: bool) {
    if on {
        if let Ok(exe) = std::env::current_exe() {
            registry::set_text(RUN, "Zack", &format!("\"{}\" --background", exe.display()));
        }
    } else {
        registry::delete_value(RUN, "Zack");
    }
}
