//! The runner emits libtest-compatible case listings and outcome lines.
//!
//! Two of its words are the words of one case and of nobody else:
//! [`SECOND_RUN`] and [`SECOND_RUN_RECORD`], which
//! `two_runs_alive_at_once_each_keep_the_directory_of_their_case` gives the
//! run of the harness that it starts. No list of cases shows them, and no
//! variable of the environment stands for either. A run that is given
//! [`SECOND_RUN`] with no record file, or a record word that names no
//! file, ends with exit 2 and runs no case, so a start that misspells the
//! words passes nothing.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use super::cases::{CASES, base, remove_base};

/// Chooses the run as the second run of the case of two runs.
pub const SECOND_RUN: &str = "--second-run";
/// Names, by the path behind it, the file in which the second run of the
/// case of two runs leaves its process ID. The first run takes the word
/// too and hands it to the second run it starts.
pub const SECOND_RUN_RECORD: &str = "--second-run-record=";

/// Whether the run was given [`SECOND_RUN`], and the file that
/// [`SECOND_RUN_RECORD`] named. The runner sets it before it starts a case.
static TWO_RUNS: OnceLock<(bool, Option<PathBuf>)> = OnceLock::new();

/// Whether [`SECOND_RUN`] chose this run as the second run of the case of
/// two runs.
pub fn second_run() -> bool {
    TWO_RUNS.get().is_some_and(|(second, _)| *second)
}

/// The file that [`SECOND_RUN_RECORD`] named for the second run's process
/// ID.
pub fn second_run_record() -> Option<&'static Path> {
    TWO_RUNS.get().and_then(|(_, record)| record.as_deref())
}

pub fn runner() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut filters = Vec::new();
    let mut skips = Vec::new();
    let (mut list, mut ignored, mut exact) = (false, false, false);
    let (mut second, mut record) = (false, None);
    let mut threads = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--list" => list = true,
            "--ignored" => ignored = true,
            "--exact" => exact = true,
            "--skip" => match rest.next() {
                Some(skip) => skips.push(skip.clone()),
                None => {
                    eprintln!("--skip requires a case name");
                    return ExitCode::from(2);
                }
            },
            flag if flag.starts_with("--skip=") => {
                skips.push(flag.trim_start_matches("--skip=").to_owned());
            }
            "--test-threads" => {
                threads = rest.next().and_then(|value| value.parse::<usize>().ok());
                if threads.is_none_or(|count| count == 0) {
                    eprintln!("--test-threads requires a positive count");
                    return ExitCode::from(2);
                }
            }
            flag if flag.starts_with("--test-threads=") => {
                threads = flag
                    .trim_start_matches("--test-threads=")
                    .parse::<usize>()
                    .ok();
                if threads.is_none_or(|count| count == 0) {
                    eprintln!("--test-threads requires a positive count");
                    return ExitCode::from(2);
                }
            }
            "--format" | "--color" => {
                rest.next();
            }
            SECOND_RUN => second = true,
            flag if flag.starts_with(SECOND_RUN_RECORD) => {
                let file = &flag[SECOND_RUN_RECORD.len()..];
                if file.is_empty() {
                    eprintln!(
                        "{SECOND_RUN_RECORD} requires a file: it is a word of the case of two \
                         runs alone"
                    );
                    return ExitCode::from(2);
                }
                record = Some(PathBuf::from(file));
            }
            flag if flag.starts_with('-') => {}
            filter => filters.push(filter.to_owned()),
        }
    }
    if second && record.is_none() {
        eprintln!(
            "{SECOND_RUN} requires {SECOND_RUN_RECORD}FILE: both are words of the case of two \
             runs alone"
        );
        return ExitCode::from(2);
    }
    TWO_RUNS
        .set((second, record))
        .expect("the runner reads its words once");
    let matches = |name: &str, filter: &str| {
        if exact {
            name == filter
        } else {
            name.contains(filter)
        }
    };
    let chosen: Vec<&(&str, fn())> = CASES
        .iter()
        .filter(|(name, _)| {
            !ignored
                && !skips.iter().any(|skip| matches(name, skip))
                && (filters.is_empty() || filters.iter().any(|filter| matches(name, filter)))
        })
        .collect();
    let filtered = CASES.len() - chosen.len();
    if list {
        for (name, _) in &chosen {
            println!("{name}: test");
        }
        if !chosen.is_empty() {
            println!();
        }
        println!("{} tests, 0 benchmarks", chosen.len());
        return ExitCode::SUCCESS;
    }
    let started = Instant::now();
    println!("\nrunning {} tests", chosen.len());
    let threads = threads
        .or_else(|| {
            std::env::var("RUST_TEST_THREADS")
                .ok()
                .and_then(|count| count.parse().ok())
        })
        .unwrap_or(4usize)
        .max(1);
    let queue = Mutex::new(chosen.iter());
    let failed = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let next = queue.lock().expect("the queue").next();
                    let Some((name, case)) = next else { return };
                    let passed = std::panic::catch_unwind(case).is_ok();
                    println!("test {name} ... {}", if passed { "ok" } else { "FAILED" });
                    if !passed {
                        failed.lock().expect("the failures").push(*name);
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().expect("the failures");
    let passed = chosen.len() - failed.len();
    if !failed.is_empty() {
        println!("\nfailures:");
        for name in &failed {
            println!("    {name}");
        }
        if let Some(base) = base() {
            println!(
                "\nthe directories of this run's cases stay under {}",
                base.display()
            );
        }
    }
    println!(
        "\ntest result: {}. {passed} passed; {} failed; 0 ignored; 0 measured; {filtered} filtered out; finished in {:.2}s\n",
        if failed.is_empty() { "ok" } else { "FAILED" },
        failed.len(),
        started.elapsed().as_secs_f64(),
    );
    if failed.is_empty() {
        remove_base();
        ExitCode::SUCCESS
    } else {
        ExitCode::from(101)
    }
}
