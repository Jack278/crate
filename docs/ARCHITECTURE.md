# Architecture

## Layout

```text
apps/shell-core   Watchdog, startup apps, recovery hotkey. Winlogon starts this.
apps/taskbar      Bars, previews, tray, volume, Wi-Fi and notification panels.
apps/launcher     Start and search.
apps/desktop      Wallpaper and icons.
apps/files        The file manager.
apps/settings     The settings window.
apps/indexer      File name index. A Windows service, the only elevated part.
crates/common     Logic with no Windows calls. Tested on any operating system.
crates/resources  Build helper that gives each program its name and icon.
crates/ui         Buttons, menus and dialogs drawn the same way everywhere.
crates/win        Safe wrappers for Windows calls. The only place with `unsafe`.
tools/setup       Install, uninstall, import and status.
tools/probe       Risk checks and measurements.
scripts           The install script, icon drawings, and a scripted run for a
                  disposable Windows 11 machine.
```

The desktop is a separate process because its right-click menus load other companies' code. If that crashes, only the desktop restarts.

```mermaid
flowchart TD
    W[Winlogon] -->|starts at sign-in| C[shell-core<br/>watchdog, startup apps, hotkey]
    C -->|starts and restarts| T[taskbar<br/>bars, clock, tray]
    C -->|starts and restarts| L[launcher<br/>Start and search]
    C -->|starts and restarts| D[desktop<br/>wallpaper and icons]
    T & L & D -.->|on demand| F[files<br/>file manager]
    L -->|locked-down pipe| I[indexer service<br/>file table and change journal]
    C ==>|hotkey or repeated crashes| E[Explorer]
```

## Main interfaces

| Interface | Where | Purpose |
| --- | --- | --- |
| `Handler`, `Message`, `Window` | `win::window` | Window procedures without `unsafe` in the apps |
| `wait` | `win::sync` | Sleeps on processes, events and messages at once |
| `Job` | `win::process` | Ends the taskbar if shell-core dies, but not the apps you launched from it |
| `set_crate_shell`, `restore_shell` | `win::session` | The only code that changes which shell you get |
| `RestartPolicy`, `should_recover` | `common::supervisor` | When to restart and when to give up |
| `Index` | `common::index` | File names in memory, searched in one forward scan |
| `Factory`, `Painter`, `Canvas` | `win::draw` | Direct2D drawing through DirectComposition, or a plain window as a fallback |
| `Poster` | `win::window` | How worker threads hand results to a UI thread |
| `menu::show` | `ui::menu` | Every menu, including those that other programs add to files |
| `Sheet` | `ui::form` | Dialogs, such as Properties and bulk rename |
| `Operation` | `win::files` | Copying, moving, renaming and deleting through Windows, with what is needed to undo it |
| `TrayModel`, `parse` | `common::tray` | Tray icon state and the untrusted message format |

Processes signal each other with named events:

| Event | Set by | Meaning |
| --- | --- | --- |
| `Local\Crate.Taskbar.Ready` | taskbar | The first frame is on screen |
| `Local\Crate.Stop` | taskbar menu | End Crate and, in shell mode, start Explorer |

## Settings

Settings are lines of `name=value` in `%LOCALAPPDATA%\Crate\settings.txt`. `common::settings` reads and writes them; unknown lines and bad values are ignored. After saving, the settings window broadcasts the registered message `Crate.SettingsChanged`, and every part reads the file again and redraws.

Start's pins and folders are in `start-pins`, next to it.

## The file manager

One `crate-files` process has every window. A second start hands its request to the first and ends. After the last window closes the process waits ten minutes before it ends, because loading the graphics driver is most of the time it takes to start.

- The window never waits for a disk. Reading folders, icons, folder sizes, searches, previews and file operations run on other threads and come back as events.
- Only rows on the screen are drawn, and only their icons are loaded.
- `common::files` has the logic without Windows: sorting, filters, bulk rename, rules, tags and Markdown.
- Tags, pins, views and rules are plain text files next to the settings. Tags belong to paths, so they follow files that Crate moves, but not files that other programs move.
- Copying, moving and deleting use `IFileOperation`, so conflicts, permissions and the Recycle Bin work as in Windows. `tar.exe`, which is part of Windows, makes and extracts archives.
- Audio and video play through Media Foundation, which loads when somebody first presses play. The graphics card decodes and shrinks the pictures. Formats and sizes it does not support, such as H.264 above 4096 pixels, use the processor and much more memory.
- A playing file is locked by Windows, so Crate lets go of it before it moves, renames or deletes anything.
- Computers come from Windows' Network folder and from connections used before, shares from `WNetEnumResource`. If a computer asks for a password, Windows shows its own window for it.
- Extensions of other programs only load when somebody opens **More options**.

Installing makes `crate-files` the user's default for opening folders, and uninstalling puts the old default back. Some programs start Explorer directly. In shell mode the taskbar notices their window, opens the same folder in Crate and closes it. Places that are no real folder, such as Control Panel, stay in Explorer. **Use Crate for all folders** in the settings turns both off.

## Importing from Windows

`crate-setup install` fills lists that Crate does not have yet, and `crate-setup import` replaces them. `common::import` understands the formats and `win::import` reads them. Nothing in Windows is changed.

| Crate's list | Where Windows has it |
| --- | --- |
| `taskbar-pins` | `Favorites` under `Explorer\Taskband`, a list of shell items in order. File Explorer becomes Crate's file manager, unless **Use Crate for all folders** is off |
| `start-pins` | The file that `Export-StartLayout` writes |
| `tray` | `Control Panel\NotifyIconSettings`: which icons are shown, and their order |
| `bar-icons` in `settings` | `TaskbarAl` under `Explorer\Advanced` |

Only `Export-StartLayout` is documented. If Windows changes the others, the import finds nothing and Crate starts with its own defaults.

## The index service

Reading the NTFS file table needs administrator rights, so this part runs as a service under LocalSystem and does nothing else.

- It has no network access code, settings or log files, and keeps names in memory only.
- Its pipe accepts local callers only and rejects oversized or malformed requests.
- Before answering, it checks as the caller whether they may see each file.
- The launcher checks who owns the pipe before trusting it.

## Two modes

- **Shell:** Winlogon started Crate and there is no other taskbar. Crate owns the tray, reserves screen space and runs startup apps.
- **Alongside:** Explorer is still running. Crate's bar sits above Explorer's and leaves everything else alone.

## Recovery rules

The taskbar is essential. If the launcher or desktop keeps crashing, Crate gives up on that part and carries on.

1. A crashed taskbar restarts at once, then after 250 ms, 500 ms and 1 s. A fifth crash within a minute triggers recovery.
2. A taskbar that draws nothing within 15 seconds triggers recovery.
3. A start counts as failed until the taskbar has stayed up for 30 seconds. After two failures in a row, the next sign-in goes to Explorer. Signing out within 30 seconds also counts, so the rule errs towards Explorer.
4. Recovery restores the registry value before starting Explorer, because Explorer only becomes the full shell if it is the configured one.

## Undocumented or uncertain

| What | Risk | Handling |
| --- | --- | --- |
| Tray messages sent to `Shell_TrayWnd` | Format could change in any update | Strict parser; `crate-probe risks` checks adding, removing and position |
| `SetTaskmanWindow` | Could disappear | Looked up by name and skipped if missing |
| `IPolicyConfig`, to change the sound output | Could change in any update | Failure leaves the output as it was. Switching has not been tried |
| `StartupApproved` values | Format is inferred | Unknown or missing values count as enabled |
| Notification file in `%LOCALAPPDATA%` | Could move | Only its size and date are read, as a hint. Notifications are also read every 30 seconds |
| Dark menus of other programs (`uxtheme.dll` ordinals 135 and 136) | Could change in any update | Skipped if missing. Those menus are then light. Crate draws its own |
| `ShellAppRuntime.exe`, which gives Store apps their windows | Part of Windows, not documented, missing in older versions. Activation fails with `0x80040900` without it. **Not yet tried with Crate as the shell** | Started before everything else in shell mode, in the job that ends with Crate. Sign-in waits 5 seconds for it at most. Explorer is only started again once its window is gone. Without it, Settings links open Control Panel |
| `RegisterShellHookWindow` | Marked "not intended for general use" | Only an extra. `SetWinEventHook` does the real work |
| Winlogon restarting a crashed shell | Behaviour not confirmed | Startup apps are limited to once per session |

## Things Windows does not allow

- Windows sends notification events only to apps with package identity. Without it Crate checks a file every 2 seconds.
- Tasks that apps add to their own jump lists cannot be read. Recent files can.

## Known limits

- Desktop icons appear on the main monitor only.
- Computers on a network are found through Windows' own network discovery, which many people have turned off. An address can always be typed.
- From Start, only what `Export-StartLayout` lists is imported.
- Wi-Fi networks with enterprise sign-in cannot be joined from Crate.
- The index covers NTFS drives only.
- `RunOnce` entries are not run.
- A taskbar that hangs after its first frame is not detected. Use the recovery hotkey.
