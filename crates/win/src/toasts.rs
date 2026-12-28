//! Reading other apps' notifications through `UserNotificationListener`.

use std::collections::HashSet;
use std::time::Duration;

use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};

use crate::com::Com;
use crate::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub app: String,
    pub title: String,
    pub body: String,
}

/// Windows only sends the event to programs with package identity, which an
/// ordinary program does not have. Without it we glance at the file where
/// Windows keeps notifications, which costs almost nothing, and only read them
/// when it has changed. Folder change events come too late to use here.
const STORE: &str = r"Microsoft\Windows\Notifications\wpndatabase.db-wal";
const GLANCE: Duration = Duration::from_secs(2);
/// That file is NOT documented, so also read this often in case it moves.
const GLANCES_BEFORE_READING: u32 = 15;

/// Whether we may read notifications. Never shows a consent prompt.
pub fn allowed() -> bool {
    UserNotificationListener::Current()
        .and_then(|l| l.GetAccessStatus())
        .is_ok_and(|s| s == UserNotificationListenerAccessStatus::Allowed)
}

/// Call `report` for each notification that arrives from now on. Returns
/// whether Windows gives us events, for the log.
pub fn listen(report: impl Fn(Toast) + Send + 'static, log: impl Fn(&str) + Send + 'static) {
    std::thread::spawn(move || {
        let Ok(_com) = Com::for_background() else {
            return;
        };
        if !allowed() {
            return log("notifications from other apps: not allowed by Windows");
        }
        if let Err(e) = follow(&report, &log) {
            log(&format!("notifications from other apps: {e}"));
        }
    });
}

fn follow(report: &dyn Fn(Toast), log: &dyn Fn(&str)) -> Result<()> {
    let listener = UserNotificationListener::Current()?;
    // Old notifications are in the list already. Only new ones matter.
    let mut seen: HashSet<u32> = current(&listener)?
        .iter()
        .filter_map(|n| n.Id().ok())
        .collect();
    let (wake, woken) = std::sync::mpsc::channel();
    let events = listener
        .NotificationChanged(&TypedEventHandler::new(move |_, _| {
            let _ = wake.send(());
            Ok(())
        }))
        .is_ok();
    let store = std::env::var_os("LOCALAPPDATA")
        .map(|d| std::path::PathBuf::from(d).join(STORE))
        .unwrap_or_default();
    let stamp = || {
        let about = std::fs::metadata(&store).ok()?;
        Some((about.len(), about.modified().ok()?))
    };
    let mut last = stamp();
    log(match (events, &last) {
        (true, _) => "notifications from other apps: Windows sends events",
        (false, Some(_)) => "notifications from other apps: watching their file",
        (false, None) => "notifications from other apps: checking every 30 s",
    });
    loop {
        if events {
            if woken.recv().is_err() {
                return Ok(());
            }
        } else {
            for _ in 0..GLANCES_BEFORE_READING {
                std::thread::sleep(GLANCE);
                let now = stamp();
                if now != last {
                    last = now;
                    break;
                }
            }
        }
        let now = current(&listener)?;
        let ids: HashSet<u32> = now.iter().filter_map(|n| n.Id().ok()).collect();
        for n in &now {
            if n.Id().is_ok_and(|id| !seen.contains(&id)) {
                if let Ok(toast) = read(n) {
                    report(toast);
                }
            }
        }
        seen = ids;
    }
}

fn current(listener: &UserNotificationListener) -> Result<Vec<UserNotification>> {
    let list = listener
        .GetNotificationsAsync(NotificationKinds::Toast)?
        .join()?;
    Ok(list.into_iter().collect())
}

fn read(n: &UserNotification) -> Result<Toast> {
    let app = n
        .AppInfo()
        .and_then(|a| a.DisplayInfo())
        .and_then(|d| d.DisplayName())
        .map_or_else(|_| "Notification".to_string(), |s| s.to_string_lossy());
    let binding = n
        .Notification()?
        .Visual()?
        .GetBinding(&KnownNotificationBindings::ToastGeneric()?)?;
    let mut texts = binding
        .GetTextElements()?
        .into_iter()
        .filter_map(|t| t.Text().ok())
        .map(|t| t.to_string_lossy());
    Ok(Toast {
        app,
        title: texts.next().unwrap_or_default(),
        body: texts.collect::<Vec<_>>().join("\n"),
    })
}
