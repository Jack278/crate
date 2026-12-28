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
- [Recovery](#recovery)
- [How it fits together](#how-it-fits-together)
- [Performance targets](#performance-targets)
- [Roadmap](#roadmap)
- [Dependencies](#dependencies)

## Why Crate?

- No adverts, promoted content, web results or telemetry.
- Almost nothing polls. The clock updates once a minute, and a file check every 2 seconds spots new notifications.
- Each part is its own process, so one crash does not take down the rest.
- It never modifies `explorer.exe`. Installing sets one registry value for your user, and removing Crate puts it back.
- If Crate keeps crashing, it hands your session back to Explorer by itself.
- All `unsafe` code lives in one crate, and every block explains why it is sound.

## What works today

| Area | Status |
| --- | --- |
| Watchdog, crash recovery, recovery hotkey, startup apps | ✅ |
| Start and search: apps, files, settings, commands, sums, pins | ✅ |
| File name index with live updates | ✅ |
| Taskbar: grouping, live previews, menus, pins, reordering | ✅ |
| Tray icons, hidden icons, balloons | ✅ |
| Notifications from other apps, history, do not disturb | ✅ |
| Desktop: wallpaper, icons, selection, rename, drag to move | ✅ |
| Volume and Wi-Fi panels | 🚧 Written, never tried with real sound or Wi-Fi hardware |
| Several monitors, mixed scaling, docking | 🚧 Written, never tried with more than one monitor |
| Settings app, Calculator and other Store-only apps | ❌ Windows refuses to start them without Explorer |
| File manager | ➖ Not started. File Explorer windows still open |

✅ means it was used by a script on real Windows 11. Dragging pins, tray icons and files between apps has only been tried by hand under [Wine](https://www.winehq.org/), or not at all. The [test notes](docs/TESTING.md) list every gap.

## Setup

You need Windows 11, [Rust](https://rustup.rs/) and the Visual Studio C++ build tools.

```powershell
git clone https://github.com/Jack278/Crate.git
cd Crate
cargo build --release
```

Try it next to Explorer first. This changes no settings:

```powershell
.\target\release\crate-shell-core.exe --alongside
```

Close it from the orange menu button, or press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd>.

To make it your shell inside a virtual machine, install it from a normal prompt, not as administrator. Then sign out and back in:

```powershell
.\target\release\crate-setup.exe install
```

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
