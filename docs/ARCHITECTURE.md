# Architecture

## Layout

```text
apps/shell-core   Watchdog, startup apps, recovery hotkey. Winlogon starts this.
apps/taskbar      Bars, previews, tray, volume, Wi-Fi, Bluetooth, battery and notification panels.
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

Start's pins, folders and sections are in `start-pins`, next to it. Dividers on the taskbar are lines in `taskbar-pins` between apps, and words in `bar-status` in the settings between the parts of the group with the clock. `desktop-places` has the monitor, column and row of each desktop icon, and `search-folders` the folders chosen for search.

With chosen folders, the launcher lists the files in them itself and does not ask the index service. It reads them again after five minutes at the earliest and stops at 300,000 files.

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
- Extensions of other programs only load when somebody opens **More options**. They load in a helper, `crate-files --shell-menu`, so one that hangs or crashes cannot take a window along. The menu says **Loading…** until the helper answers. A program that keeps the helper waiting for two seconds is left out. The helper ends when the menu closes, or once a chosen command has finished. The desktop uses it too.

Installing makes `crate-files` the user's default for opening folders, and uninstalling puts the old default back. Some programs start Explorer directly. In shell mode the taskbar notices their window, opens the same folder in Crate and closes it. Places that are no real folder, such as Control Panel, stay in Explorer. **Use Crate for all folders** in the settings turns both off.

## Importing from Windows

`crate-setup install` fills lists that Crate does not have yet, and `crate-setup import` replaces them. `common::import` understands the formats and `win::import` reads them. Nothing in Windows is changed.

| Crate's list | Where Windows has it |
| --- | --- |
| `taskbar-pins` | `Favorites` under `Explorer\Taskband`, a list of shell items in order. File Explorer becomes Crate's file manager, unless **Use Crate for all folders** is off |
| `start-pins` | The file that `Export-StartLayout` writes |
| `tray` | `Control Panel\NotifyIconSettings`: which icons are shown, and their order |
| `bar-icons` in `settings` | `TaskbarAl` under `Explorer\Advanced` |
| `desktop-places`, and `desktop-icon-size` in `settings` | `IconLayouts` and `IconSize` under `Shell\Bags\1\Desktop` |

Only `Export-StartLayout` is documented. If Windows changes the others, the import finds nothing and Crate starts with its own defaults.

## Startup apps

`ShellAppRuntime.exe`, which Crate starts for Store apps, also starts the user's startup apps, and does so without checking what is switched off in Task Manager. It skips them if the key `RunStuffHasBeenRun` exists for the session, which is how Windows remembers that they have run. So in shell mode:

1. Crate creates that key before it starts `ShellAppRuntime.exe`.
2. Crate starts the `Run` entries and the Startup folders itself, except those that `StartupApproved` switches off.
3. `crate-shell-core --store-startup`, a process of its own, starts the startup tasks of Store apps that are switched on. If one of these calls hangs or crashes, the shell carries on.

If Crate hands over to Explorer before it has started them, it deletes the key, so that Explorer does.

## The Windows key

`ShellAppRuntime.exe` opens the Start of Windows when <kbd>Win</kbd> is tapped. The launcher's keyboard hook holds back the release of the key and sends an unused key and the release instead, so Windows sees a shortcut and not a tap. The hook also takes <kbd>Ctrl</kbd>+<kbd>Esc</kbd>. Hooks see no keys while a program that runs as administrator has the focus. The same happens if the hook answers later than Windows is willing to wait.

The Start of Windows then lies above every other window and keeps the focus, so Crate's cannot simply open over it. The launcher notices it, sends it <kbd>Esc</kbd>, waits until Windows has given the focus back to the window before, and then opens its own at the place from the settings. This takes about 150 ms.

The other shortcuts are ordinary hotkeys that Explorer has when it runs.

The taskbar never takes the focus, so Start cannot tell by itself that the user clicked there. The bar broadcasts `Crate.CloseStart` after every click, except one on the Start button. It does so last: once Start has closed, Windows brings the window before it forward, and the click on its button would minimise it.

## Menus of tray icons

The menu of a tray icon belongs to its program. Crate only passes the click on. For a hidden icon, the panel stays open while the menu is, so that it is clear which icon the menu is for, and both close together. The panel also closes if no menu appears within 700 ms or when the user goes elsewhere.

Windows does not say when a program shows a menu. `shell::tray_menu_is_open` asks whether the thread in front has a menu open, or whether a window of the program without a taskbar button is in front, because many programs draw their own.

## The group with the clock

`common::status` keeps the order of the clock, sound, network, Bluetooth, batteries and tray icons, which of them are hidden, and the dividers. `BarLayout` places this group and the block of Start and apps. If both have the same place they are next to each other, and otherwise only one in the middle gives way. Hiding the arrow leaves the tray icons that are always shown. Changing the order only redraws the bar. Its window is made again only for another edge, size or monitor.

## Bluetooth

`win::bluetooth` has a thread that reads the radio and the paired devices through WinRT and sleeps until Windows reports a change. Devices with both kinds of Bluetooth are listed once. The button is only on the taskbar if the computer has Bluetooth. Windows has no documented way to connect every kind of device, so the panel opens its settings for that.

## Batteries

`win::battery` has a thread that reads the batteries of wireless devices, and `common::battery` understands the formats and decides when to warn. The thread sleeps while the batteries are hidden, and there are no warnings then. No single source knows every device:

| Devices | Source |
| --- | --- |
| Most Bluetooth headphones, mice and keyboards | A property that Windows keeps for each connected device. Read every minute |
| Logitech devices with a USB receiver | HID++, asked through the receiver every 5 minutes, or every minute until there is an answer. The last level counts for an hour, because a mouse that sleeps does not answer |
| AirPods and Beats | Their Bluetooth broadcast, heard for 4 seconds every 5 minutes, and only while a pair is connected. It has steps of 10% |

- Logitech's own program talks to the same devices. Every request has a mark, so that answers to others, and late ones, are not mixed up. No answer never means that a feature is missing.
- The broadcast of AirPods does not say whose they are. Crate takes the strongest one of the same model as the pair that is connected.
- There is one warning when a battery drops below 20%, and another only after it was charged or above 25%.

## Network button

`win::wlan` and `win::ethernet` each have a thread that sleeps until Windows reports a change. The button shows the cable if one is connected, otherwise Wi-Fi. It is crossed out if Wi-Fi is switched off, or if there is no Wi-Fi and no cable is plugged in. Virtual machines and VPNs add Ethernet adapters that are always connected, so only hardware counts.

Flight mode has no documented interface. `win::flight` uses the one that Windows' own settings use. If a version of Windows lacks it, the panel leaves the switch out.

## Windows Spotlight

Explorer changes the picture of Spotlight every day and has new ones downloaded. In shell mode it does not run, so `apps/desktop/src/spotlight.rs` does both. It is on when `BackgroundType` under `Explorer\Wallpapers` is 3 and the wallpaper is one of Spotlight's. Crate only reads these, so Explorer carries on where it was.

- A thread looks every 15 minutes, and 2 minutes after a failure. Four pictures are downloaded at once and last four days. They are in the folder `spotlight` next to the settings, and `spotlight.txt` says which one is shown.
- The feed is the one that Windows uses. It is not documented. The request is the same for everybody and says nothing about the user. If it stops working, the last picture stays.
- While Spotlight is off, the desktop does not use the network.
- If the wallpaper that Windows has saved changes, that one is shown.
- The icon is no file, so Windows cannot drag it. The desktop moves it, and the Recycle Bin, by itself.

## Calendar

Clicking the clock opens the notifications with a clock and a month below them. `common::ical` reads the iCalendar format, `common::calendar` does the months, `win::http` downloads and `win::calendars` keeps the list of linked calendars. Calendars are linked on the Calendar page of the settings window, which tries the address first. The taskbar has a thread that reads the list again whenever the settings change, and downloads the events.

- Calendars are linked by their private iCal address, which Google and Outlook both offer. Signing in to them instead would need Crate to be registered with Google and Microsoft. The address only allows reading.
- Whoever has the address can read the calendar. It is encrypted for the Windows user with DPAPI before it is saved in `calendars`, and is never logged. Only HTTPS is accepted.
- Without a linked calendar, or with the calendar switched off on that page, the thread sleeps and the taskbar does not use the network. With one, it downloads every 15 minutes, 2 minutes after a failure, and when the panel opens with events older than 5 minutes.
- Events are kept in memory only, so they are missing until the first download after sign-in.
- The file comes from the internet and a panic would end the taskbar, so the parser skips what it does not understand. A test feeds it damaged files.

## Search, compared with PowerToys

PowerToys Run and Command Palette were compared with Crate in December 2026.

| Option of PowerToys | In Crate |
| --- | --- |
| Switching to open windows, unit conversion, running commands, opening addresses and paths | Added to Start |
| A first character that limits the search | Added for files, windows, settings and commands, with the same characters |
| Run as administrator, open the folder, copy the path | Added to Start, with the same keys |
| Apps, files, sums, settings, power commands | Were there already |
| Search in the file manager | Nothing was missing. It has filters by name, type, size, date and tag already |
| The taskbar | PowerToys has no search for it. The button for Start is the way in |
| Web search | Left out. Crate shows no web results |
| Registry, services, installing with WinGet, generating GUIDs and hashes | Left out. They are for administrators and developers, who have better tools for them |
| History, bookmarks | Left out. Pins and recent files do the same |
| Clipboard history | <kbd>Win</kbd>+<kbd>V</kbd> opens the one of Windows |
| Plugins for OneNote, VS Code and Terminal profiles | Left out. The jump lists of those apps have most of it |

## Uninstalling

`crate-setup remove` is what the settings window and Installed apps run:

1. Close the file manager. If it is still copying, stop here with nothing changed.
2. Put back the shell and the default for folders, end Crate and wait for Explorer.
3. Remove the index service, if there is one. Windows asks for an administrator.
4. Delete the programs, `%LOCALAPPDATA%\Crate` and Crate's registry keys. The program doing this moves to the temporary folder first and is deleted when it ends.

The layouts of Windows need no restoring, because Crate never writes to them. `crate-setup uninstall` only does step 2 for the next sign-in and deletes the programs, which makes it the safer one for recovery.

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
| Battery level and connection of a Bluetooth device, two properties without a published name | Could change in any update | Those devices are then not listed |
| Broadcast of AirPods | Format is inferred, and Apple could change it | Strict parser. They are then not listed |
| `IPolicyConfig`, to change the sound output | Could change in any update | Failure leaves the output as it was. Switching has not been tried |
| `StartupApproved` values | Format is inferred | Unknown or missing values count as enabled |
| Notification file in `%LOCALAPPDATA%` | Could move | Only its size and date are read, as a hint. Notifications are also read every 30 seconds |
| Dark menus of other programs (`uxtheme.dll` ordinals 135 and 136) | Could change in any update | Skipped if missing. Those menus are then light. Crate draws its own |
| `ShellAppRuntime.exe`, which gives Store apps their windows | Part of Windows, not documented, missing in older versions. Activation fails with `0x80040900` without it. | Started before everything else in shell mode, in the job that ends with Crate. Sign-in waits 5 seconds for it at most. Explorer is only started again once its window is gone. Without it, Settings links open Control Panel |
| `RunStuffHasBeenRun` under `Explorer\SessionInfo` | Could change in any update | Without it, startup apps that are switched off would start again, and others could start twice |
| WinRT calls that list and start the startup tasks of Store apps | Could change in any update | Run in a process of their own. Those apps then do not start |
| `ITouchKeyboardExperienceManager`, which opens the emoji and clipboard panel | Could change in any update | A call to another process, so it fails without harm. The panel then does not open |
| `IconLayouts`, where Explorer keeps desktop icons | Format is inferred | Strict parser. Without it, icons are lined up from the top left |
| `RegisterShellHookWindow` | Marked "not intended for general use" | Only an extra. `SetWinEventHook` does the real work |
| Winlogon restarting a crashed shell | Behaviour not confirmed | Startup apps are limited to once per session |

## Things Windows does not allow

- Windows sends notification events only to apps with package identity. Without it Crate checks a file every 2 seconds.
- Tasks that apps add to their own jump lists cannot be read. Recent files can.

## Known limits

- Computers on a network are found through Windows' own network discovery, which many people have turned off. An address can always be typed.
- From Start, only what `Export-StartLayout` lists is imported.
- Google and Outlook decide how soon a change reaches the iCal address, which can take hours.
- Work and school accounts may not offer an iCal address, if an administrator has turned it off.
- Events cannot be added or changed from Crate, and there are no reminders.
- Wi-Fi networks with enterprise sign-in cannot be joined from Crate.
- Bluetooth devices are connected and added in Windows settings.
- Headphones that do not report their battery to Windows, and receivers of other companies than Logitech, are not listed among the batteries.
- The index covers NTFS drives only.
- `RunOnce` entries are not run.
- A taskbar that hangs after its first frame is not detected. Use the recovery hotkey.
