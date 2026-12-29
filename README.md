<p align="center">
  <img src="./images/readme-banner.png" alt="Crate: a fast, quiet shell for Windows 11, written in Rust" width="800">
</p>
<p align="center">
  <img src="https://img.shields.io/badge/Windows-11-c2410c" alt="Windows 11">
  <img src="https://img.shields.io/badge/Rust-1.85%2B-ea580c" alt="Rust 1.85 or later">
  <img src="https://img.shields.io/badge/drawing-Direct2D-f97316" alt="Drawn with Direct2D">
</p>

<p align="center">
  <a href="#setup">Setup</a> &bullet; <a href="#recovery">Recovery</a> &bullet; <a href="docs/ARCHITECTURE.md">Architecture</a> &bullet; <a href="docs/TESTING.md">Testing</a>
</p>

Crate replaces the Windows 11 Explorer shell: taskbar, tray, Start and search, notifications, desktop and file manager. It has no adverts, web results or telemetry, and never modifies `explorer.exe`.

![Crate's file manager with tags, folder sizes and a Markdown preview](./images/files.png)

<p align="center">
  <img src="./images/start.png" alt="Start with pinned apps" width="49%">
  <img src="./images/search.png" alt="Search showing apps, files and folders" width="49%">
</p>

## What you get

| Part | Highlights |
| --- | --- |
| Files | Tabs you can drag between windows, two panes, folder sizes, colour tags, previews with <kbd>Space</kbd> that play sound and video, bulk rename with a live preview, rules that sort a folder, ZIP files, network computers and shares, undo |
| Taskbar | Live previews, pins, reordering, tray icons, volume, Wi-Fi, notifications, any screen edge, every monitor |
| Start and search | Apps, files, folders, settings and sums, with pins and folders |
| Desktop | Wallpaper, icons, rename, drag and drop |
| Settings | One window for the look, taskbar, Start and files. Changes apply at once |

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

- Windows refuses to start Store-only apps, such as Settings and Calculator, while Explorer is not the shell. Crate opens the matching Control Panel page instead of Settings.
- Windows lists computers on a network only if network discovery is turned on. You can always type a name such as `\\server`.
- Previews play what Windows itself has a decoder for.

The [test notes](docs/TESTING.md) list what has been tried and what has not.

## Dependencies

[windows](https://github.com/microsoft/windows-rs), Microsoft's Rust bindings for the Windows API, and [memchr](https://github.com/BurntSushi/memchr) for fast text search. Nothing else is needed to run Crate.
