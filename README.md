<p align="center"><img src="assets/logo.png" width="112" alt=""></p>
<h1 align="center">Zack</h1>
<p align="center">Finds any file before you finish typing, and gives Windows a calmer taskbar.<br>One 1.1 MB program, no admin rights, no background service.</p>
<p align="center">English · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a></p>

<p align="center"><img src="assets/bar.png" width="900" alt="Zack's taskbar: three islands of glass with apps, music and a dot-matrix clock"></p>

## What it does

**Search** (`Alt` + `Space`): files, folders and apps on all drives. Type parts of a name in any order; words also match the folders above a file, so `room mood` finds `Pictures\Room\moodboard.jpg`. `Enter` opens, `Ctrl` + `Enter` shows the folder, `Ctrl` + `C` copies the path, `Tab` changes the filter.

<p align="center"><img src="assets/search.png" width="560" alt="Search window with results for the word mood"></p>

**Quick settings** (`Alt` + `Shift` + `Space`): volume, output device, microphone, brightness, Wi-Fi, Bluetooth, dark mode, stay awake, media controls, lock and power.

**A taskbar of its own** (optional): replaces the Windows taskbar on every monitor.

- At the bottom or at the top.
- With its own space, floating over your windows, or hidden until the mouse touches the edge of the screen.
- Takes over your pinned apps. Click to switch or minimise, middle click for a new window, right click for more.
- Yours comes back the moment you switch it off or quit Zack, even if Zack is killed.

**The Windows key** (optional) opens Zack instead of the start menu. `Win` + `E` and all the others keep working.

**The hub**: music with cover and position, and a timer. Open it from the taskbar or by touching the top middle of the screen. From there, or by typing their name in the search, you reach:

<p align="center"><img src="assets/music.png" width="420" alt=""> <img src="assets/timer.png" width="420" alt=""></p>

| | |
|---|---|
| **Week planner** | Cards for each day. Drag them around, drop a picture on them, tick off progress in four steps. |
| **Downloader** | Paste a link, pick a quality or only the sound. *For editing* prefers formats every video editor opens. |
| **Board** | Sketch, write notes and drop in pictures. |

<p align="center"><img src="assets/planner.png" width="420" alt=""> <img src="assets/downloader.png" width="300" alt=""></p>
<p align="center"><img src="assets/board.png" width="640" alt=""></p>

## Install

1. Download `ZackSetup.exe` from the [latest release](../../releases/latest).
2. Run it and choose your language, shortcuts and whether Zack should replace the taskbar. You can change all of it later.

The program is not code-signed yet, so Windows SmartScreen may warn you: choose *More info*, then *Run anyway*. Checksums are attached to every release.

**Updates.** When a new version is out, a small window offers it. One click on *Update now* downloads it, compares its checksum and restarts Zack with your settings. You can turn this off in the settings.

**Uninstall.** Use the button in Zack's settings or remove it like any other app in the Windows settings; your week plan and board stay in `%APPDATA%\Zack`.

Prefer no installation? `zack-portable.exe` runs from anywhere. Needs Windows 10 or 11, 64-bit. Languages: English, German, Spanish, French.

<p align="center"><img src="assets/settings.png" width="400" alt="Settings with language, shortcuts and taskbar options"> <img src="assets/panel.png" width="300" alt="Quick settings with clock, toggles, sliders and media controls"></p>

## How it is this fast

- **Nothing to load.** The index is a file that Windows maps straight into memory. Opening it takes about a millisecond, however large it is.
- **Nothing to rescan.** NTFS keeps a journal of all changes. Zack reads what happened since last time and is up to date again.
- **No admin rights.** Windows lets ordinary users read that journal without file names. Zack looks the names up by file id, which only works for files you are allowed to see.
- **All cores, no graphics driver.** Names are scanned with SIMD on up to 8 threads. The windows are drawn by the CPU, and only when something changes.

Measured on a PC with 24 threads, three SSDs and **5.9 million files**:

| | |
|---|---|
| Open the index | 1 ms |
| First search after that | 28 ms |
| Typical search | 5 to 9 ms |
| Catch up with recent changes | 17 ms |
| CPU while idle, taskbar on two monitors | 0 % |
| Private memory while idle, same setup | about 30 MB |
| First start: personal files ready | about 4 s |
| First start: everything indexed | about 1 min, in the background |

Measure your own: `cargo run --release --example bench -- C:\some\empty\folder`

## Good to know

- **Privacy.** No telemetry. Zack goes online only when you search the web, use the downloader or let it look for updates: once a day it asks GitHub for the latest version number, without sending anything about you or your PC. The Windows key option uses a keyboard hook that checks one thing: was the Windows key pressed alone. Nothing is stored; see [`winkey.rs`](src/sys/winkey.rs).
- **The Windows key** still opens the start menu while a program that runs as administrator is in front.
- **Icons of other programs** (next to the Windows clock) stay in the Windows taskbar. The small arrow in Zack's bar shows it for a moment.
- **The downloader** needs [yt-dlp](https://github.com/yt-dlp/yt-dlp), which is not included; a button installs it with winget. Only download what you are allowed to.
- Search covers names, not the text inside files. `C:\Windows\WinSxS` and the recycle bin are left out on purpose.
- Drives other than NTFS (exFAT, FAT32) are rescanned at every start. Network and USB drives are not indexed.
- The windows are custom-drawn and do not work with screen readers yet. Help is welcome.

## Build

You need [Rust](https://rustup.rs) and the Windows SDK.

```
cargo build --release
```

To publish a version, push a tag such as `v0.2.0`. GitHub builds the program and attaches it to a release. All texts are in [`table.rs`](src/text/table.rs); a test tells you if a translation is missing.

## License

[MIT](LICENSE)
