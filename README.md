<p align="center">
  <img src="./images/readme-banner.png" alt="Crate: a fast, quiet shell for Windows 11, written in Rust" width="800">
</p>
<p align="center">
  <img src="https://img.shields.io/badge/Windows-11-c2410c" alt="Windows 11">
  <img src="https://img.shields.io/badge/Rust-1.85%2B-ea580c" alt="Rust 1.85 or later">
  <img src="https://img.shields.io/badge/drawing-Direct2D-f97316" alt="Drawn with Direct2D">
</p>

<p align="center">
  <a href="#speed">Speed</a> &bullet; <a href="#setup">Setup</a> &bullet; <a href="#recovery">Recovery</a> &bullet; <a href="docs/ARCHITECTURE.md">Architecture</a> &bullet; <a href="docs/TESTING.md">Testing</a>
</p>

**A faster replacement for `explorer.exe`.** Crate is a new taskbar, Start, search, tray, desktop and file manager for Windows 11, written in Rust and drawn directly on the graphics card.

- **Quick.** Folders open in half the time or less, and menus and Start appear almost at once. [See the measurements](#speed), slow parts included.
- **Quiet.** No adverts, web results or telemetry.
- **More capable.** Two panes, folder sizes, colour tags, bulk rename and previews are built in.
- **Easy to leave.** Crate never modifies `explorer.exe`, and one shortcut brings it back.

![Crate's file manager with tags, folder sizes and a Markdown preview](./images/files.png)

<p align="center">
  <img src="./images/start.png" alt="Start with pinned apps" width="49%">
  <img src="./images/search.png" alt="Search showing apps, files and folders" width="49%">
</p>

## Speed

Time from the request until the picture on the screen is finished, Windows' own animations included:

| Part | Explorer | Crate | Crate is |
| --- | ---: | ---: | --- |
| Open the menu of a file | 744 ms | under 20 ms | over 30x faster |
| Open another folder while one is open | 999 ms (window) | 64 ms (tab) | 15x faster |
| Open Start | 214 ms | 21 ms | 10x faster |
| Go into a folder with 10,000 files | 236 ms | 47 ms | 5x faster |
| Open the first window, 10,000 files | 1,026 ms | 497 ms | 2x faster |
| Open the first window, 40 programs with their own icons | 983 ms | 497 ms | 2x faster |
| Open the first window, 30 files | 984 ms | 502 ms | 2x faster |

**Where Crate is slow:** the first file window. It takes about half a second however few files there are, because Crate's file manager starts from nothing while Explorer is always running. Loading the graphics driver is a large part of that. Keeping the file manager ready in the background is the next thing to improve.

**What to keep in mind:**

- These are medians of 7 runs on one fast computer: Ryzen 9 5900X, RTX 3090, Windows 11 build 26300. Yours will differ.
- Explorer's menu includes entries from other installed programs. Crate only asks for those under **More options**.
- Explorer opened new windows where Crate opened tabs, and Windows' Start showed more than Crate's.
- Signing in, search, thumbnails and copying files have not been compared.

Measure your own computer with `.\scripts\compare.ps1`, after a release build. It takes about five minutes.

## What you get

| Part | Highlights |
| --- | --- |
| Files | Tabs you can drag between windows, two panes, folder sizes, colour tags, previews with <kbd>Space</kbd> that play sound and video, bulk rename with a live preview, rules that sort a folder, ZIP files, network computers and shares, undo |
| Taskbar | Live previews, pins, reordering, tray icons, volume, Wi-Fi, notifications, any screen edge, every monitor |
| Start and search | Apps, files, folders, settings and sums, with pins and folders |
| Desktop | Wallpaper, icons, rename, drag and drop |
| Settings | One window for the look, taskbar, Start and files, with a home page that opens every part of Windows settings. Changes apply at once |

If Crate keeps crashing, it hands your session back to Explorer by itself.

## Setup

> [!WARNING]
> Crate changes which shell your user signs in to. Read [Recovery](#recovery) first, and try it in a virtual machine if you can.

1. Install [Rust](https://rustup.rs/) and a linker. Skip the linker if you have the Visual Studio C++ build tools.

   ```powershell
   winget install --id BrechtSanders.WinLibs.POSIX.UCRT -e
   ```

2. Get the code and install it from a normal prompt, not as administrator. Leave out `-AllowPhysical` in a virtual machine.

   ```powershell
   git clone https://github.com/Jack278/Crate.git
   cd Crate
   powershell -ExecutionPolicy Bypass -File scripts\install.ps1 -AllowPhysical
   ```

3. Sign out and back in.

The first install copies your taskbar and Start pins, your shown and hidden tray icons, and the alignment of the taskbar from Windows. It never changes the originals.

| To | Do this |
| --- | --- |
| Get Explorer back now | Press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> |
| Update | Get Explorer back, run `git pull`, then install again |
| Copy your pins from Windows again | Get Explorer back, then run `crate-setup import`. This replaces Crate's pins |
| Remove Crate | Run the install script with `-Uninstall`, then sign out and back in |
| Install without building | Copy `install.ps1` and the `.exe` files from `target\release` into one folder, then add `-Bin .` to the install command |
| Search all file names faster | Run `crate-setup install-indexer` as administrator |

To try Crate next to Explorer without changing anything:

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
cargo +stable-x86_64-pc-windows-gnu build --release
.\target\release\crate-shell-core.exe --alongside
```

With the Visual Studio tools, use plain `cargo build --release` instead of the first two lines.

## Recovery

Try these in order if something goes wrong:

1. **Press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd>.** Crate closes, restores your previous shell and starts Explorer.
2. **Wait.** Five taskbar crashes within a minute, or two failed starts in a row, do the same.
3. **Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Esc</kbd>**, choose **Run new task** and enter:

   ```text
   %LOCALAPPDATA%\Programs\Crate\crate-setup.exe uninstall
   ```

   If that file is missing, enter this instead, then sign out and back in:

   ```text
   reg delete "HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon" /v Shell /f
   ```

## Known limits

- Store apps, such as Settings and Calculator, need a part of Windows that Explorer normally starts. Crate starts it instead, if your version of Windows 11 has it. Otherwise Crate opens the matching Control Panel page in place of Settings. This is new and has not been tested with Crate as the shell yet.
- Windows lists computers on a network only if network discovery is turned on. You can always type a name such as `\\server`.
- Previews play what Windows itself has a decoder for.

The [test notes](docs/TESTING.md) list what has been tried and what has not.

## Dependencies

[windows](https://github.com/microsoft/windows-rs), Microsoft's Rust bindings for the Windows API, and [memchr](https://github.com/BurntSushi/memchr) for fast text search. Nothing else is needed to run Crate.
