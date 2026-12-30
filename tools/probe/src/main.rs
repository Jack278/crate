//! Answers the brief's open questions on the machine it runs on. Run it once
//! under Explorer and once under Crate, and compare.

#![forbid(unsafe_code)]

#[cfg(not(windows))]
fn main() {
    eprintln!("Crate only runs on Windows.");
}

#[cfg(windows)]
fn main() {
    imp::main();
}

#[cfg(windows)]
mod imp {
    use std::time::{Duration, Instant};

    use crate_common::names::ALL_EXES;
    use crate_common::protocol;
    use crate_win::pipe::Client;
    use crate_win::probe::{self, Access, Wifi};
    use crate_win::{process, shell};

    const USAGE: &str = "\
crate-probe: check what works with the current shell

  crate-probe risks             Privileges, tray, Wi-Fi and notifications.
  crate-probe store [APP_ID]    Launch a Store app (Calculator by default).
  crate-probe index [WORDS]     Time file searches against the index service.
  crate-probe budget [SECONDS]  Measure Crate's idle CPU and memory.";

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        match args.first().map(String::as_str) {
            Some("risks") => risks(),
            Some("store") => store(args.get(1).map(String::as_str)),
            Some("index") => index(&args[1..].join(" ")),
            Some("budget") => budget(args.get(1).and_then(|s| s.parse().ok()).unwrap_or(30)),
            _ => println!("{USAGE}"),
        }
    }

    fn line(verdict: &str, name: &str, detail: &str) {
        println!("{verdict:<5} {name:<16} {detail}");
    }

    fn risks() {
        probe::init_com();
        let owner = shell::taskbar_owner()
            .and_then(process::image_path)
            .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
        line("INFO", "Tray owner", owner.as_deref().unwrap_or("nobody"));

        match process::is_elevated() {
            Ok(false) => line("PASS", "Privileges", "not running as administrator"),
            Ok(true) => line("FAIL", "Privileges", "running as administrator"),
            Err(e) => line("FAIL", "Privileges", &e.to_string()),
        }
        match probe::tray_round_trip() {
            Ok((true, at)) => {
                line("PASS", "Tray icons", "an icon was added and removed");
                line("INFO", "Tray position", &format!("{at:?}"));
            }
            Ok((false, _)) => line("FAIL", "Tray icons", "Shell_NotifyIcon was refused"),
            Err(e) => line("FAIL", "Tray icons", &e.to_string()),
        }
        match probe::minimised_windows_hide() {
            Ok(hide) => line("INFO", "Minimised", &format!("windows hide: {hide}")),
            Err(e) => line("FAIL", "Minimised", &e.to_string()),
        }
        match probe::wifi() {
            Wifi::Networks(n) => line("PASS", "Wi-Fi", &format!("{n} networks visible")),
            Wifi::NoAdapter => line("SKIP", "Wi-Fi", "no adapter"),
            Wifi::PermissionDenied => line("FAIL", "Wi-Fi", "location permission is needed"),
            Wifi::ServiceUnavailable(e) => line("FAIL", "Wi-Fi", &format!("service error {e}")),
        }
        let identity = probe::has_package_identity();
        line(
            if identity { "PASS" } else { "INFO" },
            "Package identity",
            if identity {
                "present"
            } else {
                "none; notifications will need it"
            },
        );
        match probe::notification_access() {
            Ok(Access::Allowed) => line("PASS", "Notifications", "access allowed"),
            Ok(Access::Denied) => line("FAIL", "Notifications", "access denied"),
            Ok(Access::NotAsked) => line("INFO", "Notifications", "consent not requested yet"),
            Err(e) => line("FAIL", "Notifications", &e.to_string()),
        }
    }

    fn store(app_id: Option<&str>) {
        probe::init_com();
        let app_id = app_id.unwrap_or("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
        match probe::launch_store_app(app_id) {
            Ok(pid) => line(
                "PASS",
                "Store app",
                &format!("process {pid}; check it is visible"),
            ),
            Err(e) => line("FAIL", "Store app", &e.to_string()),
        }
    }

    /// Everything between asking the service and having an answer to show.
    fn index(words: &str) {
        let client = match Client::connect(protocol::PIPE) {
            Ok(c) => c,
            Err(e) => return line("FAIL", "Index service", &e.to_string()),
        };
        match client.ask(protocol::STATUS, protocol::MAX_REPLY) {
            Ok(text) => line("INFO", "Index service", &String::from_utf8_lossy(&text)),
            Err(e) => return line("FAIL", "Index service", &e.to_string()),
        }
        let words = if words.is_empty() { "notepad" } else { words };
        // As if typed: every prefix is one search.
        for (end, _) in words.char_indices().skip(1).chain([(words.len(), ' ')]) {
            let query = &words[..end];
            let request = protocol::encode_query(query, 8);
            let mut times = Vec::new();
            let mut answer = None;
            for _ in 0..10 {
                let started = Instant::now();
                answer = client
                    .ask(&request, protocol::MAX_REPLY)
                    .ok()
                    .and_then(|r| protocol::decode_reply(&r));
                times.push(started.elapsed().as_secs_f64() * 1e3);
            }
            times.sort_by(f64::total_cmp);
            let (median, worst) = (times[5], times[9]);
            let found = answer.map(|(_, f)| f).unwrap_or_default();
            let first = found.first().map_or("nothing", |f| f.path.as_str());
            line(
                if worst < 16.0 { "PASS" } else { "FAIL" },
                query,
                &format!("median {median:.1} ms, worst {worst:.1} ms, first: {first}"),
            );
        }
    }

    /// Reads the counters twice. It does not poll in between, so measuring
    /// does not disturb what is measured.
    fn budget(seconds: u64) {
        let targets: Vec<(u32, String)> = process::list()
            .into_iter()
            .filter(|(pid, name)| {
                *pid != std::process::id()
                    && ALL_EXES.iter().any(|exe| name.eq_ignore_ascii_case(exe))
            })
            .collect();
        if targets.is_empty() {
            return println!("Crate is not running.");
        }
        let before: Vec<_> = targets
            .iter()
            .map(|(pid, _)| process::usage(*pid))
            .collect();
        println!("Measuring for {seconds} s. Leave the computer alone.");
        std::thread::sleep(Duration::from_secs(seconds));

        let (mut memory, mut cpu) = (0.0, 0.0);
        for ((pid, name), before) in targets.iter().zip(before) {
            let (Some(a), Some(b)) = (before, process::usage(*pid)) else {
                println!("{name} exited while being measured");
                continue;
            };
            let mb = b.private_bytes as f64 / 1_048_576.0;
            let ms = (b.cpu_100ns - a.cpu_100ns) as f64 / 10_000.0;
            println!("{name:<24} {mb:>7.1} MB private  {ms:>8.1} ms CPU");
            memory += mb;
            cpu += ms;
        }
        if memory == 0.0 {
            return println!("No data: this system does not report process memory.");
        }
        let percent = cpu / (seconds.max(1) as f64 * 1_000.0) * 100.0;
        let verdict = |ok| if ok { "PASS" } else { "FAIL" };
        line(
            verdict(memory < 80.0),
            "Idle memory",
            &format!("{memory:.1} MB (target under 80 MB)"),
        );
        line(
            verdict(percent < 0.1),
            "Idle CPU",
            &format!("{percent:.3}% of one core (target about 0%)"),
        );
    }
}
