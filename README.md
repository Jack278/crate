<p align="center">
  <img src="./images/readme-banner.png" alt="Crate: a fast, quiet shell for Windows 11, written in Rust" width="800">
</p>
<p align="center">
  <img src="https://img.shields.io/badge/Windows-11-c2410c" alt="Windows 11">
  <img src="https://img.shields.io/badge/Rust-1.85%2B-ea580c" alt="Rust 1.85 or later">
  <img src="https://img.shields.io/badge/drawing-Direct2D-f97316" alt="Drawn with Direct2D">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-fb923c" alt="MIT license"></a>
</p>

<p align="center">
  <a href="#speed">Speed</a> &bullet; <a href="#setup">Setup</a> &bullet; <a href="#recovery">Recovery</a> &bullet; <a href="docs/SHORTCUTS.md">Shortcuts</a> &bullet; <a href="docs/ARCHITECTURE.md">Architecture</a>
</p>

**A faster replacement for `explorer.exe`.** Crate is a new taskbar, Start, search, tray, desktop and file manager for Windows 11, written in Rust and drawn directly on the graphics card.

- **Quick.** Folders open in half the time or less, and menus and Start appear almost at once. [See the measurements](#speed), slow parts included.
- **Quiet.** No adverts, web results or telemetry.
- **More capable.** Two panes, folder sizes, colour tags, bulk rename and previews are built in.
- **Easy to leave.** Crate never modifies `explorer.exe`, and one shortcut brings it back.

![Crate's file manager with tags, folder sizes and a Markdown preview](./images/files.png)

<p align="center">
  <img src="./images/start.png" alt="Start with pinned apps, a folder and named sections" width="49%">
  <img src="./images/search.png" alt="Search showing apps and files" width="49%">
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

| Part&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp; | Highlights |
| --- | --- |
| <img src="./images/icons/files.png" alt="" width="24" align="top">&nbsp;Files | Tabs you can drag between windows, two panes, folder sizes, colour tags, previews with <kbd>Space</kbd> that play sound and video, bulk rename with a live preview, rules that sort a folder, ZIP files, network computers and shares, undo |
| <img src="./images/icons/taskbar.png" alt="" width="24" align="top">&nbsp;Taskbar | Live previews, pins, reordering, tray icons, volume, Wi-Fi, Ethernet, flight mode, Bluetooth, the batteries of wireless mice and headphones, notifications, a clock and calendar that can show your Google and Outlook events, any screen edge, every monitor, and a choice of which one is the main one. The clock, sound, network, Bluetooth and hidden icons can be moved, divided and hidden |
| <img src="./images/icons/launcher.png" alt="" width="24" align="top"> Start and search | Apps, open windows, files, folders, settings, sums and units, with pins, folders and named sections that scroll. You can choose which folders are searched |
| <img src="./images/icons/desktop.png" alt="" width="24" align="top">&nbsp;Desktop | Wallpaper, a new Windows Spotlight picture every day and an icon to choose between four, icons of any size on every monitor, sorting, rename, drag and drop. Icons, their names and the Recycle Bin can be hidden |
| <img src="./images/icons/settings.png" alt="" width="24" align="top">&nbsp;Settings | One window for the look, desktop, taskbar, calendar, Start, search and files, with a home page that opens every part of Windows settings. Changes apply at once |

![The taskbar with pinned apps, a divider, Bluetooth, Wi-Fi, volume and the clock](./images/taskbar.png)

![The batteries of a mouse, headphones and a keyboard on the taskbar, and the panel that lists them](./images/batteries.jpg)

<p align="center">
  <img src="./images/calendar.jpg" alt="Notifications, the clock and a calendar with events from three linked calendars" width="49%">
  <img src="./images/panels.jpg" alt="The network, volume and Bluetooth panels" width="49%">
</p>

![The desktop with the panel that chooses between four Windows Spotlight pictures](./images/desktop.jpg)

![Two folders side by side in one tab, one of them as pictures](./images/two-panes.png)

<p align="center">
  <img src="./images/settings-taskbar.png" alt="Settings for the order and position of the taskbar items" width="49%">
  <img src="./images/settings-calendar.png" alt="Settings for linked calendars" width="49%">
</p>

If Crate keeps crashing, it hands your session back to Explorer by itself.

## Setup

> [!WARNING]
> Crate changes which shell your user signs in to. Read [Recovery](#recovery) first, and try it in a virtual machine if you can.

**With the installer:** get it from [Releases](https://github.com/Jack278/Crate/releases) once a release is published, run it as yourself, not as administrator, then sign out and back in. Choose the `x64` file. The `x86` file is a 32-bit build. It works on the same computers, but its **More options** menus leave out the entries of 64-bit programs. The installers are not signed, so Windows may warn you about them.

**From the source:**

1. Install [Rust](https://rustup.rs/) and Microsoft's C++ build tools, which Rust needs on Windows. Skip the tools if you have Visual Studio with C++. They take several gigabytes.

   ```powershell
   winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
   ```

2. Get the code and install it from a normal prompt, not as administrator. Leave out `-AllowPhysical` in a virtual machine.

   ```powershell
   git clone https://github.com/Jack278/Crate.git
   cd Crate
   powershell -ExecutionPolicy Bypass -File scripts\install.ps1 -AllowPhysical
   ```

3. Sign out and back in.

The first install copies your taskbar and Start pins, your shown and hidden tray icons, the alignment of the taskbar, and the places and size of your desktop icons from Windows. It never changes the originals.

| To | Do this |
| --- | --- |
| Get Explorer back now | Press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> |
| Update | Get Explorer back, run `git pull`, then install again |
| Copy your setup from Windows again | Get Explorer back, then run `crate-setup import`. This replaces Crate's pins and desktop icon places |
| Remove Crate and its settings | Open **Crate settings > About > Uninstall Crate**. Explorer comes back at once, with your taskbar, Start and desktop as you left them |
| Remove Crate, but keep its settings | Run the install script with `-Uninstall`, then sign out and back in |
| Install without building | Copy `install.ps1` and the `.exe` files from `target\release` into one folder, then add `-Bin .` to the install command |
| Search all file names faster | Run `crate-setup install-indexer` as administrator |

To try Crate next to Explorer without changing anything:

```powershell
cargo build --release
.\target\release\crate-shell-core.exe --alongside
```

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

- Store apps, such as Settings and Calculator, need a part of Windows that Explorer normally starts. Crate starts it instead, if your version of Windows 11 has it. Otherwise Crate opens the matching Control Panel page in place of Settings.
- Programs that start through their own task in Windows' Task Scheduler start whatever Task Manager's list of startup apps says. Crate has no part in that.
- <kbd>Win</kbd> with a number, <kbd>M</kbd>, <kbd>B</kbd>, <kbd>T</kbd> or <kbd>H</kbd> does nothing yet.
- Windows lists computers on a network only if network discovery is turned on. You can always type a name such as `\\server`.
- Previews play what Windows itself has a decoder for.
- Batteries are shown for Bluetooth devices that report theirs to Windows, for Logitech devices with a USB receiver, and for AirPods. Crate warns once when one drops below 20%. **Crate settings > Taskbar > Taskbar items** hides them or only the percentage.
- The Bluetooth panel switches Bluetooth on and off and lists your devices. Connecting one opens Windows settings.

## Dependencies

[windows](https://github.com/microsoft/windows-rs), Microsoft's Rust bindings for the Windows API, and [memchr](https://github.com/BurntSushi/memchr) for fast text search. Nothing else is needed to run Crate.

## License

[MIT](LICENSE)
