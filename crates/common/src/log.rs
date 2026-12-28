//! A tiny local log. It records timings and errors, never window titles, file
//! names or anything typed. Nothing leaves the machine.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 1024 * 1024;

pub struct Log {
    file: Option<File>,
    started: Instant,
}

impl Log {
    /// Open `<dir>/<name>.log`. Logging failures never stop the shell.
    pub fn open(dir: Option<&Path>, name: &str) -> Self {
        let file = dir.and_then(|dir| {
            fs::create_dir_all(dir).ok()?;
            let path = dir.join(format!("{name}.log"));
            if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
                let _ = fs::rename(&path, dir.join(format!("{name}.old.log")));
            }
            OpenOptions::new().create(true).append(true).open(path).ok()
        });
        Self {
            file,
            started: Instant::now(),
        }
    }

    /// Milliseconds since this process opened its log.
    pub fn elapsed_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1_000.0
    }

    pub fn write(&self, message: &str) {
        let Some(mut file) = self.file.as_ref() else {
            return;
        };
        let unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let line = format!("{unix} +{:.1}ms {message}\n", self.elapsed_ms());
        let _ = file.write_all(line.as_bytes());
    }
}
