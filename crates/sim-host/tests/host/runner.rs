//! The runner emits libtest-compatible case listings and outcome lines.
//!
//! A case starts the real `sim-host` over fakes and then waits: on that
//! process, on the children it starts and on the stints and gaps it plays
//! in whole seconds. The case's thread sleeps through those waits, so the
//! runner holds more cases side by side than its caller has test threads;
//! [`side_by_side`] states the count, and [`Selection::run`] starts that
//! many workers or one for each case chosen.

use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use super::cases::{CASES, base, remove_base};

/// The cases the runner holds side by side for each test thread that its
/// caller's environment names.
const CASES_A_THREAD: usize = 8;

/// The count of cases the runner holds side by side. `word`, the count of
/// a `--test-threads` word, which the runner admits only where it is
/// positive, stands as given: a caller that wants one case at a time
/// passes that word, as the cases that start this executable on one case
/// do. Without the word the count is [`CASES_A_THREAD`] cases for
/// each thread `environment` names, the value of `RUST_TEST_THREADS`, which
/// reads as four threads where it is absent or no number and as one where
/// it is zero.
pub fn side_by_side(word: Option<usize>, environment: Option<&str>) -> usize {
    word.unwrap_or_else(|| {
        let threads = environment
            .and_then(|count| count.parse::<usize>().ok())
            .unwrap_or(4)
            .max(1);
        threads.saturating_mul(CASES_A_THREAD)
    })
}

/// What the words of a start select from a table of jobs.
pub struct Selection<'a, Job> {
    /// The jobs the words choose, in the table's order.
    pub chosen: Vec<&'a (&'a str, Job)>,
    /// Whether the start lists the chosen jobs and runs none.
    pub list: bool,
    /// The count of a `--test-threads` word, which is positive.
    pub threads: Option<usize>,
}

/// Reads the words of a start against `jobs`, as libtest reads them: a
/// word that is no flag is a filter, `--exact` makes a filter the whole
/// name, `--skip` leaves out what its value matches, and `--ignored`
/// chooses nothing, since no job is ignored.
///
/// # Errors
///
/// The line for standard error of a start that the runner refuses at exit
/// 2: a `--skip` with no value, or a `--test-threads` whose value is no
/// positive count.
pub fn select<'a, Job>(
    jobs: &'a [(&'a str, Job)],
    args: &[String],
) -> Result<Selection<'a, Job>, &'static str> {
    let mut filters = Vec::new();
    let mut skips = Vec::new();
    let (mut list, mut ignored, mut exact) = (false, false, false);
    let mut threads = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--list" => list = true,
            "--ignored" => ignored = true,
            "--exact" => exact = true,
            "--skip" => match rest.next() {
                Some(skip) => skips.push(skip.clone()),
                None => return Err("--skip requires a case name"),
            },
            flag if flag.starts_with("--skip=") => {
                skips.push(flag.trim_start_matches("--skip=").to_owned());
            }
            "--test-threads" => {
                threads = rest.next().and_then(|value| value.parse::<usize>().ok());
                if threads.is_none_or(|count| count == 0) {
                    return Err("--test-threads requires a positive count");
                }
            }
            flag if flag.starts_with("--test-threads=") => {
                threads = flag
                    .trim_start_matches("--test-threads=")
                    .parse::<usize>()
                    .ok();
                if threads.is_none_or(|count| count == 0) {
                    return Err("--test-threads requires a positive count");
                }
            }
            "--format" | "--color" => {
                rest.next();
            }
            flag if flag.starts_with('-') => {}
            filter => filters.push(filter.to_owned()),
        }
    }
    let matches = |name: &str, filter: &str| {
        if exact {
            name == filter
        } else {
            name.contains(filter)
        }
    };
    let chosen = jobs
        .iter()
        .filter(|(name, _)| {
            !ignored
                && !skips.iter().any(|skip| matches(name, skip))
                && (filters.is_empty() || filters.iter().any(|filter| matches(name, filter)))
        })
        .collect();
    Ok(Selection {
        chosen,
        list,
        threads,
    })
}

impl<'a, Job> Selection<'a, Job>
where
    Job: Fn() + Sync + std::panic::RefUnwindSafe,
{
    /// Runs each chosen job once and returns how many workers it started.
    /// It starts [`side_by_side`] of the start's word and `environment`
    /// workers, or one for each job where the jobs are fewer, and none
    /// for an empty selection. A worker counts itself as it starts, then
    /// takes jobs from one queue until the queue is empty, and tells
    /// `ended` each job's name and whether the job returned without a
    /// panic.
    pub fn run(&self, environment: Option<&str>, ended: impl Fn(&'a str, bool) + Sync) -> usize {
        let workers = side_by_side(self.threads, environment).min(self.chosen.len());
        let queue = Mutex::new(self.chosen.iter());
        let started = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    started.fetch_add(1, Ordering::SeqCst);
                    loop {
                        let next = queue.lock().expect("the queue").next();
                        let Some((name, job)) = next else { return };
                        ended(name, std::panic::catch_unwind(job).is_ok());
                    }
                });
            }
        });
        started.into_inner()
    }
}

pub fn runner() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let selection = match select(CASES, &args) {
        Ok(selection) => selection,
        Err(refusal) => {
            eprintln!("{refusal}");
            return ExitCode::from(2);
        }
    };
    let chosen = selection.chosen.len();
    let filtered = CASES.len() - chosen;
    if selection.list {
        for (name, _) in &selection.chosen {
            println!("{name}: test");
        }
        if chosen != 0 {
            println!();
        }
        println!("{chosen} tests, 0 benchmarks");
        return ExitCode::SUCCESS;
    }
    let started = Instant::now();
    println!("\nrunning {chosen} tests");
    let environment = std::env::var("RUST_TEST_THREADS").ok();
    let failed = Mutex::new(Vec::new());
    selection.run(environment.as_deref(), |name, passed| {
        println!("test {name} ... {}", if passed { "ok" } else { "FAILED" });
        if !passed {
            failed.lock().expect("the failures").push(name);
        }
    });
    let failed = failed.into_inner().expect("the failures");
    let passed = chosen - failed.len();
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
