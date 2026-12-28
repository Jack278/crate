# Test plan for milestone 1

## Automated

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

This test changes your shell setting, so run it only in a virtual machine:

```powershell
cargo test -p crate-win --test shell_setting -- --ignored
```

## Results so far

Tested on 28 December 2026 under Wine 9.0, **not on Windows 11**.

| Check | Result |
| --- | --- |
| Bar, buttons, clock, menu and click to switch | Works |
| Taskbar killed once | Restarted, first frame about 0.5 s later |
| Taskbar killed five times | Explorer restored |
| Recovery hotkey | Explorer restored |
| Third start after two failures | Explorer restored |
| Enabled startup app runs, disabled one does not | Works |
| Shell setting round trip | Passes |

Wine draws in software and does not report process memory, so none of these timings count towards the performance targets.

## To do in a Windows 11 virtual machine

Take a snapshot first. Keep an administrator account that still uses Explorer.

1. Run `crate-probe risks` and `crate-probe store` under Explorer, and save the output.
2. Run `crate-shell-core --alongside`. Check the buttons, clock, menu and a second monitor with different scaling.
3. Run `crate-setup install` as a standard user, then sign out and in.
4. Run both probes again. Compare them with step 1.
5. Start apps that use the tray. Check that their letters appear.
6. Press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd>. Explorer should come back as a full shell.
7. Install again, then end `crate-taskbar.exe` five times within a minute.
8. Install again, then end `crate-shell-core.exe`. Note whether Winlogon restarts it.
9. Run `crate-probe budget 60` with nothing else open.
10. Read `trace taskbar_ready` in `%LOCALAPPDATA%\Crate\logs\shell-core.log`. It counts from when shell-core starts, not from sign-in.

## Still unproven

- Anything on real Windows 11, including every performance target.
- Tray icons from real apps in shell mode.
- Store apps and system flyouts without Explorer.
- Notification access, which needs package identity and consent.
- Wi-Fi listing without location permission.
- Several monitors, mixed scaling and hot plug.
- `crate-setup install` from start to finish. Its registry step is tested, but the full command refuses administrator accounts, and Wine only offers one.
