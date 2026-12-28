<p align="center">
  <img src="./images/readme-banner.png" alt="Crate: a fast, quiet shell for Windows 11, written in Rust" width="800">
</p>
<p align="center">
  <img src="https://img.shields.io/badge/Windows-11-c2410c" alt="Windows 11">
  <img src="https://img.shields.io/badge/Rust-1.85%2B-ea580c" alt="Rust 1.85 or later">
  <img src="https://img.shields.io/badge/drawing-Direct2D-f97316" alt="Drawn with Direct2D">
  <img src="https://img.shields.io/badge/milestone-1%20of%206-9a3412" alt="Milestone 1 of 6">
  <img src="https://img.shields.io/badge/status-prototype-dc2626" alt="Status: prototype">
</p>

<p align="center">
  <a href="docs/ARCHITECTURE.md">Architecture</a> &bullet; <a href="docs/TESTING.md">Test plan</a> &bullet; <a href="#recovery">Recovery</a> &bullet; <a href="#roadmap">Roadmap</a>
</p>

Crate replaces the Windows 11 Explorer shell: the taskbar, tray, Start and search, notifications, desktop and file manager. Speed comes first. When a feature conflicts with a performance target, the feature gets simplified or cut.

![Crate's taskbar with window buttons and a clock](./images/taskbar.png)

> [!WARNING]
> Crate is an early prototype that has not been tested on Windows 11 yet. Use a virtual machine with a snapshot, and read [Recovery](#recovery) first.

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
- Nothing polls. When nothing changes, the taskbar wakes once a minute to update the clock.
- Each part is its own process, so one crash does not take down the rest.
- It never modifies `explorer.exe`. Installing sets one registry value for your user, and removing Crate puts it back.
- If Crate keeps crashing, it hands your session back to Explorer by itself.
- All `unsafe` code lives in one crate, and every block explains why it is sound.

## What works today

| Area | Status |
| --- | --- |
| Watchdog, crash recovery and recovery hotkey | ✅ |
| Startup apps from the `Run` keys and Startup folders | ✅ |
| Taskbar on every monitor, window buttons, clock, light and dark | ✅ |
| Install, uninstall and status tool | ✅ |
| Checks for the risky Windows features | ✅ |
| Tray icons | 🚧 Received, but shown as letters and not clickable |
| Start and search, volume, Wi-Fi, notifications, desktop, file manager | ➖ Not started |

✅ means the code is written. It builds and passes its automated tests on Windows, but it has only been used under [Wine](https://www.winehq.org/) with one monitor. The [test plan](docs/TESTING.md) lists what is still unproven, including the full install command.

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
| `crate-probe risks` | Checks tray, Wi-Fi, notifications and privileges |
| `crate-probe store` | Checks that a Store app launches |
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
    C -.-> L[launcher<br/>Start and search]
    T -.->|on demand| F[files<br/>file manager]
    L -.->|locked-down pipe| I[indexer<br/>file table and change journal]
    C ==>|hotkey or repeated crashes| E[Explorer]

    classDef built fill:#ea580c,stroke:#9a3412,color:#fff
    classDef planned fill:none,stroke:#a8a29e,stroke-dasharray:4
    class C,T built
    class L,F,I planned
```

Orange parts exist today and dashed parts are planned. [ARCHITECTURE.md](docs/ARCHITECTURE.md) covers the folder layout, main interfaces and use of undocumented Windows behaviour.

## Performance targets

These are goals for a mid-range SSD laptop. None has been measured on Windows yet.

| Measure | Target |
| --- | --- |
| Sign-in to usable taskbar | under 1 s |
| Start or search visible after keypress | under 50 ms |
| Search results update per keystroke | under 16 ms |
| Open a 10,000-file folder (first rows) | under 100 ms |
| Idle CPU | about 0% |
| Idle memory, shell without file manager | under 80 MB |

## Roadmap

- [ ] **1. Test harness:** placeholder shell, recovery and risk checks. The code is written; the Windows 11 run is next.
- [ ] **2. Launcher and indexer**
- [ ] **3. Taskbar, tray and multiple monitors**
- [ ] **4. Volume, Wi-Fi and notifications**
- [ ] **5. Desktop**
- [ ] **6. File manager**

A milestone is finished only when its performance targets are met. Widgets, weather, news, cloud promotions, assistants and heavy animation are out of scope for version 1.

## Dependencies

- [windows](https://github.com/microsoft/windows-rs) - Microsoft's Rust bindings for the Windows API, and the only direct dependency.
