//! Takes all of Crate off the computer and gives the session back to Explorer.
//!
//! Crate never changes the taskbar, Start, desktop or File Explorer of Windows,
//! so they need no restoring: Explorer finds everything as it left it. What
//! Crate did set is the shell at sign-in and the default for opening folders.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate_common::names::*;
use crate_win::com::Com;
use crate_win::registry;
use crate_win::sync::{Event, Singleton};
use crate_win::{explorer, process, service, session, shell, window};

use crate::imp::{install_dir, Outcome};

const TITLE: &str = "Crate";
/// The shell waits up to 5 seconds for Windows before it starts Explorer.
const SHELL_ENDS: Duration = Duration::from_secs(20);
const EXPLORER_STARTS: Duration = Duration::from_secs(10);
const FILES_END: Duration = Duration::from_secs(10);
/// Time for the user to answer Windows' question about administrator rights.
const SERVICE_GOES: Duration = Duration::from_secs(90);

pub fn run(quiet: bool) -> Outcome {
    let result = remove();
    let text = match &result {
        Ok(left) if left.is_empty() => {
            "Crate has been removed. Windows looks and works as it did before.".to_string()
        }
        Ok(left) => format!(
            "Crate has been removed, except for this:\n\n{}",
            left.join("\n")
        ),
        Err(e) => format!("Crate was not removed.\n\n{e}"),
    };
    println!("{text}");
    if !quiet {
        window::tell(TITLE, &text);
    }
    result.map(drop)
}

/// Returns what could not be removed. An error means that nothing has been
/// deleted.
fn remove() -> Result<Vec<String>, String> {
    let target = install_dir()?;
    let data = session::data_dir().ok_or("LOCALAPPDATA is not set")?;
    // First, because it may have a good reason not to end.
    end_file_manager(&target)?;

    // Before anything is deleted, so that a failure from here on still leaves
    // a shell for the next sign-in.
    session::restore_shell().map_err(|e| e.to_string())?;
    let mut left = Vec::new();
    if let Err(e) = explorer::give_back_folders() {
        left.push(format!("Folders may still open in Crate: {e}"));
    }
    back_to_explorer()?;
    left.extend(remove_service());

    for (pid, name) in running_from(&target) {
        if process::end(pid).is_err() {
            left.push(format!("{name} is still running."));
        }
    }
    let own = std::env::current_exe().ok();
    let moved = own.as_deref().and_then(|own| step_aside(own, &target));
    left.extend(delete_files(&target, &data));
    for key in [CRATE_KEY, UNINSTALL_KEY] {
        if let Err(e) = registry::delete_user_key(key) {
            left.push(format!(r"HKEY_CURRENT_USER\{key}: {e}"));
        }
    }
    if let Some(moved) = moved {
        delete_after_exit(&moved);
    }
    Ok(left)
}

/// Try until there is an answer, for at most this long.
fn wait_for<T>(most: Duration, mut look: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(found) = look() {
            return Some(found);
        }
        if start.elapsed() > most {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Every running program from the folder of the installation but this one.
fn running_from(folder: &Path) -> Vec<(u32, String)> {
    let mut all = process::list();
    all.retain(|(pid, name)| {
        *pid != std::process::id()
            && ALL_EXES.iter().any(|exe| name.eq_ignore_ascii_case(exe))
            && process::image_path(*pid).is_some_and(|p| p.parent() == Some(folder))
    });
    all
}

/// Close the windows of the file manager and wait for it to end. It does not
/// end while it copies or moves files, and must not be stopped then.
pub fn end_file_manager(folder: &Path) -> Outcome {
    let find = || {
        let running = running_from(folder);
        running
            .into_iter()
            .find(|(_, name)| name.eq_ignore_ascii_case(FILES_EXE))
    };
    let Some((pid, _)) = find() else {
        return Ok(());
    };
    for window in shell::app_windows() {
        if window.process() == pid {
            window.close();
        }
    }
    wait_for(FILES_END, || {
        window::send_to(FILES_CONTROL_CLASS, FILES_REQUEST, b"--quit");
        std::thread::sleep(Duration::from_millis(200));
        find().is_none().then_some(())
    })
    .ok_or_else(|| {
        "The file manager is still busy, for example copying files. Wait until it \
         is done and close its windows, then try again."
            .to_string()
    })
}

/// End the running shell, which starts Explorer as its last act.
fn back_to_explorer() -> Outcome {
    if Event::signal_existing(STOP_EVENT) {
        wait_for(SHELL_ENDS, || {
            matches!(Singleton::acquire(CORE_SINGLETON), Ok(Some(_))).then_some(())
        })
        .ok_or("Crate did not close. Sign out and back in, then try again.")?;
    }
    let explorer_runs = || shell::taskbar_owner().map(drop);
    if wait_for(EXPLORER_STARTS, explorer_runs).is_none() {
        session::start_explorer().map_err(|e| format!("Explorer did not start: {e}"))?;
    }
    Ok(())
}

/// The index service, if there is one. Only an administrator may remove it, so
/// Windows asks the user.
fn remove_service() -> Option<String> {
    if !service::exists(INDEXER_SERVICE) {
        return None;
    }
    let ask = || -> Result<(), String> {
        let _com = Com::for_shell().map_err(|e| e.to_string())?;
        let own = std::env::current_exe().map_err(|e| e.to_string())?;
        shell::open_as_administrator_with(&own.to_string_lossy(), "uninstall-indexer")
            .map_err(|e| e.to_string())
    };
    let gone = || (!service::exists(INDEXER_SERVICE)).then_some(());
    if ask().is_ok() && wait_for(SERVICE_GOES, gone).is_some() {
        // That copy deletes its files after the service, and is ours to delete.
        let ended = || {
            let running = process::list();
            let mut copies = running
                .iter()
                .filter(|(pid, name)| name == SETUP_EXE && *pid != std::process::id());
            copies.next().is_none().then_some(())
        };
        wait_for(Duration::from_secs(10), ended);
        return None;
    }
    Some(format!(
        "The index service. To remove it, run this as administrator: sc.exe delete {INDEXER_SERVICE}"
    ))
}

/// Windows does not delete a running program, but lets it move. Go to the
/// folder for temporary files, so that ours can be deleted now.
fn step_aside(own: &Path, folder: &Path) -> Option<PathBuf> {
    if own.parent() != Some(folder) {
        // This copy is not part of the installation.
        return None;
    }
    let name = format!("crate-setup-{}.exe", std::process::id());
    let aside = std::env::temp_dir().join(name);
    std::fs::rename(own, &aside).ok()?;
    Some(aside)
}

/// Delete the programs and everything that Crate has saved. Returns what is
/// still there.
fn delete_files(target: &Path, data: &Path) -> Vec<String> {
    let mut left = Vec::new();
    for exe in ALL_EXES {
        let path = target.join(exe);
        // A program that has just ended may be locked for a moment.
        let gone = || (!path.exists() || std::fs::remove_file(&path).is_ok()).then_some(());
        if wait_for(Duration::from_secs(3), gone).is_none() {
            left.push(path.display().to_string());
        }
    }
    // Fails if somebody else has put something in there, which then stays.
    let _ = std::fs::remove_dir(target);
    let gone = || (!data.exists() || std::fs::remove_dir_all(data).is_ok()).then_some(());
    if wait_for(Duration::from_secs(3), gone).is_none() {
        left.push(data.display().to_string());
    }
    left
}

/// Let the command prompt delete this program once it has ended.
fn delete_after_exit(own: &Path) {
    let wait = "ping -n 2 127.0.0.1 >nul";
    let file = own.display();
    let line = format!(
        "cmd.exe /d /c \"for /l %i in (1,1,300) do @if exist \"{file}\" ({wait} & del \"{file}\" 2>nul)\""
    );
    let _ = process::launch_hidden(&line);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("crate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn everything_of_crate_goes() {
        let root = folder("remove");
        let (target, data) = (root.join("Programs"), root.join("Crate"));
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(data.join("logs")).unwrap();
        for exe in ALL_EXES {
            std::fs::write(target.join(exe), "x").unwrap();
        }
        std::fs::write(data.join("settings.txt"), "x").unwrap();
        std::fs::write(data.join(r"logs\files.log"), "x").unwrap();
        assert_eq!(delete_files(&target, &data), Vec::<String>::new());
        assert!(!target.exists() && !data.exists() && root.exists());
        // Nothing left to do is not a failure.
        assert!(delete_files(&target, &data).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn files_of_somebody_else_stay() {
        let root = folder("keep");
        let (target, data) = (root.join("Programs"), root.join("Crate"));
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join(SETUP_EXE), "x").unwrap();
        std::fs::write(target.join("notes.txt"), "mine").unwrap();
        assert!(delete_files(&target, &data).is_empty());
        assert!(!target.join(SETUP_EXE).exists());
        assert!(target.join("notes.txt").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_running_program_steps_aside_and_is_deleted_later() {
        let root = folder("running");
        let own = root.join(SETUP_EXE);
        // Any program that runs for a moment will do.
        let ping = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        std::fs::copy(ping.join(r"System32\ping.exe"), &own).unwrap();
        let mut running = std::process::Command::new(&own)
            .args(["-n", "3", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        assert_eq!(step_aside(&own, Path::new(r"C:\elsewhere")), None);
        let aside = step_aside(&own, &root).unwrap();
        assert!(delete_files(&root, &root.join("none")).is_empty());
        assert!(!root.exists() && aside.exists());
        delete_after_exit(&aside);
        running.wait().unwrap();
        let gone = wait_for(Duration::from_secs(10), || (!aside.exists()).then_some(()));
        assert!(gone.is_some(), "{} is still there", aside.display());
    }
}
