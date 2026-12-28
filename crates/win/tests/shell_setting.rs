//! Checks that installing and removing Crate always leaves a working shell.
//!
//! This edits the real per-user Winlogon setting, so it is ignored by default.
//! Run it in a virtual machine only:
//!
//! ```text
//! cargo test -p crate-win --test shell_setting -- --ignored
//! ```

#![cfg(windows)]

use std::path::Path;

use crate_common::names::*;
use crate_win::registry::{self, Hive};
use crate_win::session::*;

/// One test, because the steps share one registry value.
#[test]
#[ignore = "changes this user's shell setting; run in a VM"]
fn install_and_restore_round_trips() {
    let exe = Path::new(r"C:\Test folder\crate-shell-core.exe");
    let set = |v: &str| registry::write_user_string(WINLOGON_KEY, WINLOGON_SHELL_VALUE, v).unwrap();
    registry::delete_user_value(WINLOGON_KEY, WINLOGON_SHELL_VALUE).unwrap();

    // Default Explorer: restoring removes the override again.
    set_crate_shell(exe).unwrap();
    assert!(crate_is_user_shell());
    assert_eq!(
        user_shell().unwrap(),
        r#""C:\Test folder\crate-shell-core.exe""#
    );
    set_failed_starts(2).unwrap();
    restore_shell().unwrap();
    assert_eq!(user_shell(), None);
    assert_eq!(failed_starts(), 0);

    // Another custom shell comes back, even after installing twice.
    set("other-shell.exe");
    set_crate_shell(exe).unwrap();
    set_crate_shell(exe).unwrap();
    restore_shell().unwrap();
    assert_eq!(user_shell().as_deref(), Some("other-shell.exe"));

    // Restoring when Crate is not installed leaves that shell alone.
    restore_shell().unwrap();
    assert_eq!(user_shell().as_deref(), Some("other-shell.exe"));

    registry::delete_user_value(WINLOGON_KEY, WINLOGON_SHELL_VALUE).unwrap();
    assert_eq!(
        registry::read_string(Hive::CurrentUser, CRATE_KEY, PREVIOUS_SHELL_VALUE),
        None
    );
}
