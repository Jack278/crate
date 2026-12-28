# Architecture

## Layout

```text
apps/shell-core   Watchdog, startup apps, recovery hotkey. Winlogon starts this.
apps/taskbar      One bar per monitor, clock, window buttons, tray host.
crates/common     Logic with no Windows calls. Tested on any operating system.
crates/win        Safe wrappers for Windows calls. The only place with `unsafe`.
tools/setup       Install, uninstall and status.
tools/probe       Risk checks and budget measurements.
```

`launcher`, `indexer` and `files` get their own folders when their milestones start.

## Main interfaces

| Interface | Where | Purpose |
| --- | --- | --- |
| `Handler`, `Message`, `Window` | `win::window` | Window procedures without `unsafe` in the apps |
| `wait` | `win::sync` | Sleeps on processes, events and messages at once |
| `Job` | `win::process` | Ends the taskbar if shell-core dies, but not the apps you launched from it |
| `set_crate_shell`, `restore_shell` | `win::session` | The only code that changes which shell you get |
| `RestartPolicy`, `should_recover` | `common::supervisor` | When to restart and when to give up |
| `TrayModel`, `parse` | `common::tray` | Tray icon state and the untrusted message format |

Processes signal each other with named events:

| Event | Set by | Meaning |
| --- | --- | --- |
| `Local\Crate.Taskbar.Ready` | taskbar | The first frame is on screen |
| `Local\Crate.Stop` | taskbar menu | End Crate and, in shell mode, start Explorer |

## Two modes

- **Shell:** Winlogon started Crate and there is no other taskbar. Crate owns the tray, reserves screen space and runs startup apps.
- **Alongside:** Explorer is still running. Crate's bar sits above Explorer's and leaves everything else alone.

## Recovery rules

1. A crashed taskbar restarts at once, then after 250 ms, 500 ms and 1 s. A fifth crash within a minute triggers recovery.
2. A taskbar that draws nothing within 15 seconds triggers recovery.
3. A start counts as failed until the taskbar has stayed up for 30 seconds. After two failures in a row, the next sign-in goes to Explorer. Signing out within 30 seconds also counts, so the rule errs towards Explorer.
4. Recovery restores the registry value before starting Explorer, because Explorer only becomes the full shell if it is the configured one.

## Undocumented or uncertain

| What | Risk | Handling |
| --- | --- | --- |
| Tray messages sent to `Shell_TrayWnd` | Format could change in any update | Strict parser; `crate-probe risks` checks it end to end |
| `StartupApproved` values | Format is inferred | Unknown or missing values count as enabled |
| `RegisterShellHookWindow` | Marked "not intended for general use" | Falls back to `SetWinEventHook` |
| Winlogon restarting a crashed shell | Behaviour not confirmed | Startup apps are limited to once per session |
| Reading other apps' notifications | May not work without Explorer | Probe only, until milestone 4 |

## Known limits in milestone 1

- Bars draw with a Direct2D window target. DirectComposition arrives in milestone 3.
- Bars stay on top of full-screen apps.
- Buttons have no icons, grouping, thumbnails or drag and drop.
- There is no desktop window, so the background is plain in shell mode.
- `RunOnce` entries are not run.
- A taskbar that hangs after its first frame is not detected. Use the recovery hotkey.
