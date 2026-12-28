//! Times searches over a million made-up names. Run with:
//! `cargo bench -p crate-common`

use crate_common::index::Index;
use std::time::Instant;

fn main() {
    let words = [
        "report", "budget", "holiday", "IMG", "invoice", "kernel", "module", "system", "photo",
        "index", "data", "Config", "readme", "service", "driver", "update", "local", "cache",
    ];
    let kinds = ["txt", "dll", "jpg", "docx", "json", "exe", "log", "rs"];
    let mut index = Index::new("C:", 5);
    // A small generator, so that every run sees the same names.
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let started = Instant::now();
    for id in 0..1_000_000u64 {
        let folder = id % 20 == 0;
        let parent = if id < 100 {
            5
        } else {
            100 + (next(id as usize) as u64 / 20) * 20
        };
        let mut name = format!("{}_{}{}", words[next(18)], words[next(18)], next(100_000));
        if !folder {
            name.push('.');
            name.push_str(kinds[next(8)]);
        }
        index.insert(100 + id, parent, &name, folder);
    }
    index.shrink();
    println!(
        "built {} names in {:.0} ms, {:.1} MB",
        index.len(),
        started.elapsed().as_secs_f64() * 1e3,
        index.memory() as f64 / 1_048_576.0
    );
    for query in [
        "r",
        "re",
        "rep",
        "report",
        "report budget",
        "holiday12",
        "zzzz",
        "e",
    ] {
        let mut times: Vec<f64> = (0..15)
            .map(|_| {
                let t = Instant::now();
                std::hint::black_box(index.search(query, 20));
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "{query:<14} median {:>6.2} ms  worst {:>6.2} ms",
            times[7], times[14]
        );
    }
}
