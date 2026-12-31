<p align="center"><img src="assets/logo.png" width="112" alt=""></p>
<h1 align="center">Zack</h1>
<p align="center">Finds any file on your PC before you finish typing.<br>One 0.7 MB program, no admin rights, no background service.</p>
<p align="center"><a href="README.de.md">Deutsch</a></p>

<p align="center"><img src="assets/search.png" width="640" alt="Search window with results for the word mood"></p>

## What it does

**Search** (`Alt` + `Space`): files, folders and apps on all drives. Type parts of a name in any order; words also match the folders above a file, so `room mood` finds `Pictures\Room\moodboard.jpg`.

| Key | |
|---|---|
| `Enter` | Open |
| `Ctrl` + `Enter` | Show in folder |
| `Ctrl` + `C` | Copy the path |
| `Tab` | Next filter (pictures, videos, music …) |

**Quick settings** (`Alt` + `Shift` + `Space`, or click the tray icon): volume, output device, microphone, brightness, Wi-Fi, Bluetooth, dark mode, stay awake, media controls, lock and power.

<p align="center"><img src="assets/panel.png" width="330" alt="Quick settings with clock, toggles, sliders and media controls"></p>

Both windows take their colours from whatever is behind them.

## Install

1. Download `ZackSetup.exe` from the [latest release](../../releases/latest).
2. Run it. It copies itself to your user folder and starts with Windows.

The program is not code-signed yet, so Windows SmartScreen may warn you: choose *More info*, then *Run anyway*. Checksums are attached to every release. Remove Zack like any other app in the Windows settings.

Prefer no installation? `zack-portable.exe` runs from anywhere. Needs Windows 10 or 11, 64-bit.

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
| Memory while idle | about 20 MB |
| First start: personal files ready | about 4 s |
| First start: everything indexed | about 1 min, in the background |

Measure your own: `cargo run --release --example bench -- C:\some\empty\folder`

## Good to know

- Zack has no telemetry. It goes online only when you pick *Search the web*, which opens your browser.
- It searches names, not the text inside files.
- `C:\Windows\WinSxS` and the recycle bin are left out on purpose.
- Drives other than NTFS (exFAT, FAT32) are rescanned at every start. Network and USB drives are not indexed.
- The windows are custom-drawn and do not work with screen readers yet. Help is welcome.
- Shortcuts and the web search address are in `%APPDATA%\Zack\config.ini` (tray icon → *Keys and options*).

## Build

You need [Rust](https://rustup.rs) and the Windows SDK.

```
cargo build --release
```

To publish a version, push a tag: `git tag v0.1.0 && git push origin v0.1.0`. GitHub builds the program and attaches it to a release.

## License

[MIT](LICENSE)
