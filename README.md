<p align="center">
  <img src="./images/readme-banner.png" alt="Crate: a fast, quiet shell for Windows 11, written in Rust" width="800">
</p>
<p align="center">
  <img src="https://img.shields.io/badge/Windows-11-c2410c" alt="Windows 11">
  <img src="https://img.shields.io/badge/Rust-1.85%2B-ea580c" alt="Rust 1.85 or later">
  <img src="https://img.shields.io/badge/drawing-Direct2D-f97316" alt="Drawn with Direct2D">
  <img src="https://img.shields.io/badge/milestone-5%20of%206-9a3412" alt="Milestone 5 of 6">
  <img src="https://img.shields.io/badge/status-prototype-dc2626" alt="Status: prototype">
</p>

<p align="center">
  <a href="docs/ARCHITECTURE.md">Architecture</a> &bullet; <a href="docs/TESTING.md">Test plan</a> &bullet; <a href="#recovery">Recovery</a> &bullet; <a href="#roadmap">Roadmap</a>
</p>

Crate replaces the Windows 11 Explorer shell: the taskbar, tray, Start and search, notifications, desktop and file manager. Speed comes first. When a feature conflicts with a performance target, the feature gets simplified or cut.

![Live previews above Crate's taskbar on Windows 11](./images/taskbar.png)

<p align="center">
  <img src="./images/start.png" alt="Start with pinned apps" width="49%">
  <img src="./images/search.png" alt="Search showing apps, files and folders" width="49%">
</p>

> [!WARNING]
> Crate is an early prototype. It has run on one Windows 11 test machine, never as a daily shell. Use a virtual machine with a snapshot, and read [Recovery](#recovery) first.

## Contents

- [Why Crate?](#why-crate)
- [What works today](#what-works-today)
- [Setup](#setup)
- [Make it yours](#make-it-yours)
- [Recovery](#recovery)
- [How it fits together](#how-it-fits-together)
- [Performance targets](#performance-targets)
- [Roadmap](#roadmap)
- [Dependencies](#dependencies)

## Why Crate?

- No adverts, promoted content, web results or telemetry.
- Almost nothing polls. The clock updates once a minute, and a file check every 2 seconds spots new notifications.
- Each part is its own process, so one crash does not take down the rest.
- It never modifies `explorer.exe`. Installing changes your user's shell setting and adds Crate to Installed apps. Removing Crate undoes both.
- If Crate keeps crashing, it hands your session back to Explorer by itself.
- All `unsafe` code lives in one crate, and every block explains why it is sound.

## What works today

| Area | Status |
| --- | --- |
| Watchdog, crash recovery, recovery hotkey, startup apps | ✅ |
| Start and search: apps, files, settings, commands, sums, pins, folders, power menu | ✅ |
| File name index with live updates | ✅ |
| Taskbar: grouping, live previews, menus, End task, pins, reordering, any screen edge | ✅ |
| Tray icons with their own menus and windows, hidden icons, balloons | ✅ |
| Notifications from other apps, history, do not disturb | ✅ |
| Desktop: wallpaper, icons, selection, rename, drag to move | ✅ |
| Settings window: colours, positions, sizes, what search shows | ✅ |
| Volume and Wi-Fi panels | 🚧 Written, never tried with real sound or Wi-Fi hardware |
| Several monitors, mixed scaling, docking | 🚧 Written, never tried with more than one monitor |
| Settings app, Calculator and other Store-only apps | ❌ Windows refuses to start them without Explorer |
| File manager | ➖ Not started. File Explorer windows still open |

✅ means it was used by a script on real Windows 11. Dragging pins, tray icons and files between apps has only been tried by hand under [Wine](https://www.winehq.org/), or not at all. The [test notes](docs/TESTING.md) list every gap.

## Setup

You need a Windows 11 virtual machine with a snapshot to go back to.

### 1. Install the build tools

Install [Rust](https://rustup.rs/). If its installer offers to add Visual Studio, you can skip that.

Rust also needs a linker, the tool that turns compiled code into an `.exe`. Pick **one**:

| Linker | Choose it if | How to get it |
| --- | --- | --- |
| MinGW | You want the smaller download | `winget install --id BrechtSanders.WinLibs.POSIX.UCRT -e` |
| Visual Studio C++ build tools | You already have them | Nothing to do |

These are only for building. The finished programs need nothing except Windows, so you can also build on one computer and [copy them to another](#install-without-building).

### 2. Get the code

```powershell
git clone https://github.com/Jack278/Crate.git
cd Crate
```

### 3. Replace Explorer

Run this from a normal prompt, not as administrator:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

Then sign out and back in. The script finds your linker, builds Crate, copies it to `%LOCALAPPDATA%\Programs\Crate` and makes it your shell. It only affects your user, and `explorer.exe` itself is not changed.

| To | Do this |
| --- | --- |
| Get Explorer back now | Press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> |
| Remove Crate | Run the same command with `-Uninstall` on the end, then sign out and back in |
| Update Crate | Press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd>, run `git pull`, then run the script again |

### Try it without replacing Explorer

This runs Crate next to Explorer and changes no settings. With MinGW:

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
cargo +stable-x86_64-pc-windows-gnu build --release
.\target\release\crate-shell-core.exe --alongside
```

With the Visual Studio tools, skip the first line and use plain `cargo build --release`.

Close Crate from the orange menu button, or press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd>.

### Install without building

Copy `scripts\install.ps1` and the `.exe` files from `target\release` to the other computer. If they are all in one folder, run this there:

```powershell
powershell -ExecutionPolicy Bypass -File install.ps1 -Bin .
```

### If the build fails

| Message | Fix |
| --- | --- |
| ``linker `link.exe` not found`` | Rust is looking for Visual Studio. Use the install script, or add `+stable-x86_64-pc-windows-gnu` after `cargo` |
| `error calling dlltool` | MinGW is missing, or was installed after this prompt opened. Open a new one |

### Other commands

The programs are in `target\release`, and in `%LOCALAPPDATA%\Programs\Crate` once installed.

| Command | What it does |
| --- | --- |
| `crate-setup status` | Shows which shell starts at your next sign-in |
| `crate-setup install` | Uses Crate from your next sign-in. Refuses to run on a physical computer unless you add `--allow-physical` |
| `crate-setup uninstall` | Goes back to your previous shell |
| `crate-setup install-indexer` | Adds the file index service. Run this one as administrator |
| `crate-setup uninstall-indexer` | Removes it |
| `crate-probe risks` | Checks tray, Wi-Fi, notifications and privileges |
| `crate-probe store` | Checks that a Store app launches |
| `crate-probe index WORDS` | Times file searches |
| `crate-probe budget` | Measures idle CPU and memory |

## Make it yours

Right-click the clock and choose **Crate settings**.

| Page | What you can change |
| --- | --- |
| Appearance | Light, dark or the same as Windows, and one of eight accent colours |
| Taskbar | Bottom, top, left or right of the screen, where the icons sit, and its size |
| Start and search | Nine places for Start to open, names under icons, and whether search finds files and folders |
| System | Links to the Windows pages for time, sound, network, apps and updates, and a reset |

Changes apply at once. In Start, drag one app onto another to make a folder, then type its name.

If programs are missing from the tray, check that Crate has replaced Explorer. In `--alongside` mode their icons stay on Explorer's taskbar.

## Recovery

Try these in order if something goes wrong:

1. **Press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd>.** Crate closes, restores your previous shell setting and starts Explorer.
2. **Wait.** Five taskbar crashes within a minute, or two failed starts in a row, trigger the same recovery.
3. **Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Esc</kbd>** for Task Manager, choose **Run new task**, and enter:

   ```text
   %LOCALAPPDATA%\Programs\Crate\crate-setup.exe uninstall
   ```

   If that file is missing, run this instead:

   ```text
   reg delete "HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon" /v Shell /f
   ```

   Then sign out and back in.

## How it fits together

Each program has its own name and icon in Task Manager:

| Icon | Name | Program | Job |
| :---: | --- | --- | --- |
| <img src="./images/icons/shell.ico" alt="" width="24"> | Crate Shell | `crate-shell-core` | Starts and restarts the others |
| <img src="./images/icons/taskbar.ico" alt="" width="24"> | Crate Taskbar | `crate-taskbar` | Taskbar, tray and notifications |
| <img src="./images/icons/launcher.ico" alt="" width="24"> | Crate Start and Search | `crate-launcher` | Start and search |
| <img src="./images/icons/desktop.ico" alt="" width="24"> | Crate Desktop | `crate-desktop` | Wallpaper and icons |
| <img src="./images/icons/settings.ico" alt="" width="24"> | Crate Settings | `crate-settings` | The settings window. Runs only while it is open |
| <img src="./images/icons/indexer.ico" alt="" width="24"> | Crate File Index | `crate-indexer` | Optional file index service |
| <img src="./images/icons/setup.ico" alt="" width="24"> | Crate Setup | `crate-setup` | Installs and removes Crate |
| <img src="./images/icons/probe.ico" alt="" width="24"> | Crate Probe | `crate-probe` | Checks and measurements |

```mermaid
flowchart TD
    W[Winlogon] -->|starts at sign-in| C[shell-core<br/>watchdog, startup apps, hotkey]
    C -->|starts and restarts| T[taskbar<br/>bars, clock, tray]
    C -->|starts and restarts| L[launcher<br/>Start and search]
    C -->|starts and restarts| D[desktop<br/>wallpaper and icons]
    T -.->|on demand| F[files<br/>file manager]
    L -->|locked-down pipe| I[indexer service<br/>file table and change journal]
    C ==>|hotkey or repeated crashes| E[Explorer]

    classDef built fill:#ea580c,stroke:#9a3412,color:#fff
    classDef planned fill:none,stroke:#a8a29e,stroke-dasharray:4
    class C,T,L,D,I built
    class F planned
```

Orange parts exist today and the dashed part is planned. [ARCHITECTURE.md](docs/ARCHITECTURE.md) covers the folder layout, main interfaces and use of undocumented Windows behaviour.

## Performance targets

Measured on a GitHub-hosted Windows 11 ARM virtual machine with 911,000 files. The targets are for a mid-range SSD laptop, which has not been tried yet.

| Measure | Target | Measured |
| --- | --- | --- |
| Sign-in to usable taskbar | under 1 s | 0.2 to 0.5 s from Crate starting. Real sign-in not measured |
| Start visible after keypress | under 50 ms | ✅ 2 to 9 ms. ❌ The first time took 18 to 58 ms |
| Search frame per keystroke | under 16 ms | ❌ Slowest frame 31 to 36 ms |
| File results from the index | under 16 ms | Typically 2 to 13 ms. ❌ First searches took up to 99 ms |
| Open a 10,000-file folder | under 100 ms | File manager not started |
| Idle CPU | about 0% | ✅ 0.03 to 0.08% of one core |
| Idle memory without file manager | under 80 MB | ❌ 96 to 103 MB, of which the index is 48 MB |

## Roadmap

- [x] **1. Test harness:** recovery, risk checks and a scripted Windows 11 run
- [ ] **2. Launcher and indexer:** working, but memory is over target
- [ ] **3. Taskbar, tray and multiple monitors:** working on one monitor
- [ ] **4. Volume, Wi-Fi and notifications:** notifications work, the rest needs real hardware
- [x] **5. Desktop**
- [ ] **6. File manager**

A box is ticked only when the milestone has been shown to work on Windows 11 and meets its targets. Widgets, weather, news, cloud promotions, assistants and heavy animation are out of scope for version 1.

## Dependencies

- [windows](https://github.com/microsoft/windows-rs), with its companions `windows-core` and `windows-numerics` - Microsoft's Rust bindings for the Windows API.
- [memchr](https://github.com/BurntSushi/memchr) - fast text search for the file index.

The install script, the icons and the code that puts them into each program use only Windows and Rust's standard library.
