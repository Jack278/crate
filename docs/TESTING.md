# Testing

Run these locally. The GitHub workflows "Build and test" and "Windows 11" never start by themselves: use **Run workflow** on the Actions page.

## Automated

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench -p crate-common
```

This test changes your shell setting, so run it only in a virtual machine:

```powershell
cargo test -p crate-win --test shell_setting -- --ignored
```

These click through the menus of the real taskbar, Start and file manager. They take the focus for about a minute, use the clipboard and leave a file called `a.txt` in the Recycle Bin, so leave the computer alone meanwhile. Close Crate first:

```powershell
cargo test --workspace --test menu --test menus -- --ignored --test-threads=1
```

## On Windows 11

`scripts/harness.ps1` ends Explorer, runs Crate as the shell, clicks and types through every part, and saves a report with screenshots. **Only run it on a disposable machine.**

```powershell
cargo build --release
.\scripts\harness.ps1 -Bin target\release -Out harness -Disposable
```

The "Windows 11" workflow does this on a GitHub machine when somebody starts it, and replaces the `harness-results` branch with its report. A run takes about 16 minutes.

## On a desktop computer, next to Explorer, 29 December 2026

Windows 11 Home 10.0.26300, an RTX 3090 and two 2560 x 1440 monitors at the same scaling. These were run by a script that sends clicks and keys to Crate's windows, and checked on pictures.

| Check | Result |
| --- | --- |
| A bar on each of two monitors | Works |
| Volume | The level and four outputs are listed. Changing the level was confirmed through Windows' own interface |
| Wi-Fi | The connected network and those nearby are listed |
| Menus of the taskbar, Start, power and account | Work. No power entry was chosen |
| Files: tabs, tearing a tab off, two panes, views, folder sizes, search, filter, tags | Work |
| Files: new folder, rename, bulk rename, copy, paste, delete, undo, compress | Work |
| Files: preview pane, Space, Properties, rules dialog, Recycle Bin list | Work |
| Files: playing video and sound in the pane and with Space, seeking, pausing, a broken file, renaming a file that plays | Work. Tried muted |
| Files: an address on this computer's own network name, a computer that does not exist, network discovery turned off | Work, with an explanation where nothing is found |
| Import: 7 taskbar pins, 18 Start pins, 73 tray icons, alignment | All copied in order, except one Start pin whose app is not installed. Printed or saved to a test folder, not installed |
| Files: light and dark, check boxes, compact, a narrow window | Drawn correctly |
| Settings: both file pages, opened from another page | Work |

`scripts/compare.ps1` times Crate against Explorer. All 7 runs, sorted, in ms, with a photograph of the screen at least every 13 ms:

| Compared with Explorer | Explorer | Crate |
| --- | --- | --- |
| First window, 30 files | 965 974 984 984 986 989 1001 | 480 487 491 502 504 510 521 |
| First window, 10,000 files | 1013 1020 1025 1026 1038 1042 1049 | 484 491 491 497 497 504 520 |
| First window, 40 programs | 958 964 970 983 990 1002 1002 | 474 490 492 497 498 515 558 |
| Another folder while one is open | 974 993 998 999 999 1000 1004 | 60 60 60 64 65 66 72 |
| Into a folder with 10,000 files | 230 235 235 236 237 241 247 | 47 47 47 47 47 48 48 |
| Menu of a file | 733 737 744 744 751 751 761 | 12 12 12 12 12 12 13, as short as one photograph takes |
| Start | 213 213 213 214 215 216 217 | 20 21 21 21 22 22 23 |

| Speed, optimised build | Measured |
| --- | --- |
| First file window, with 10,000 files | 220 to 255 ms, of which about 165 ms load the graphics driver |
| Another window later | 33 to 37 ms |
| 10,000 files, from request to screen | 41 to 47 ms in a new process, 15 to 20 ms after that |
| First taskbar frame | 230 ms |
| Idle CPU over 20 s | 0% |
| Memory of taskbar, launcher and watchdog | 144 MB, much of it the graphics driver |
| Memory of the file manager with 10,000 files | 64 MB |
| Playing 1080p or 4K video | About a fifth of one core, start included. 90 MB more memory in the pane |
| Playing 4500 x 3000 H.264 video, too large for the graphics card | 3.5 cores and 1.7 GB |

## On a disposable machine, 29 December 2026

The file manager was tested here with a real mouse and keyboard, with Explorer ended:

| Check | Result |
| --- | --- |
| Win+E, and a folder as a tab of the open window | Works |
| Rename, copy, paste and delete with keys, and undo for rename and delete | Works |
| Dragging a file onto a folder | Works |
| Dragging a tab out, and back into the other window | Works |
| `explorer.exe FOLDER` and `explorer.exe /select,FILE` open in Crate | Works |
| Pasting a file onto the desktop | Works |
| 10,000 files, from request to screen in a new process | 46 to 62 ms |

The results below are from before the file manager was added.

Windows 11 Enterprise 10.0.26200 on a GitHub-hosted ARM virtual machine, 1024 x 768, one monitor.

| Check | Result |
| --- | --- |
| Taskbar follows windows opening, closing and changing | Works |
| Grouping, live previews | Works |
| Menus for an app, the empty bar, the clock and the Start button | Work. End task ended a program |
| Taskbar on each side of the screen, at each icon position | Drawn correctly, and the clock menu opens |
| Real tray icons, tips, balloons | Works |
| A tray program's own right-click menu, and a window it opens on a click | Works, using a small test program |
| Notification from another app appears and is kept in the list | Works |
| Start, app search, file search, settings search, sums | Works |
| Making and naming a folder in Start | Works |
| Power and account menus | Open with the right entries. None were chosen |
| Settings window | Opens from the clock. Changes apply to running parts at once |
| Marks for where a dragged item lands | Shown on the taskbar, tray, Start and desktop |
| Starting Terminal from search | Works |
| Sound settings | Opens the old Sound window, because Settings cannot start |
| Minimised windows disappear | Works. One dialog that was minimised differently stayed |
| Desktop wallpaper, icons, rename, drag to move, selection box | Works |
| Taskbar killed five times | Explorer restored, shell setting removed |
| Calculator, Settings | **Did not start without Explorer** (`0x80040900`). Crate has started `ShellAppRuntime.exe` since, which has not been tried here yet |

| Speed on this machine, 911,000 files | Measured |
| --- | --- |
| Sign-in to usable taskbar | 0.2 to 0.5 s from Crate starting. A real sign-in was not measured |
| Start visible after a key press | 2 to 9 ms. The first time 18 to 58 ms |
| Slowest search frame while typing | 31 to 36 ms |
| File results from the index | Typically 2 to 13 ms. First searches up to 99 ms |
| Idle CPU | 0.03 to 0.08% of one core |
| Idle memory without the file manager | 96 to 103 MB, of which the index is 48 MB |

The recovery hotkey, one crash and restart, and recovery after two failed starts were tested under Wine only.

## Still unproven

- A real sign-in, and `scripts/install.ps1` or `crate-setup install` from start to finish as a standard user. The test machine runs everything as administrator.
- An ordinary laptop, and Intel or AMD hardware in shell mode.
- Monitors with different scaling, hot plug and docking.
- Choosing another sound output, muting and volume keys.
- Joining and leaving Wi-Fi networks.
- Computers showing up under Network. Neither test machine had any in Windows' own list. Listing and opening the shares of a computer by its address works.
- Signing in to another computer that asks for a password.
- Hearing sound. Playback was tried muted, and the disposable machine never got past the start of a file.
- Files on network drives, USB sticks and phones, and permissions that need an administrator.
- Dropping files on apps, and whether dragged pins and tray icons keep their new place after a restart.
- **Update and shut down** and **Update and restart**. The menu shows them only when Windows has an update waiting for a restart, and the machine had none.
- End task on a program that runs as administrator when Crate does not.
- MSI Afterburner, Logitech and other real tray programs.
- Notification access for a standard user, who may need to give consent.
- Running for more than a few minutes.
