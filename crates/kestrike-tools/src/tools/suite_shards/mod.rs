//! `suite-shards SHARDS THREADS EXECUTABLE [WORD ...]` runs the cases of one libtest executable in
//! up to `SHARDS` processes of `THREADS` test threads each, all started at once, and exits 0
//! where every process did.
//!
//! One libtest process runs its cases as threads. A start behind a `pre_exec` hook forks that
//! process, and the C library's `fork` holds every allocator arena while the kernel copies the
//! page tables of what all the threads hold resident, so each such start stops the allocations
//! of every other case. A shard is a process of its own: its starts stop its own threads alone,
//! and it copies what its own cases hold.
//!
//! The tool takes the cases from the executable's own listing, `EXECUTABLE --list --format terse`
//! with each `WORD` behind it, and deals them in that order, one a shard in turn, so every listed
//! case runs in exactly one shard and two shards differ by at most one case. A `WORD` is a filter
//! or one of `--exact`, `--ignored` and `--include-ignored`; any other word that opens with `-`
//! is refused, since the tool cannot tell which shard a value behind it belongs to. A shard is
//! started as `EXECUTABLE --test-threads=THREADS [--ignored | --include-ignored] --exact CASE ...`
//! with standard input at `/dev/null`. On Linux each shard leads a process group of its own and
//! asks for `SIGKILL` at the end of the tool's thread that started it. A case reads the group of
//! its test process as that process's own, places children in it and stops them there, so the
//! group holds one test process, as in a run of one process. A signal to the tool's group reaches
//! no shard; the end of the tool does, by whatever signal the tool ends.
//!
//! When every shard has ended, the tool writes each shard's standard output and standard error
//! to its own, in the order of the shards, and then one line on standard output with the shards'
//! summed counts. It exits 101, libtest's status for a failed case, where a shard ended with
//! another status than 0, and 2 for a usage error, a listing that fails, a shard that does not
//! start, and a standard output that refuses the report.
//!
//! As Cargo's runner for a target, `target.<triple>.runner` holds the tools binary, the
//! checkout's top, the tool's name and the two numbers; Cargo puts the executable and the words
//! behind them.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Output, Stdio};

pub const NAME: &str = "suite-shards";

#[cfg(test)]
mod tests;

/// The words that open with `-` and pass: each changes which cases the listing names, and the
/// last two also which cases a shard runs.
const LISTING_FLAGS: [&str; 3] = ["--exact", "--ignored", "--include-ignored"];

const USAGE: &str = "usage: suite-shards SHARDS THREADS EXECUTABLE [WORD ...]";

/// `dealt` returns the shards of `cases`: shard `n` holds the cases at `n`, `n + shards`,
/// `n + 2 * shards` and so on, in the listing's order. It returns no empty shard, so fewer
/// cases than `shards` give one shard a case.
///
/// # Panics
///
/// `dealt` panics where `shards` is 0.
pub fn dealt(cases: &[String], shards: usize) -> Vec<Vec<&str>> {
    assert!(shards > 0, "a run has a shard");
    (0..shards.min(cases.len()))
        .map(|first| {
            cases
                .iter()
                .skip(first)
                .step_by(shards)
                .map(String::as_str)
                .collect()
        })
        .collect()
}

/// `listed` returns the case names of `executable --list --format terse` with `words` behind it:
/// the text ahead of `: test` on each line that ends so. A benchmark's line names no case.
fn listed(executable: &OsStr, words: &[OsString]) -> Result<Vec<String>, String> {
    let output = Command::new(executable)
        .args(["--list", "--format", "terse"])
        .args(words)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("the listing does not start: {error}"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(format!("the listing ended with {}: {said}", output.status));
    }
    let text =
        String::from_utf8(output.stdout).map_err(|_| "the listing is no UTF-8 text".to_owned())?;
    Ok(text
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .map(str::to_owned)
        .collect())
}

/// `counts` returns the passed, failed and ignored counts of the last libtest result line of
/// `stdout`, and `None` where it holds no such line or the line holds no three counts.
fn counts(stdout: &[u8]) -> Option<[u64; 3]> {
    let text = String::from_utf8_lossy(stdout);
    let line = text
        .lines()
        .rev()
        .find(|line| line.starts_with("test result: "))?;
    let count = |label: &str| {
        let ahead = line.split_once(label)?.0;
        ahead.rsplit([' ', '.']).next()?.parse::<u64>().ok()
    };
    Some([count(" passed;")?, count(" failed;")?, count(" ignored;")?])
}

/// `own_group` makes the child that `shard` starts the leader of a new process group and has it
/// ask for `SIGKILL` at the end of the thread that starts it. A child whose parent is no longer
/// this process when it asks fails its start, since no end of that thread is left to signal it.
#[cfg(target_os = "linux")]
fn own_group(shard: &mut Command) {
    use std::os::unix::process::CommandExt;

    let parent = libc::pid_t::try_from(std::process::id()).expect("a process id fits");
    // `prctl` reads its four variadic operands as `unsigned long` values.
    let death = libc::c_ulong::try_from(libc::SIGKILL).expect("a signal number fits");
    let unused: libc::c_ulong = 0;
    shard.process_group(0);
    // SAFETY: between fork and exec the hook makes the system calls `prctl` and `getppid`, which
    // are async-signal-safe, and reads `errno`; it touches no memory of the parent.
    unsafe {
        shard.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, death, unused, unused, unused) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let said = |line: &str, code: u8| {
        let _ = writeln!(io::stderr().lock(), "{NAME}: {line}");
        code
    };
    let [shards, threads, executable, words @ ..] = args else {
        return said(USAGE, 2);
    };
    let number = |word: &OsString| {
        let parsed = word.to_str().and_then(|text| text.parse::<usize>().ok());
        parsed.filter(|&number| number > 0)
    };
    let (Some(shards), Some(threads)) = (number(shards), number(threads)) else {
        return said(USAGE, 2);
    };
    let refused = words.iter().find(|word| {
        let bytes = word.as_encoded_bytes();
        bytes.starts_with(b"-") && !LISTING_FLAGS.iter().any(|flag| bytes == flag.as_bytes())
    });
    if let Some(word) = refused {
        let line = format!(
            "{} is no filter and none of {}",
            Path::new(word).display(),
            LISTING_FLAGS.join(", ")
        );
        return said(&line, 2);
    }
    let cases = match listed(executable, words) {
        Ok(cases) => cases,
        Err(line) => return said(&line, 2),
    };
    let begun = std::time::Instant::now();
    let kept = words
        .iter()
        .filter(|word| *word == "--ignored" || *word == "--include-ignored");
    let kept: Vec<&OsString> = kept.collect();
    let parts = dealt(&cases, shards);
    let ended: Vec<io::Result<Output>> = std::thread::scope(|scope| {
        let waits: Vec<_> = parts
            .iter()
            .map(|part| {
                let mut shard = Command::new(executable);
                shard
                    .arg(format!("--test-threads={threads}"))
                    .args(&kept)
                    .arg("--exact")
                    .args(part)
                    .stdin(Stdio::null());
                #[cfg(target_os = "linux")]
                own_group(&mut shard);
                scope.spawn(move || shard.output())
            })
            .collect();
        waits
            .into_iter()
            .map(|wait| wait.join().expect("a shard's reader returns"))
            .collect()
    });
    let (mut sums, mut code) = ([0u64; 3], 0);
    for (at, end) in ended.iter().enumerate() {
        let output = match end {
            Ok(output) => output,
            Err(error) => return said(&format!("shard {at} does not start: {error}"), 2),
        };
        if io::stdout().lock().write_all(&output.stdout).is_err() {
            return said("standard output refuses the report", 2);
        }
        let _ = io::stderr().lock().write_all(&output.stderr);
        if !output.status.success() {
            code = 101;
        }
        for (sum, count) in sums
            .iter_mut()
            .zip(counts(&output.stdout).unwrap_or_default())
        {
            *sum += count;
        }
    }
    let [passed, failed, ignored] = sums;
    let line = format!(
        "{NAME}: {} shards of {threads} test threads: {passed} passed; {failed} failed; \
         {ignored} ignored; {} listed; finished in {:.2}s",
        parts.len(),
        cases.len(),
        begun.elapsed().as_secs_f64()
    );
    let mut out = io::stdout().lock();
    if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
        return said("standard output refuses the report", 2);
    }
    code
}
