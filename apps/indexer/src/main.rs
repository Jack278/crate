//! The file name index.
//!
//! Runs as a Windows service, because reading the NTFS file table needs
//! administrator rights and nothing else in Crate has them. It answers name
//! searches over a pipe and does nothing else: no network, no settings, and no
//! log files, since a service writing where users can is an old way in.

#![forbid(unsafe_code)]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    imp::main()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Crate only runs on Windows.");
}

#[cfg(windows)]
mod imp {
    use std::process::ExitCode;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, PoisonError, RwLock};
    use std::time::{Duration, Instant};

    use crate_common::index::{Found, Index};
    use crate_common::names::INDEXER_SERVICE;
    use crate_common::protocol;
    use crate_win::ntfs::{self, Record, Volume};
    use crate_win::pipe::{self, Caller};
    use crate_win::{process, service, Result};

    /// Results to look at before hiding the ones the user may not see.
    const CANDIDATES: usize = 200;
    const RETRY: Duration = Duration::from_secs(30);

    struct State {
        volumes: Vec<RwLock<Index>>,
        /// Volumes whose first scan is still running.
        pending: AtomicUsize,
        started: Instant,
        /// Milliseconds until every volume was ready.
        ready_ms: AtomicUsize,
    }

    pub fn main() -> ExitCode {
        let result = match std::env::args().nth(1).as_deref() {
            Some("service") => service::run(INDEXER_SERVICE, || {
                std::thread::spawn(|| {
                    // Without a pipe the service is no use. Ending tells Windows.
                    if serve().is_err() {
                        std::process::exit(1);
                    }
                });
            }),
            Some("console") => serve(),
            _ => {
                println!(
                    "crate-indexer: fast file name search for the Crate launcher\n\n  \
                     Install it with: crate-setup install-indexer\n  \
                     crate-indexer console   Run in this window, as administrator."
                );
                Ok(())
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

    fn serve() -> Result<()> {
        let drives = ntfs::volumes();
        let state = Arc::new(State {
            volumes: drives
                .iter()
                .map(|d| RwLock::new(Index::new(d, ntfs::ROOT)))
                .collect(),
            pending: AtomicUsize::new(drives.len()),
            started: Instant::now(),
            ready_ms: AtomicUsize::new(0),
        });
        for (i, drive) in drives.into_iter().enumerate() {
            let state = state.clone();
            std::thread::spawn(move || keep_current(&state, i, &drive));
        }
        pipe::serve(protocol::PIPE, move |request, caller| {
            answer(&state, request, caller)
        })
    }

    fn apply(index: &mut Index, r: Record) {
        if r.deleted {
            index.remove(r.id);
        } else {
            index.insert(r.id, r.parent, &r.name, r.directory);
        }
    }

    /// Scan one volume, then follow its changes. Starts again if the journal
    /// is reset, or once deleted names take up too much room.
    fn keep_current(state: &State, i: usize, drive: &str) {
        let mut first = true;
        let mut ready = || {
            if std::mem::take(&mut first) {
                let ms = state.started.elapsed().as_millis() as usize;
                state.ready_ms.fetch_max(ms, Ordering::Relaxed);
                state.pending.fetch_sub(1, Ordering::Release);
            }
        };
        loop {
            let _ = scan_and_follow(state, i, drive, &mut ready);
            // One unreadable drive must not hold up answers about the others.
            ready();
            // Also stops a volume that always fails from using the CPU.
            std::thread::sleep(RETRY);
        }
    }

    fn scan_and_follow(
        state: &State,
        i: usize,
        drive: &str,
        mut ready: impl FnMut(),
    ) -> Result<()> {
        let volume = Volume::open(drive)?;
        // Taken before the scan, so that changes during it are not missed.
        let position = volume.position();
        let mut fresh = Index::new(drive, ntfs::ROOT);
        process::in_background(|| volume.scan(|r| apply(&mut fresh, r)))?;
        fresh.shrink();
        *state.volumes[i]
            .write()
            .unwrap_or_else(PoisonError::into_inner) = fresh;
        ready();
        volume.follow(position?, |batch| {
            let mut index = state.volumes[i]
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            for record in batch {
                apply(&mut index, record);
            }
            !index.is_wasteful()
        })
    }

    fn answer(state: &State, request: &[u8], caller: &Caller) -> Option<Vec<u8>> {
        let ready = state.pending.load(Ordering::Acquire) == 0;
        if request == protocol::STATUS {
            let (mut names, mut bytes) = (0, 0);
            for v in &state.volumes {
                let v = v.read().unwrap_or_else(PoisonError::into_inner);
                names += v.len();
                bytes += v.memory();
            }
            let text = format!(
                "ready={ready} volumes={} names={names} memory={:.1}MB scan={}ms",
                state.volumes.len(),
                bytes as f64 / 1_048_576.0,
                state.ready_ms.load(Ordering::Relaxed)
            );
            return Some(text.into_bytes());
        }
        let (query, limit) = protocol::decode_query(request)?;
        let mut found: Vec<Found> = state
            .volumes
            .iter()
            .flat_map(|v| {
                v.read()
                    .unwrap_or_else(PoisonError::into_inner)
                    .search(query, CANDIDATES)
            })
            .collect();
        found.sort_by_key(|f| std::cmp::Reverse(f.score));
        let visible: Vec<Found> = found
            .into_iter()
            .filter(|f| caller.can_see(&f.path))
            .take(limit)
            .collect();
        Some(protocol::encode_reply(ready, &visible))
    }
}
