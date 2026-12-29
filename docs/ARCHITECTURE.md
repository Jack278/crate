# Architecture

## Layout

```text
apps/shell-core   Watchdog, startup apps, recovery hotkey. Winlogon starts this.
apps/taskbar      Bars, previews, tray, volume, Wi-Fi and notification panels.
apps/launcher     Start and search.
apps/desktop      Wallpaper and icons.
apps/settings     The settings window.
apps/indexer      File name index. A Windows service, the only elevated part.
crates/common     Logic with no Windows calls. Tested on any operating system.
crates/resources  Build helper that gives each program its name and icon.
crates/ui         Buttons, switches and lists drawn the same way everywhere.
crates/win        Safe wrappers for Windows calls. The only place with `unsafe`.
tools/setup       Install, uninstall and status.
tools/probe       Risk checks and measurements.
scripts           The install script, icon drawings, and a scripted run for a
                  disposable Windows 11 machine.
```

The desktop is a separate process because its right-click menus load other companies' code. If that crashes, only the desktop restarts. `files` gets its own folder in milestone 6.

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
| `TrayModel`, `parse` | `common::tray` | Tray icon state and the untrusted message format |

Processes signal each other with named events:

| Event | Set by | Meaning |
| --- | --- | --- |
| `Local\Crate.Taskbar.Ready` | taskbar | The first frame is on screen |
| `Local\Crate.Stop` | taskbar menu | End Crate and, in shell mode, start Explorer |

## Settings

Settings are lines of `name=value` in `%LOCALAPPDATA%\Crate\settings.txt`. `common::settings` reads and writes them; unknown lines and bad values are ignored. After saving, the settings window broadcasts the registered message `Crate.SettingsChanged`, and every part reads the file again and redraws.

Start's pins and folders are in `start-pins`, next to it.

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
| `IPolicyConfig`, to change the sound output | Could change in any update | Failure leaves the output as it was. Not tried on real hardware |
| `StartupApproved` values | Format is inferred | Unknown or missing values count as enabled |
| Notification file in `%LOCALAPPDATA%` | Could move | Only its size and date are read, as a hint. Notifications are also read every 30 seconds |
| Dark right-click menus (`uxtheme.dll` ordinals 135 and 136) | Could change in any update | Skipped if missing. Menus are then light |
| `RegisterShellHookWindow` | Marked "not intended for general use" | Only an extra. `SetWinEventHook` does the real work |
| Winlogon restarting a crashed shell | Behaviour not confirmed | Startup apps are limited to once per session |

## Things Windows does not allow

- **Store-only apps, including Settings and Calculator, do not start while Explorer is not the shell.** Windows returns `0x80040900`. Starting them through a second Explorer did not work either. Crate opens the matching Control Panel page instead of Settings. Store packages with a command-line name, such as Terminal and Notepad, do start.
- Windows sends notification events only to apps with package identity. Without it Crate checks a file every 2 seconds.
- Tasks that apps add to their own jump lists cannot be read. Recent files can.

## Known limits

- Desktop icons appear on the main monitor only, and you cannot paste files onto the desktop.
- Wi-Fi networks with enterprise sign-in cannot be joined from Crate.
- The index covers NTFS drives only.
- `RunOnce` entries are not run.
- A taskbar that hangs after its first frame is not detected. Use the recovery hotkey.
