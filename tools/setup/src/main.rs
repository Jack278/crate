//! Installs and removes Crate for the current user.
//!
//! It copies the executables, sets the per-user shell value and lists Crate
//! under Installed apps. It never touches explorer.exe, other users or
//! machine-wide settings.

#![forbid(unsafe_code)]

#[cfg(not(windows))]
fn main() {
    eprintln!("Crate only runs on Windows.");
}

#[cfg(windows)]
mod remove;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    imp::main()
}

#[cfg(windows)]
mod imp {
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;

    use crate_common::grid;
    use crate_common::names::*;
    use crate_common::store::Store;
    use crate_common::vm::looks_virtual;
    use crate_win::registry::{self, Hive};
    use crate_win::sync::Singleton;
    use crate_win::{apps, com, explorer, import, monitor, process, service, session, window};

    const USAGE: &str = "\
crate-setup: use Crate as your Windows shell

  crate-setup status       Show which shell is active. Changes nothing.
  crate-setup install      Use Crate from your next sign-in.
  crate-setup uninstall    Go back to Explorer from your next sign-in. Keeps
                           your settings.
  crate-setup remove       Go back to Explorer now and delete all of Crate,
                           settings included. Add --quiet to show no message.
  crate-setup import       Copy your pins, tray icons, alignment and the places
                           of your desktop icons from Windows again. The first
                           install does this by itself. Replaces what Crate has
                           now.

These two need a prompt that runs as administrator:

  crate-setup install-indexer      Index all file names for faster search.
  crate-setup uninstall-indexer    Remove the index service again.

Crate is an early prototype, so install refuses to run on a real computer.
Add --allow-physical to override that.

If you are ever stuck without a taskbar:
  Ctrl+Alt+Shift+E         Hand the session back to Explorer.
  Ctrl+Shift+Esc           Open Task Manager, then Run new task and enter:
                           %LOCALAPPDATA%\\Programs\\Crate\\crate-setup.exe uninstall";

    pub type Outcome = Result<(), String>;

    pub fn main() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let result = match args.first().map(String::as_str) {
            Some("status") => status(),
            Some("install") => install(args.iter().any(|a| a == "--allow-physical")),
            Some("uninstall") => uninstall(),
            Some("remove") => super::remove::run(args.iter().any(|a| a == "--quiet")),
            Some("import") => import_again(),
            Some("install-indexer") => install_indexer(),
            Some("uninstall-indexer") => uninstall_indexer(),
            _ => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
        };
        match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        }
    }

    pub fn install_dir() -> Result<PathBuf, String> {
        std::env::var_os("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join(r"Programs\Crate"))
            .ok_or_else(|| "LOCALAPPDATA is not set".into())
    }

    fn is_vm() -> bool {
        let read = |name| {
            registry::read_string(
                Hive::LocalMachine,
                r"HARDWARE\DESCRIPTION\System\BIOS",
                name,
            )
            .unwrap_or_default()
        };
        looks_virtual(&read("SystemManufacturer"), &read("SystemProductName"))
    }

    fn status() -> Outcome {
        let shell = session::user_shell();
        println!(
            "Shell at next sign-in: {}",
            shell.as_deref().unwrap_or("Explorer (default)")
        );
        println!(
            "Virtual machine:       {}",
            if is_vm() { "yes" } else { "no" }
        );
        println!("Failed starts:         {}", session::failed_starts());
        println!(
            "Folders open in:       {}",
            if explorer::has_folders() {
                "Crate"
            } else {
                "Explorer"
            }
        );
        println!("Installed in:          {}", install_dir()?.display());
        Ok(())
    }

    fn install(allow_physical: bool) -> Outcome {
        if process::is_elevated().map_err(|e| e.to_string())? {
            return Err("run this from a normal prompt, not as administrator".into());
        }
        if !allow_physical && !is_vm() {
            return Err(
                "this looks like a real computer. Crate is a prototype, so try it in a \
                        virtual machine first, or add --allow-physical"
                    .into(),
            );
        }
        let source = std::env::current_exe().map_err(|e| e.to_string())?;
        let source = source.parent().ok_or("cannot find my own folder")?;
        let target = install_dir()?;
        copy_all(source, &target)?;
        if let Err(e) = list_as_installed(&target) {
            println!("Crate will be missing from Installed apps: {e}");
        }
        if session::settings().files.take_folders {
            if let Err(e) = explorer::take_folders(&target.join(FILES_EXE)) {
                println!("Other programs will still open folders in Explorer: {e}");
            }
        }
        import_from_windows(false, &target.join(FILES_EXE));
        // Last, so a failed copy can never leave a shell setting that points
        // at a missing file.
        session::set_crate_shell(&target.join(SHELL_CORE_EXE)).map_err(|e| e.to_string())?;
        println!("Crate will start at your next sign-in.");
        println!("To get Explorer back at any time, press Ctrl+Alt+Shift+E.");
        Ok(())
    }

    fn import_again() -> Outcome {
        // The taskbar and Start would write their own lists over the new ones.
        match Singleton::acquire(CORE_SINGLETON) {
            Ok(Some(_)) => {}
            _ => return Err("close Crate first with Ctrl+Alt+Shift+E, then run this again".into()),
        }
        let files = process::sibling(FILES_EXE).map_err(|e| e.to_string())?;
        import_from_windows(true, &files);
        Ok(())
    }

    /// Start with what the user pinned and arranged in Windows. Lists that
    /// Crate has already are only replaced if asked. Nothing here is worth
    /// failing an installation for, so problems are only printed.
    fn import_from_windows(replace: bool, files: &Path) {
        let store = |name| Store::new(session::data_dir(), name);
        let wanted = |name| replace || !store(name).exists();
        let save = |name, what: &str, lines: Vec<String>| {
            if lines.is_empty() {
                return println!("Found no {what} to copy from Windows.");
            }
            match store(name).save(&lines) {
                Ok(()) => println!("Copied from Windows: {} {what}.", lines.len()),
                Err(e) => println!("Could not copy your {what}: {e}"),
            }
        };
        if wanted(SETTINGS) {
            let mut settings = session::settings();
            settings.bar_icons = import::taskbar_alignment();
            match session::save_settings(&settings) {
                Ok(()) => println!("Copied from Windows: the alignment of the taskbar."),
                Err(e) => println!("Could not copy the alignment of the taskbar: {e}"),
            }
        }
        if wanted(TRAY) {
            save(TRAY, "tray icon positions", import::tray_icons());
        }
        if wanted(DESKTOP_PLACES) {
            let mut settings = session::settings();
            if let Some(size) = import::desktop_icon_size() {
                settings.desktop_icon = size;
            }
            // The places only fit together with the size.
            monitor::enable_per_monitor_dpi();
            let places = import::desktop_places(settings.desktop_icon);
            if !places.is_empty() {
                if let Err(e) = session::save_settings(&settings) {
                    println!("Could not copy the size of your desktop icons: {e}");
                }
            }
            let lines = places.iter().map(|(n, c)| grid::to_line(n, *c)).collect();
            save(DESKTOP_PLACES, "desktop icon places", lines);
        }
        if !wanted(TASKBAR_PINS) && !wanted(START_PINS) {
            return;
        }
        let Ok(_com) = com::Com::for_shell() else {
            return println!("Could not copy your pinned apps.");
        };
        let apps = apps::installed();
        if wanted(TASKBAR_PINS) {
            let takes_folders = session::settings().files.take_folders;
            let pins = import::taskbar_pins(&apps, takes_folders.then_some(files));
            save(TASKBAR_PINS, "taskbar pins", pins);
        }
        if wanted(START_PINS) {
            match import::start_pins(&apps) {
                Ok(pins) => save(START_PINS, "Start pins", pins),
                Err(e) => println!("Could not copy your Start pins: {e}"),
            }
        }
    }

    /// Show Crate, with its icon, under Installed apps in Settings.
    fn list_as_installed(target: &Path) -> crate_win::Result<()> {
        let setup = target.join(SETUP_EXE);
        for (name, value) in [
            ("DisplayName", "Crate".to_string()),
            ("DisplayVersion", env!("CARGO_PKG_VERSION").to_string()),
            (
                "DisplayIcon",
                target.join(SHELL_CORE_EXE).display().to_string(),
            ),
            ("InstallLocation", target.display().to_string()),
            ("UninstallString", format!("\"{}\" remove", setup.display())),
        ] {
            registry::write_user_string(UNINSTALL_KEY, name, &value)?;
        }
        registry::write_user_u32(UNINSTALL_KEY, "NoModify", 1)?;
        registry::write_user_u32(UNINSTALL_KEY, "NoRepair", 1)
    }

    /// The file manager stays ready for a while after its last window closed,
    /// and Windows locks the file of a running program.
    fn end_files() {
        if window::send_to(FILES_CONTROL_CLASS, FILES_REQUEST, b"--quit") {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }

    fn copy_all(source: &Path, target: &Path) -> Outcome {
        if source == target {
            return Ok(());
        }
        for exe in ALL_EXES {
            if !source.join(exe).is_file() {
                return Err(format!("{exe} is missing from {}", source.display()));
            }
        }
        std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
        // Before the first copy, so that a failure does not leave a mixture of
        // old and new programs.
        crate::remove::end_file_manager(target)?;
        for exe in ALL_EXES {
            std::fs::copy(source.join(exe), target.join(exe))
                .map_err(|e| format!("could not copy {exe}: {e}. Is Crate running?"))?;
        }
        Ok(())
    }

    fn uninstall() -> Outcome {
        // First, and on its own: getting Explorer back matters most.
        session::restore_shell().map_err(|e| e.to_string())?;
        println!(
            "Shell at next sign-in: {}",
            session::user_shell()
                .as_deref()
                .unwrap_or("Explorer (default)")
        );
        if let Err(e) = explorer::give_back_folders() {
            println!("Folders may still open in Crate: {e}");
        }
        if let Err(e) = registry::delete_user_key(UNINSTALL_KEY) {
            println!("Crate may still show under Installed apps: {e}");
        }
        let target = install_dir()?;
        end_files();
        let kept: Vec<_> = ALL_EXES
            .into_iter()
            .map(|exe| target.join(exe))
            .filter(|path| path.exists() && std::fs::remove_file(path).is_err())
            .collect();
        if kept.is_empty() {
            let _ = std::fs::remove_dir(&target);
        } else {
            println!(
                "Still in use, delete after signing out: {}",
                target.display()
            );
        }
        Ok(())
    }

    /// Only administrators can write here. The service runs with full rights,
    /// so its program must never sit in a folder that the user can change.
    fn service_dir() -> Result<PathBuf, String> {
        std::env::var_os("ProgramFiles")
            .map(|d| PathBuf::from(d).join("Crate"))
            .ok_or_else(|| "ProgramFiles is not set".into())
    }

    fn need_administrator() -> Outcome {
        match process::is_elevated() {
            Ok(true) => Ok(()),
            _ => Err("this needs a prompt that runs as administrator".into()),
        }
    }

    fn install_indexer() -> Outcome {
        need_administrator()?;
        let source = process::sibling(INDEXER_EXE).map_err(|e| e.to_string())?;
        let folder = service_dir()?;
        let target = folder.join(INDEXER_EXE);
        // A running service locks its own file.
        service::uninstall(INDEXER_SERVICE).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        copy_when_free(&source, &target)?;
        service::install(INDEXER_SERVICE, INDEXER_TITLE, &target).map_err(|e| e.to_string())?;
        println!("The index service is running. It holds file names only, in memory.");
        Ok(())
    }

    /// A service takes a moment to let go of its file after it stops.
    fn copy_when_free(source: &Path, target: &Path) -> Outcome {
        let mut last = String::new();
        for _ in 0..20 {
            match std::fs::copy(source, target) {
                Ok(_) => return Ok(()),
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        Err(format!("could not copy {INDEXER_EXE}: {last}"))
    }

    fn uninstall_indexer() -> Outcome {
        need_administrator()?;
        service::uninstall(INDEXER_SERVICE).map_err(|e| e.to_string())?;
        let folder = service_dir()?;
        let target = folder.join(INDEXER_EXE);
        for _ in 0..20 {
            if !target.exists() || std::fs::remove_file(&target).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        let _ = std::fs::remove_dir(&folder);
        println!("The index service has been removed.");
        Ok(())
    }
}
