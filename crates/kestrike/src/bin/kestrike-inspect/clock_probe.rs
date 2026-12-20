//! `kestrike-inspect clock-probe`: the three preflight reads of the bounded-clock reader, on one host.
//!
//! ```text
//! kestrike-inspect clock-probe [--segment <path>] [--marker <path>] --scale <utc-smeared|utc-stepped>
//!     --read-attempts <n> --bracket-limit-ns <n> --max-uncertainty-ns <n> --wait-ms <n>
//! ```
//!
//! The word opens one reader by `SegmentV2::open` on the two paths, by default the reader's `DEFAULT_SEGMENT` and
//! `DEFAULT_MARKER`, with the scale, the read attempts and the bracket limit it is given, takes its `read`, and
//! prints on standard output what each read gave:
//!
//! - a first line with the words it took and the target architecture, written once the reader stands;
//! - `read=1 readable` where the segment gave a snapshot, and `read=1 unreadable` where it gave none;
//! - `read=2` with `equal` or `mismatch` for the marker device's marker beside the snapshot's, `unreadable` for a
//!   device that gives no marker, and `unjudged` for a marker with no snapshot to compare it with;
//! - `read=3` with the reading's `trust`, its `cause` (the reader's `Untrusted` variant, or `none`), its
//!   `earliest` and `latest` bounds in nanoseconds since the Unix epoch on the scale `--scale` names, its `width`
//!   (`inside` for a trusted reading no wider than `--max-uncertainty-ns`, `wider` for a trusted reading past
//!   it, `unjudged` for an untrusted reading, whose bounds mean nothing and print as 0), the count of
//!   `readings` and the whole milliseconds waited from the word's start on the monotonic clock, rounded up for a
//!   run that ended past a `--wait-ms` above zero, so that its time reads above it.
//!
//! On x86-64 the word reads again, one pause apart, until a trusted reading inside the width stands or `--wait-ms`
//! has passed from its start on the monotonic clock; a wider trusted reading does not end the wait. Where
//! `--wait-ms` is above zero, a reading that ends past it is counted and is no verdict inside the wait, the first
//! included: a run that stands on such a first reading prints it, with a waited time above `--wait-ms`, and its
//! exit status is 1. At `--wait-ms 0` the word takes one reading, which stands. On AArch64, where the reader
//! trusts no reading, and where the segment or the marker device did not open at the reader's construction, it
//! takes one reading and waits for none.
//!
//! Exit status: 0 where reads 1 and 2 pass and read 3 is a trusted reading inside the width that ended inside
//! the wait; 1 for every other reading; 2 for a refused command line, a reader that refuses its construction and
//! a report that cannot be written.
//!
//! The word opens the two files for reading and writes to its two standard streams alone: it creates no file and
//! changes no byte, and it takes no gate. Its reading is its own reader's and says nothing of the reading an
//! owner's reader takes. The reader's open of a path that names a FIFO with no writer waits for one, as an
//! owner's open of that path does, and the word's wait bounds no open.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;
use std::time::{Duration, Instant};

use kestrike::storage::portable::{
    DEFAULT_MARKER, DEFAULT_SEGMENT, MarkerRead, Reading, SegmentV2Inputs,
};
use kestrike::storage::{ClockScale, PhysicalClock, SegmentV2, Trust};

const USAGE: &str = "give clock-probe [--segment <path>] [--marker <path>] --scale <utc-smeared|utc-stepped> --read-attempts <n> --bracket-limit-ns <n> --max-uncertainty-ns <n> --wait-ms <n>";

/// The time between two readings of a wait.
pub(super) const PAUSE: Duration = Duration::from_millis(10);

/// The words of one run.
pub(super) struct Words {
    pub(super) segment: PathBuf,
    pub(super) marker: PathBuf,
    /// The scale's word and the scale it names.
    pub(super) scale: (&'static str, ClockScale),
    pub(super) read_attempts: u32,
    pub(super) bracket_limit_ns: u64,
    pub(super) max_uncertainty_ns: u64,
    pub(super) wait_ms: u64,
}

/// Puts `value` into `slot`, or names a word given twice.
fn set<T>(slot: &mut Option<T>, name: &str, value: T) -> Result<(), String> {
    match slot.replace(value) {
        None => Ok(()),
        Some(_) => Err(format!("{name} is given twice")),
    }
}

/// The decimal count `value` holds for the word `name`.
fn count<T: FromStr>(name: &str, value: &OsStr) -> Result<T, String> {
    value
        .to_str()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| format!("{name} needs a decimal count"))
}

/// The words of `args`, the command line behind `clock-probe`, or the sentence that refuses it.
pub(super) fn words(mut args: impl Iterator<Item = OsString>) -> Result<Words, String> {
    let (mut segment, mut marker, mut scale) = (None, None, None);
    let (mut read_attempts, mut bracket_limit_ns) = (None, None);
    let (mut max_uncertainty_ns, mut wait_ms) = (None, None);
    while let Some(arg) = args.next() {
        let name = arg
            .to_str()
            .ok_or_else(|| format!("unknown argument {}", arg.display()))?;
        let mut value = || args.next().ok_or_else(|| format!("{name} needs a value"));
        match name {
            "--segment" => set(&mut segment, name, PathBuf::from(value()?))?,
            "--marker" => set(&mut marker, name, PathBuf::from(value()?))?,
            "--scale" => {
                let named = match value()?.to_str() {
                    Some("utc-smeared") => ("utc-smeared", ClockScale::UtcSmeared),
                    Some("utc-stepped") => ("utc-stepped", ClockScale::UtcStepped),
                    _ => return Err("--scale needs utc-smeared or utc-stepped".into()),
                };
                set(&mut scale, name, named)?;
            }
            "--read-attempts" => set(&mut read_attempts, name, count(name, &value()?)?)?,
            "--bracket-limit-ns" => set(&mut bracket_limit_ns, name, count(name, &value()?)?)?,
            "--max-uncertainty-ns" => {
                set(&mut max_uncertainty_ns, name, count(name, &value()?)?)?;
            }
            "--wait-ms" => set(&mut wait_ms, name, count(name, &value()?)?)?,
            _ => return Err(format!("unknown argument {name}")),
        }
    }
    let needed = |name: &str| format!("{name} is required");
    let words = Words {
        segment: segment.unwrap_or_else(|| PathBuf::from(DEFAULT_SEGMENT)),
        marker: marker.unwrap_or_else(|| PathBuf::from(DEFAULT_MARKER)),
        scale: scale.ok_or_else(|| needed("--scale"))?,
        read_attempts: read_attempts.ok_or_else(|| needed("--read-attempts"))?,
        bracket_limit_ns: bracket_limit_ns.ok_or_else(|| needed("--bracket-limit-ns"))?,
        max_uncertainty_ns: max_uncertainty_ns.ok_or_else(|| needed("--max-uncertainty-ns"))?,
        wait_ms: wait_ms.ok_or_else(|| needed("--wait-ms"))?,
    };
    // A clock contract refuses a width of zero, and the word takes the contract's width.
    if words.max_uncertainty_ns == 0 {
        return Err("--max-uncertainty-ns needs a width above zero".into());
    }
    Ok(words)
}

/// Whether a reading's width lies inside the width the word was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Width {
    /// A trusted reading no wider than the given width.
    Inside,
    /// A trusted reading wider than the given width, or one whose bounds stand out of order.
    Wider,
    /// An untrusted reading, whose bounds mean nothing.
    Unjudged,
}

fn width(reading: &Reading, max_uncertainty_ns: u64) -> Width {
    // Bounds out of order have no width to lie inside the given one.
    let inside = reading
        .latest
        .checked_sub(reading.earliest)
        .is_some_and(|width| width <= max_uncertainty_ns);
    match reading.trust {
        Trust::Untrusted(_) => Width::Unjudged,
        Trust::Trusted if inside => Width::Inside,
        Trust::Trusted => Width::Wider,
    }
}

/// The reading a run stands on, the count of readings it took, and the time from the run's start to the end of
/// the last of them. Where the bound is above zero the reading is the last that ended at or inside it, or the
/// first reading where that one ended past it; at a bound of zero it is the one reading the run takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Taken {
    pub(super) reading: Reading,
    pub(super) readings: u64,
    pub(super) waited: Duration,
    /// Whether the run ended past a bound above zero: its first reading ended past it, a later reading did and
    /// was dropped, or a pause did. Such a run earns no status 0, and its time is printed rounded up.
    pub(super) late: bool,
}

/// What decides how long a run takes readings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Wait {
    /// Whether the target is one on which the reader can trust a reading: x86-64 alone.
    pub(super) ordered: bool,
    /// Whether the segment and the marker device both opened at the reader's construction.
    pub(super) opened: bool,
    pub(super) max_uncertainty_ns: u64,
    /// The time from the run's start at which the wait ends: no reading follows one taken at or behind it.
    pub(super) bound: Duration,
}

/// The wait of a run with `words` on the target `arch`, whose reader says whether both inputs `opened` at its
/// construction: the width and the bound are the words', the bound in milliseconds, and x86-64 is the one
/// target on which the reader can trust a reading.
pub(super) fn wait(words: &Words, opened: bool, arch: &str) -> Wait {
    Wait {
        ordered: arch == "x86_64",
        opened,
        max_uncertainty_ns: words.max_uncertainty_ns,
        bound: Duration::from_millis(words.wait_ms),
    }
}

/// Takes readings until the wait's rule ends and returns the one the run stands on.
///
/// A wait applies on an ordered target whose two inputs opened: the function then reads again, [`PAUSE`] apart, until
/// a trusted reading no wider than the given width stands or `elapsed` reaches the bound, and a wider trusted reading
/// does not end it. Where no wait applies the function takes one reading. Where the bound is above zero, no reading
/// starts past it, and a reading that ends past it is counted and is no verdict inside the wait, the first included:
/// behind a pause that ends past the bound, as the last pause of a wait on the host's clock does, the run takes no
/// further reading, a reading that itself outlasts the bound leaves the run on the reading before it, and a first
/// reading past the bound is the one the run stands on. Each such run is returned as late. At a bound of
/// zero the one reading stands. `read` takes one reading, `elapsed` gives the time since the run's start and `pause`
/// waits the time it is given: the function reads no clock and no file of its own.
pub(super) fn take(
    wait: &Wait,
    mut read: impl FnMut() -> Reading,
    mut elapsed: impl FnMut() -> Duration,
    mut pause: impl FnMut(Duration),
) -> Taken {
    let (reading, waited) = (read(), elapsed());
    let mut taken = Taken {
        reading,
        readings: 1,
        waited,
        late: !wait.bound.is_zero() && waited > wait.bound,
    };
    let stands = |reading: &Reading| width(reading, wait.max_uncertainty_ns) == Width::Inside;
    while wait.ordered && wait.opened && !stands(&taken.reading) && taken.waited < wait.bound {
        pause(PAUSE.min(wait.bound - taken.waited));
        // No reading starts past the bound. The last pause is cut to the time left, and a pause on the host's
        // clock ends past the time it is given, so there the run waits out its bound and takes no reading at it.
        taken.waited = elapsed();
        if taken.waited > wait.bound {
            taken.late = true;
            break;
        }
        let reading = read();
        taken.readings += 1;
        taken.waited = elapsed();
        if taken.waited > wait.bound {
            taken.late = true;
            break;
        }
        taken.reading = reading;
    }
    taken
}

/// The report's three lines, each with its line feed, and the exit status they stand for: 0 where the segment gave
/// a snapshot, the marker device gave an equal marker and the reading is trusted inside `max_uncertainty_ns` and
/// not late, and 1 for every other reading.
pub(super) fn report(
    inputs: SegmentV2Inputs,
    taken: &Taken,
    max_uncertainty_ns: u64,
) -> (String, u8) {
    let reading = &taken.reading;
    let read_1 = if inputs.snapshot {
        "readable"
    } else {
        "unreadable"
    };
    let read_2 = match inputs.marker {
        MarkerRead::Equal => "equal",
        MarkerRead::Mismatch => "mismatch",
        MarkerRead::Unreadable => "unreadable",
        MarkerRead::Unjudged => "unjudged",
    };
    let (trust, cause) = match reading.trust {
        Trust::Trusted => ("trusted", "none".to_owned()),
        Trust::Untrusted(cause) => ("untrusted", format!("{cause:?}")),
    };
    let width = width(reading, max_uncertainty_ns);
    let judged = match width {
        Width::Inside => "inside",
        Width::Wider => "wider",
        Width::Unjudged => "unjudged",
    };
    // The time of a run that ended past its bound is rounded up, so that it reads above the bound of the first
    // line; every other time is cut to whole milliseconds.
    let waited_ms = if taken.late {
        taken.waited.as_nanos().div_ceil(1_000_000)
    } else {
        taken.waited.as_millis()
    };
    let lines = format!(
        "read=1 {read_1}\nread=2 {read_2}\nread=3 trust={trust} cause={cause} earliest={} latest={} width={judged} readings={} waited-ms={waited_ms}\n",
        reading.earliest, reading.latest, taken.readings,
    );
    let passes = inputs.snapshot
        && inputs.marker == MarkerRead::Equal
        && width == Width::Inside
        && !taken.late;
    (lines, u8::from(!passes))
}

/// Runs the word over `args`, the command line behind `clock-probe`, and returns its exit status.
#[allow(
    clippy::disallowed_methods,
    reason = "the word runs on an operator's host and on no simulated path: it counts its wait on the host's monotonic clock and pauses between two readings"
)]
pub(crate) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
    let start = Instant::now();
    // A write at the process's file size limit comes back as that write's error, so a report or a diagnostic
    // that cannot be written there ends 2 and not by the limit's signal. Set ahead of every write.
    if kestrike::soak::limits_as_errors().is_err() {
        return ExitCode::from(2);
    }
    // A diagnostic that cannot be written changes no exit status.
    let refused = |sentence: String| {
        let _ = writeln!(io::stderr(), "kestrike-inspect: clock-probe: {sentence}");
        ExitCode::from(2)
    };
    let words = match words(args) {
        Ok(words) => words,
        Err(message) => return refused(format!("{message}; {USAGE}")),
    };
    let reader = match SegmentV2::open(
        &words.segment,
        &words.marker,
        words.scale.1,
        words.read_attempts,
        words.bracket_limit_ns,
    ) {
        Ok(reader) => reader,
        Err(error) => {
            return refused(format!("the reader refuses its construction: {error:?}"));
        }
    };
    // The report goes out through a duplicate of standard output. The process's own handle reports a write that
    // fails with a bad descriptor as done, as on a descriptor open for reading alone; a write through the
    // duplicate returns its error.
    let mut out = match io::stdout().as_fd().try_clone_to_owned() {
        Ok(out) => File::from(out),
        Err(error) => return refused(format!("standard output: {error}")),
    };
    let arch = std::env::consts::ARCH;
    match reported(
        &words,
        reader,
        arch,
        &mut out,
        || start.elapsed(),
        std::thread::sleep,
    ) {
        Ok(status) => ExitCode::from(status),
        Err(error) => refused(format!("writing the report: {error}")),
    }
}

/// Writes the report of one run on the target `arch` to `out` and returns its exit status: the first line once
/// the reader stands and ahead of the first reading, then the three reads behind the last reading. `elapsed`
/// gives the time since the run's start and `pause` waits the time it is given, so the function reads no clock
/// of its own beside the reader's.
pub(super) fn reported(
    words: &Words,
    mut reader: SegmentV2,
    arch: &str,
    out: &mut impl Write,
    elapsed: impl FnMut() -> Duration,
    pause: impl FnMut(Duration),
) -> io::Result<u8> {
    // `Debug` escapes the bytes a path holds that are not UTF-8, so the line names each path exactly. The line
    // goes out in one write.
    let first = format!(
        "clock-probe segment={:?} marker={:?} scale={} read-attempts={} bracket-limit-ns={} max-uncertainty-ns={} wait-ms={} arch={arch}\n",
        words.segment,
        words.marker,
        words.scale.0,
        words.read_attempts,
        words.bracket_limit_ns,
        words.max_uncertainty_ns,
        words.wait_ms,
    );
    out.write_all(first.as_bytes())?;
    out.flush()?;
    let wait = wait(words, reader.inputs().opened, arch);
    let taken = take(&wait, || reader.read(), elapsed, pause);
    let (lines, status) = report(reader.inputs(), &taken, words.max_uncertainty_ns);
    out.write_all(lines.as_bytes())?;
    out.flush()?;
    Ok(status)
}
