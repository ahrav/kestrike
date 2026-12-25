//! ```text
//! kestrike-inspect --image <path> [--range <start>:<end>]
//! kestrike-inspect clock-probe [--segment <path>] [--marker <path>] --scale <utc-smeared|utc-stepped>
//!     --read-attempts <n> --bracket-limit-ns <n> --max-uncertainty-ns <n> <--wait-ms <n>|--no-wait-bound>
//! kestrike-inspect clock-writer --pid <n> [--segment <path>]
//! kestrike-inspect build
//! kestrike-inspect formats listed <file>
//! kestrike-inspect formats compare <listed file> <printed file>
//! kestrike-inspect formats compatible <printed file> <printed file>
//! kestrike-inspect bind-record --state-dir <dir> --volume <id> --address <pci> [--eni <id>]
//! kestrike-inspect bind-starts --ran <seconds> [--span <seconds>]
//! kestrike-inspect --version
//! ```
//!
//! `main` answers `--version` or `-V` anywhere among the arguments through `version::answer` and returns its
//! status. Otherwise the first argument selects the command. `clock-probe` makes the bounded-clock reader's three preflight
//! reads, as the `clock_probe` module states them. `build` prints this program's own build, the SHA-256 of its
//! executable and the format set it declares, as `kestrike::failover::rollout::print` states the text, and exits
//! 0, or 1 where the executable could not be read or the print could not be written; a word behind it is
//! refused with status 2. `formats` reads files of such prints, as the `formats` module states its three words.
//! `bind-record` and `bind-starts` run `bind_words::record` and `bind_words::starts`. The image scan runs for
//! every other command line.
//!
//! The scan covers the whole image by default. Each candidate verifies under
//! the chunk length its own header states, and its line prints that length:
//! a volume's objects stand under the volume's configured chunk length, and
//! the checkpoint units and delta blocks of its metadata area under one I/O
//! unit.
//!
//! Arguments are read as OS strings: `--image` takes any path the OS can
//! name, its bytes passed through unchanged. Option names must be UTF-8,
//! and `--range` is two decimal `u64` offsets with `start <= end <=` the
//! image length.
//! Messages quote the path with its non-UTF-8 bytes escaped, so they name it
//! exactly. The image is only read.

use std::ffi::OsString;
use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::PathBuf;
use std::process::ExitCode;

use kestrike::failover::rollout::Family;
use kestrike::storage::{Crc32c, Window, inspect};
use kestrike::version::{self, Access, Format};

const REVISION: Option<&str> = version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));

const FORMATS: [Format; 2] = [
    Format::Family(Family::RecordHeader, Access::Reads),
    Format::Family(Family::Mappings, Access::Reads),
];

mod clock_probe {
    //! `kestrike-inspect clock-probe`: the three preflight reads of the bounded-clock reader, on one host.
    //!
    //! ```text
    //! kestrike-inspect clock-probe [--segment <path>] [--marker <path>] --scale <utc-smeared|utc-stepped>
    //!     --read-attempts <n> --bracket-limit-ns <n> --max-uncertainty-ns <n> <--wait-ms <n>|--no-wait-bound>
    //! ```
    //!
    //! The word opens one reader on the two paths, by default the reader's `DEFAULT_SEGMENT` and
    //! `DEFAULT_MARKER`: it opens each path itself, for reading and without waiting for another process, and
    //! constructs the reader over the opened files by `SegmentV2::from_files`, with the scale, the read attempts and
    //! the bracket limit it is given. It takes the reader's `read`, and
    //! prints on standard output what each read gave:
    //!
    //! - a first line with the words it took, the target architecture and the words `time-ns` and `inputs`, written
    //!   once the reader stands. The line names the run's mode in the place of its bound: `wait-ms=<n>`, or the bare
    //!   word `no-wait-bound`. `time-ns` names the time namespace of the word's own process, the one whose clocks its reader samples:
    //!   the text of the link `/proc/self/ns/time`, in quotes, as the word read it once ahead of its first reading;
    //!   `time-ns=absent` where that directory lists another namespace entry and no entry `time`, the evidence of a
    //!   kernel that keeps one time namespace; and `time-ns=unreadable` where the link cannot be read for another
    //!   cause, a directory that is missing, cannot be listed or lists no namespace entry among them. `inputs` says
    //!   which of the two inputs opened: `both-opened`, `segment-unopened`, `marker-unopened` or `both-unopened`, so
    //!   two inputs that opened and gave nothing are told from two that did not open;
    //! - `read=1 readable` where the segment gave a snapshot, and `read=1 unreadable` where it gave none;
    //! - `read=2` with `equal` or `mismatch` for the marker device's marker beside the snapshot's, `unreadable` for a
    //!   device that gives no marker, and `unjudged` for a marker with no snapshot to compare it with;
    //! - `read=3` with the reading's `trust`, its `cause` (the reader's `Untrusted` variant, or `none`), its
    //!   `earliest` and `latest` bounds in nanoseconds since the Unix epoch on the scale `--scale` names, its `width`
    //!   (`inside` for a trusted reading no wider than `--max-uncertainty-ns`, `wider` for a trusted reading past
    //!   it, `unjudged` for an untrusted reading, whose bounds mean nothing and print as 0), the count of
    //!   `readings` and the whole milliseconds waited from the word's start on the monotonic clock, rounded up for a
    //!   run that ended past a `--wait-ms` above zero, so that its time reads above it. In a run that was given no
    //!   bound, where a wait applies, the line opens with the word `blocked` ahead of those members:
    //!   `read=3 blocked trust=..`. The members behind it are what the one sample showed and pass nothing.
    //!
    //! The word takes one of two modes. `--wait-ms <n>` gives a bound, and `--no-wait-bound`, which takes no value
    //! and is refused beside `--wait-ms`, says that the change supplied none. With no bound the word takes one
    //! reading and prints reads 1 and 2 as that reading observed them. On x86-64 with both inputs open, where a
    //! wait applies, it prints read 3 as blocked and its exit status is 1, whatever the sample shows, a fresh
    //! trusted reading inside the width among them: one sample is no verdict of a wait that was given no bound.
    //! Where an input did not open, and on AArch64, read 3 is printed as the reading with its cause, as in a run
    //! with a bound, and the status is 1. `--wait-ms 0` is a bound of zero, the numeric one-shot: one reading,
    //! which stands and can end 0.
    //!
    //! On x86-64 the word reads again, one pause apart, until a trusted reading inside the width stands or `--wait-ms`
    //! has passed from its start on the monotonic clock; a wider trusted reading does not end the wait. Where
    //! `--wait-ms` is above zero, a reading that ends past it is counted and is no verdict inside the wait, the first
    //! included: a run that stands on such a first reading prints it, with a waited time above `--wait-ms`, and its
    //! exit status is 1. Reads 1 and 2 are taken with each reading and are kept or dropped with it: the three lines
    //! of a report are of the one reading the run stands on, and the count of readings and the time waited are
    //! the whole run's. At `--wait-ms 0` the word takes one reading, which stands. On AArch64, where the reader
    //! trusts no reading, and where the segment or the marker device did not open at the reader's construction, it
    //! takes one reading and waits for none.
    //!
    //! Exit status: 0 where reads 1 and 2 pass and read 3 is a trusted reading inside the width that ended inside
    //! the wait, in a run that was given a bound; 1 for every other reading; 2 for a refused command line, an input that opens as a pipe, a reader
    //! that refuses its construction and
    //! a report that cannot be written.
    //!
    //! The word opens the two files for reading, reads the link `/proc/self/ns/time` and writes to its two standard
    //! streams alone: it creates no file and
    //! changes no byte, and it takes no gate. Its reading is its own reader's and says nothing of the reading an
    //! owner's reader takes. The word opens the segment first with `O_NOATIME`, as the reader's own open does, and
    //! without it where that open fails; an input whose open fails stays absent for the reader's life, and the
    //! reader opens no path. A path that opens as a pipe is refused by the kind of the opened descriptor, ahead of
    //! the first line: the word ends 2 at once with a sentence on standard error that names the input and with no
    //! line on standard output. An owner's open of such a path waits for a writer, and the reader reads no pipe.
    //! Every other kind of file is handed to the reader, a device among them, and is read as an owner's reader
    //! reads it.

    use std::ffi::{OsStr, OsString};
    use std::fs::{File, OpenOptions};
    use std::io::{self, Write};
    use std::os::fd::{AsFd, AsRawFd};
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;
    use std::str::FromStr;
    use std::time::{Duration, Instant};

    use kestrike::storage::portable::{
        ClockWriter, DEFAULT_MARKER, DEFAULT_SEGMENT, MarkerRead, Reading, SegmentV2Inputs,
    };
    use kestrike::storage::{ClockScale, PhysicalClock, SegmentV2, Trust};

    const USAGE: &str = "give clock-probe [--segment <path>] [--marker <path>] --scale <utc-smeared|utc-stepped> --read-attempts <n> --bracket-limit-ns <n> --max-uncertainty-ns <n> <--wait-ms <n>|--no-wait-bound>";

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
        /// The bound `--wait-ms` gives, in milliseconds, or none for the word `--no-wait-bound`: the run for a
        /// change that supplied no bound.
        pub(super) wait_ms: Option<u64>,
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
        let mut no_wait_bound = None;
        while let Some(arg) = args.next() {
            let name = arg
                .to_str()
                .ok_or_else(|| format!("unknown argument {}", arg.display()))?;
            let mut value = || args.next().ok_or_else(|| format!("{name} needs a value"));
            match name {
                "--no-wait-bound" => set(&mut no_wait_bound, name, ())?,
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
            // The two words are two modes: a bound, zero among them, or the statement that none was supplied.
            wait_ms: match (wait_ms, no_wait_bound) {
                (Some(_), Some(())) => {
                    return Err("--wait-ms and --no-wait-bound are given together".into());
                }
                (Some(wait_ms), None) => Some(wait_ms),
                (None, Some(())) => None,
                (None, None) => return Err(needed("--wait-ms or --no-wait-bound")),
            },
        };
        // A clock contract refuses a width of zero, and the word takes the contract's width.
        if words.max_uncertainty_ns == 0 {
            return Err("--max-uncertainty-ns needs a width above zero".into());
        }
        Ok(words)
    }

    /// What the `ns` directory of a process gives for its time namespace.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) enum TimeNs {
        /// The text of the link `time`, which names the namespace.
        Link(OsString),
        /// The directory lists another namespace entry and no entry `time`.
        Absent,
        /// The link cannot be read for another cause: the entry is no link, or the directory is missing, cannot be
        /// listed or lists no namespace entry, as a masked or partial `/proc` gives it.
        Unreadable,
    }

    impl TimeNs {
        /// The value of the first line's word `time-ns`: the link's text in quotes, with the bytes that are not UTF-8
        /// escaped, or the bare word `absent` or `unreadable`, which no quoted text equals.
        fn word(&self) -> String {
            match self {
                Self::Link(text) => format!("{text:?}"),
                Self::Absent => "absent".to_owned(),
                Self::Unreadable => "unreadable".to_owned(),
            }
        }
    }

    /// Reads the link `time` of `ns`, the `ns` directory of a process, once. A missing entry reads absent only on
    /// the evidence [`lists_another`] gives. The read opens no file for writing.
    pub(super) fn time_ns(ns: &Path) -> TimeNs {
        match std::fs::read_link(ns.join("time")) {
            Ok(text) => TimeNs::Link(text.into_os_string()),
            Err(error) if error.kind() == io::ErrorKind::NotFound && lists_another(ns) => {
                TimeNs::Absent
            }
            Err(_) => TimeNs::Unreadable,
        }
    }

    /// Whether the directory `ns` lists a namespace entry, which is a link, and no entry `time`. A directory that
    /// cannot be listed, or an entry of it that cannot be read, shows neither.
    fn lists_another(ns: &Path) -> bool {
        let Ok(entries) = std::fs::read_dir(ns) else {
            return false;
        };
        let mut another = false;
        for entry in entries {
            let Ok(entry) = entry else {
                return false;
            };
            if entry.file_name() == "time" {
                return false;
            }
            another |= std::fs::read_link(entry.path()).is_ok();
        }
        another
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

    /// One candidate reading with the two observations the report prints ahead of it, each taken at that reading.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct Observed {
        pub(super) reading: Reading,
        /// What the reader's two inputs gave behind this reading: whether a snapshot stands, and what the marker
        /// device gives beside it.
        pub(super) inputs: SegmentV2Inputs,
        pub(super) writer: ClockWriter,
        pub(super) settled: bool,
    }

    /// The reading a run stands on with its two observations, the count of readings it took, and the time from the
    /// run's start to the end of the last of them. Where the bound is above zero the reading is the last that ended
    /// at or inside it, or the first reading where that one ended past it; at a bound of zero it is the one reading
    /// the run takes. The count and the time are the whole run's, a dropped reading included.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct Taken {
        /// The reading the run stands on and the two observations taken at it. The three are kept or dropped
        /// together, so the report's three lines are of one attempt.
        pub(super) observed: Observed,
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
        /// None where the run was given no bound: it takes one reading, and where a wait would apply its report
        /// reads read 3 blocked.
        pub(super) bound: Option<Duration>,
    }

    /// The wait of a run with `words` on the target `arch`, whose reader says whether both inputs `opened` at its
    /// construction: the width and the bound are the words', the bound in milliseconds, and x86-64 is the one
    /// target on which the reader can trust a reading.
    pub(super) fn wait(words: &Words, opened: bool, arch: &str) -> Wait {
        Wait {
            ordered: matches!(arch, "x86_64" | "aarch64"),
            opened,
            max_uncertainty_ns: words.max_uncertainty_ns,
            bound: words.wait_ms.map(Duration::from_millis),
        }
    }

    /// Takes readings until the wait's rule ends and returns the one the run stands on.
    ///
    /// A wait applies on an ordered target whose two inputs opened: the function then reads again, [`PAUSE`] apart, until
    /// a trusted reading no wider than the given width stands or `elapsed` reaches the bound, and a wider trusted reading
    /// does not end it. Where no wait applies the function takes one reading. Where the bound is above zero, it is
    /// checked ahead of each later reading, and a reading that ends past it is counted and is no verdict inside the
    /// wait, the first included: behind a pause that ends past the bound, as the last pause of a wait on the host's
    /// clock does, the run takes no further reading, and a later reading that itself outlasts the bound is dropped
    /// with its two observations and leaves the run on the reading before it. The first reading is taken whatever
    /// the bound: one that starts or ends past it is the one the run stands on. Each such run is returned as late,
    /// and its report ends 1. At a bound of
    /// zero, and with no bound, the one reading stands. `read` takes one reading with its two observations, `elapsed` gives the time
    /// since the run's start and `pause`
    /// waits the time it is given: the function reads no clock and no file of its own.
    pub(super) fn take(
        wait: &Wait,
        mut read: impl FnMut() -> Observed,
        mut elapsed: impl FnMut() -> Duration,
        mut pause: impl FnMut(Duration),
    ) -> Taken {
        let (observed, waited) = (read(), elapsed());
        let bound = wait.bound.unwrap_or(Duration::ZERO);
        let mut taken = Taken {
            observed,
            readings: 1,
            waited,
            late: !bound.is_zero() && waited > bound,
        };
        let stands = |reading: &Reading| width(reading, wait.max_uncertainty_ns) == Width::Inside;
        while wait.ordered
            && wait.opened
            && !stands(&taken.observed.reading)
            && !taken.observed.settled
            && taken.waited < bound
        {
            pause(PAUSE.min(bound - taken.waited));
            // No later reading starts past the bound. The last pause is cut to the time left, and a pause on the
            // host's clock ends past the time it is given, so there the run waits out its bound and takes no
            // reading at it.
            taken.waited = elapsed();
            if taken.waited > bound {
                taken.late = true;
                break;
            }
            let observed = read();
            taken.readings += 1;
            taken.waited = elapsed();
            if taken.waited > bound {
                taken.late = true;
                break;
            }
            taken.observed = observed;
        }
        taken
    }

    /// The report's three lines, each with its line feed, and the exit status they stand for: 0 where the segment gave
    /// a snapshot, the marker device gave an equal marker and the reading is trusted inside the width of `wait`,
    /// not late and not blocked, and 1 for every other reading. Reads 1 and 2 are the observations `taken` holds
    /// beside its reading. A run that was given no bound, on a target and over inputs where a wait applies, reads
    /// read 3 blocked: the third line opens with the word `blocked` ahead of the reading's members, which are what
    /// the one sample showed and pass nothing, and the status is 1 whatever they are.
    pub(super) fn report(taken: &Taken, wait: &Wait) -> (String, u8) {
        let Observed {
            reading,
            inputs,
            writer,
            settled,
        } = &taken.observed;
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
        let width = width(reading, wait.max_uncertainty_ns);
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
        let settled_failure = *settled && matches!(reading.trust, Trust::Untrusted(_));
        let blocked = wait.bound.is_none() && wait.ordered && wait.opened && !settled_failure;
        let verdict = if blocked { "blocked " } else { "" };
        let recorded = match writer {
            ClockWriter::Target => String::new(),
            writer => format!(" writer={writer}"),
        };
        let lines = format!(
            "read=1 {read_1}\nread=2 {read_2}\nread=3 {verdict}trust={trust} cause={cause} earliest={} latest={} width={judged} readings={} waited-ms={waited_ms}{recorded}\n",
            reading.earliest, reading.latest, taken.readings,
        );
        let passes = inputs.snapshot
            && inputs.marker == MarkerRead::Equal
            && width == Width::Inside
            && !taken.late
            && !blocked;
        (lines, u8::from(!passes))
    }

    /// Opens one input of the word for reading and without waiting for another process. `flags` are the flags of
    /// each open the function tries, in order, each beside `O_NONBLOCK`, under which the open of a FIFO with no
    /// writer returns at once. The input is `None` where every open fails, as for an absent file.
    ///
    /// A FIFO is refused, by the kind of the opened descriptor and never by the path's, with a sentence that names
    /// the input as `named`: an owner's open of that path waits for a writer, and the reader's positioned reads
    /// take no pipe. Every other kind is admitted. An admitted descriptor is set to wait again, so the reads the
    /// reader makes through it are the reads an owner's reader makes.
    fn admitted(path: &Path, named: &str, flags: &[libc::c_int]) -> Result<Option<File>, String> {
        let open = |flags: &libc::c_int| {
            OpenOptions::new()
                .read(true)
                .custom_flags(flags | libc::O_NONBLOCK)
                .open(path)
                .ok()
        };
        let Some(file) = flags.iter().find_map(open) else {
            return Ok(None);
        };
        let kind = match file.metadata() {
            Ok(meta) => meta.file_type(),
            Err(error) => {
                return Err(format!(
                    "the kind of the {named} {path:?} is not read: {error}"
                ));
            }
        };
        if kind.is_fifo() {
            return Err(format!(
                "the {named} {path:?} opens as a pipe, which the probe does not read"
            ));
        }
        let fd = file.as_raw_fd();
        // SAFETY: `file` owns `fd` for the calls' duration. `F_GETFL` reads no third argument, and `F_SETFL` reads
        // one `int`, which `flags & !libc::O_NONBLOCK` is.
        let waits = unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            flags >= 0 && libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK) >= 0
        };
        if !waits {
            let error = io::Error::last_os_error();
            return Err(format!("the {named} {path:?} is not set to wait: {error}"));
        }
        Ok(Some(file))
    }

    /// The reader of a run with `words`, over the two inputs as [`admitted`] opens them, with the value of the
    /// first line's word `inputs`, which says which of the two opened; or the sentence that
    /// refuses the run: an input that opens as a pipe, the segment's ahead of the marker device's, or a reader
    /// that refuses its construction. The segment's first open suppresses access-time updates, as the reader's
    /// own open does; where that open fails, as for a caller that neither owns the file nor holds `CAP_FOWNER`,
    /// the second opens without it.
    pub(super) fn reader(words: &Words) -> Result<(SegmentV2, &'static str), String> {
        let segment = admitted(&words.segment, "segment", &[libc::O_NOATIME, 0])?;
        let marker = admitted(&words.marker, "marker device", &[0])?;
        let inputs = match (segment.is_some(), marker.is_some()) {
            (true, true) => "both-opened",
            (false, true) => "segment-unopened",
            (true, false) => "marker-unopened",
            (false, false) => "both-unopened",
        };
        SegmentV2::from_files(
            segment,
            marker,
            words.scale.1,
            words.read_attempts,
            words.bracket_limit_ns,
        )
        .map(|reader| (reader, inputs))
        .map_err(|error| format!("the reader refuses its construction: {error:?}"))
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
        // The link of this process, the one whose clocks the reader samples, read once ahead of every reading.
        let time_ns = time_ns(Path::new("/proc/self/ns"));
        let (reader, inputs) = match reader(&words) {
            Ok(standing) => standing,
            Err(sentence) => return refused(sentence),
        };
        // The report goes out through a duplicate of standard output. The process's own handle reports a write that
        // fails with a bad descriptor as done, as on a descriptor open for reading alone; a write through the
        // duplicate returns its error.
        let mut out = match io::stdout().as_fd().try_clone_to_owned() {
            Ok(out) => File::from(out),
            Err(error) => return refused(format!("standard output: {error}")),
        };
        let standing = Standing {
            arch: std::env::consts::ARCH,
            time_ns: &time_ns,
            inputs,
        };
        match reported(
            &words,
            reader,
            &standing,
            &mut out,
            || start.elapsed(),
            std::thread::sleep,
        ) {
            Ok(status) => ExitCode::from(status),
            Err(error) => refused(format!("writing the report: {error}")),
        }
    }

    /// What a run stands on beside its words once its reader stands, each a word of the first line.
    pub(super) struct Standing<'a> {
        /// The target architecture.
        pub(super) arch: &'a str,
        pub(super) time_ns: &'a TimeNs,
        /// Which of the two inputs opened, as [`reader`] words it.
        pub(super) inputs: &'a str,
    }

    /// Writes the report of one run that stands on `standing` to `out` and returns its exit status: the first line
    /// once the reader stands and ahead of the first reading, with the run's mode, the target, the time namespace
    /// and the inputs that opened behind the words it took, then the three reads behind
    /// the last reading. `elapsed`
    /// gives the time since the run's start and `pause` waits the time it is given, so the function reads no clock
    /// of its own beside the reader's.
    pub(super) fn reported(
        words: &Words,
        mut reader: SegmentV2,
        standing: &Standing,
        out: &mut impl Write,
        elapsed: impl FnMut() -> Duration,
        pause: impl FnMut(Duration),
    ) -> io::Result<u8> {
        // The run's mode: its bound, or the word that it was given none.
        let bound = match words.wait_ms {
            Some(wait_ms) => format!("wait-ms={wait_ms}"),
            None => "no-wait-bound".to_owned(),
        };
        // `Debug` escapes the bytes a path holds that are not UTF-8, so the line names each path exactly. The line
        // goes out in one write.
        let first = format!(
            "clock-probe segment={:?} marker={:?} scale={} read-attempts={} bracket-limit-ns={} max-uncertainty-ns={} {bound} arch={} time-ns={} inputs={}\n",
            words.segment,
            words.marker,
            words.scale.0,
            words.read_attempts,
            words.bracket_limit_ns,
            words.max_uncertainty_ns,
            standing.arch,
            standing.time_ns.word(),
            standing.inputs,
        );
        out.write_all(first.as_bytes())?;
        out.flush()?;
        let wait = wait(words, reader.inputs().opened, standing.arch);
        // Each candidate reading carries what the two inputs gave behind it.
        let observe = || {
            let reading = reader.read();
            Observed {
                reading,
                inputs: reader.inputs(),
                writer: reader.writer(),
                settled: reader.settled(&reading),
            }
        };
        let taken = take(&wait, observe, elapsed, pause);
        let (lines, status) = report(&taken, &wait);
        out.write_all(lines.as_bytes())?;
        out.flush()?;
        Ok(status)
    }
}

mod clock_writer {
    use std::ffi::OsString;
    use std::fs::File;
    use std::io::{self, Write};
    use std::os::fd::AsFd;
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;
    use std::time::Instant;

    use kestrike::storage::portable::{DEFAULT_SEGMENT, inspect_writer};

    const USAGE: &str = "give clock-writer --pid <n> [--segment <path>]";

    #[derive(Debug, PartialEq, Eq)]
    pub(super) struct Words {
        pub(super) pid: u32,
        pub(super) segment: PathBuf,
    }

    pub(super) fn words(mut args: impl Iterator<Item = OsString>) -> Result<Words, String> {
        let (mut pid, mut segment) = (None, None);
        while let Some(arg) = args.next() {
            let name = arg
                .to_str()
                .ok_or_else(|| format!("unknown argument {}", arg.display()))?;
            let value = args.next().ok_or_else(|| format!("{name} needs a value"));
            let given = match name {
                "--pid" => {
                    let text = value?;
                    let digits = text.to_str().filter(|text| {
                        !text.starts_with('0') && text.bytes().all(|byte| byte.is_ascii_digit())
                    });
                    let parsed = digits.and_then(|text| text.parse::<u32>().ok());
                    let parsed = parsed.filter(|pid| i32::try_from(*pid).is_ok());
                    pid.replace(parsed.ok_or("--pid needs a process id above zero")?)
                        .is_some()
                }
                "--segment" => segment.replace(PathBuf::from(value?)).is_some(),
                _ => return Err(format!("unknown argument {name}")),
            };
            if given {
                return Err(format!("{name} is given twice"));
            }
        }
        Ok(Words {
            pid: pid.ok_or("--pid is required")?,
            segment: segment.unwrap_or_else(|| PathBuf::from(DEFAULT_SEGMENT)),
        })
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "the word runs on an operator's host and on no simulated path: it counts its wait for the daemon's mapping on the host's monotonic clock and pauses between two looks"
    )]
    pub(crate) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
        let start = Instant::now();
        if kestrike::soak::limits_as_errors().is_err() {
            return ExitCode::from(2);
        }
        let said = |status: u8, sentence: String| {
            let _ = writeln!(io::stderr(), "kestrike-inspect: clock-writer: {sentence}");
            ExitCode::from(status)
        };
        let words = match words(args) {
            Ok(words) => words,
            Err(message) => return said(2, format!("{message}; {USAGE}")),
        };
        let record = match inspect_writer(
            Path::new("/proc"),
            words.pid,
            &words.segment,
            || start.elapsed(),
            std::thread::sleep,
        ) {
            Ok(record) => record,
            Err(sentence) => return said(1, sentence),
        };
        let written = io::stdout()
            .as_fd()
            .try_clone_to_owned()
            .map(File::from)
            .and_then(|mut out| {
                out.write_all(format!("{record}\n").as_bytes())?;
                out.flush()
            });
        match written {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => said(2, format!("writing the record: {error}")),
        }
    }
}

mod formats {
    //! `kestrike-inspect formats`: three words over files of prints, the text a program's word `build` writes.
    //!
    //! ```text
    //! kestrike-inspect formats listed <file>
    //! kestrike-inspect formats compare <listed file> <printed file>
    //! kestrike-inspect formats compatible <printed file> <printed file>
    //! ```
    //!
    //! A file of prints holds prints, none, one or several, each a build line and the family rows under it, as
    //! `kestrike::failover::rollout::print` states the lines. `listed` and `compare` read a file through that
    //! module's `entries`, which refuses three lines alone: one that is neither a build line nor a family row
    //! under one, a row with a range that runs high to low, and a row that names a family a second time in its
    //! entry. So an entry that lacks a family of the set, or names one beyond it, is read and compared.
    //!
    //! - `listed` prints each entry of the file as a print, in the file's order.
    //! - `compare` takes each build of the printed file in turn and prints one verdict behind its build line:
    //!   `absent` where the line states no digest or the listed file holds no entry of that digest; `equal` where
    //!   every listed entry of that digest holds the build's rows; and otherwise `differs` with the first family
    //!   in which the build differs from the first listed entry of that digest, in the file's order, that holds
    //!   other rows, and with the side that holds it, `listed`,
    //!   `printed`, `both` or `neither`. Two entries hold equal rows only family by family, in the read range and
    //!   in the write range, over each family of the set in the set's order and then each further family either
    //!   entry names; a family that one side alone holds is a difference, and so is a family of the set that
    //!   neither holds, so two entries are equal only where each holds every family of the set. Under a
    //!   `differs` line stands the row each side holds of that family, behind the side's name. A printed file
    //!   that holds no build gets the one line `absent: the printed file states no build`.
    //! - `compatible` reads each file as one build's own print through that module's `read`, which takes a whole
    //!   set of the families through the set's constructor, and prints the two builds and then what the gate's
    //!   rule (`kestrike::failover::rollout::compatible`) returns in each direction: `compatible`, or `refused`
    //!   with the rule's refusal, which names the family. It says nothing of equality.
    //!
    //! Exit status: 0 where `listed` printed its file, where `compare` printed `equal` for each build of a
    //! printed file that holds one or more, and where `compatible` printed `compatible` twice; 1 for another
    //! verdict; 2 for a refused command line, a file that is no regular file, a file that cannot be read as
    //! text of at most [`LIMIT`] bytes, a file its reader refuses and a report that cannot be written, at the
    //! process's file size limit too, where no signal ends the run. Each word opens the files it is given for
    //! reading and writes to its two standard streams alone. A word reads its files whole and refuses them
    //! ahead of its first write, and then writes each entry or verdict as it decides it, so it holds no report:
    //! a report that cannot be written can end 2 behind the lines that were.

    use std::ffi::{OsStr, OsString};
    use std::fs::{File, OpenOptions};
    use std::io::{self, BufWriter, Read, Write};
    use std::os::fd::AsFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::Path;
    use std::process::ExitCode;

    use kestrike::failover::rollout::print::{self, Entry};
    use kestrike::failover::rollout::{Family, compatible};
    use kestrike::failover::zone_loop::directory::MAX_HOSTS;

    const USAGE: &str = "give formats listed <file>, formats compare <listed file> <printed file> or formats compatible <printed file> <printed file>";

    /// The most bytes of one file a word takes as text; it reads one byte more to tell a longer file. A release
    /// lists at most `MAX_HOSTS + 1` format sets, one for each host a directory lists and one for its target,
    /// and a print of the set's families holds under 2 KiB, so a file of a release's whole list stands within
    /// the bound: 8,390,656 bytes.
    const LIMIT: u64 = (MAX_HOSTS as u64 + 1) * 2048;

    /// What a word writes behind its files, which it has read and has not refused: it writes its report to the
    /// writer it is given, each entry or verdict as it decides it, and returns its exit status.
    type Report = Box<dyn FnOnce(&mut dyn Write) -> io::Result<u8>>;

    /// A word's report, or the sentence that refuses the run with status 2.
    type Verdict = Result<Report, String>;

    /// The text of the file at `path`, a regular file. The open waits for no other process (`O_NONBLOCK`), so
    /// the open of a pipe with no writer returns at once, and a file that is no regular file is refused by
    /// the kind of the opened descriptor, ahead of the read: a read of a pipe would wait for a writer. The
    /// flag stays set, since a read of a regular file waits for no process with it or without it. `Debug`
    /// escapes the bytes a path holds that are not UTF-8, so a refusal names the path exactly.
    fn file(path: &Path) -> Result<String, String> {
        let mut text = String::new();
        let opened = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path);
        let read = opened.and_then(|file| {
            if !file.metadata()?.is_file() {
                return Err(io::Error::other("not a regular file"));
            }
            file.take(LIMIT + 1).read_to_string(&mut text)
        });
        match read {
            Ok(_) if text.len() as u64 > LIMIT => Err(format!(
                "reading {path:?}: the file holds more than {LIMIT} bytes"
            )),
            Ok(_) => Ok(text),
            Err(error) => Err(format!("reading {path:?}: {error}")),
        }
    }

    /// The entries of the file of prints at `path`.
    fn entries(path: &Path) -> Result<Vec<Entry>, String> {
        print::entries(&file(path)?).map_err(|refusal| format!("{path:?}: {refusal:?}"))
    }

    fn listed(path: &Path) -> Verdict {
        let entries = entries(path)?;
        Ok(Box::new(move |out| {
            for entry in &entries {
                write!(out, "{entry}")?;
            }
            Ok(0)
        }))
    }

    /// The `differs` verdict on the first family in which `listed` and `printed` differ, with the row each
    /// holds of it on a line of its own; none where the two hold equal rows. A family of the set that neither
    /// holds is a difference with no row under it.
    fn difference(listed: &Entry, printed: &Entry) -> Option<String> {
        let held = |entry: &Entry, family: &str| {
            let row = entry.rows.iter().find(|(name, _)| name == family);
            row.map(|(_, versions)| *versions)
        };
        let known = Family::ALL.map(|family| format!("{family:?}"));
        let further = listed.rows.iter().chain(&printed.rows);
        let differs = |family: &&String| held(listed, family) != held(printed, family);
        let family = (known.iter())
            .find(|family| differs(family) || held(listed, family).is_none())
            .or_else(|| further.map(|(name, _)| name).find(differs))?;
        let row = |side: &str, entry: &Entry| {
            let versions = held(entry, family)?;
            Some(format!("\n{side} {}", print::row(family, versions)))
        };
        let (listed, printed) = (row("listed", listed), row("printed", printed));
        let holder = match (&listed, &printed) {
            (Some(_), None) => "listed",
            (None, Some(_)) => "printed",
            (Some(_), Some(_)) => "both",
            (None, None) => "neither",
        };
        Some(format!(
            "differs family={family} held={holder}{}{}",
            listed.unwrap_or_default(),
            printed.unwrap_or_default()
        ))
    }

    fn compare(listed: &Path, printed: &Path) -> Verdict {
        let (listed, printed) = (entries(listed)?, entries(printed)?);
        Ok(Box::new(move |out| {
            if printed.is_empty() {
                out.write_all(b"absent: the printed file states no build\n")?;
                return Ok(1);
            }
            let mut status = 0;
            for build in &printed {
                let named = |entry: &&Entry| build.build.is_some() && entry.build == build.build;
                let same: Vec<&Entry> = listed.iter().filter(named).collect();
                // The verdict other than `equal`, where the build has one.
                let other = if same.is_empty() {
                    Some("absent".to_owned())
                } else {
                    same.iter().find_map(|entry| difference(entry, build))
                };
                status |= u8::from(other.is_some());
                let line = print::build_line(build.build.as_ref());
                writeln!(out, "{line} {}", other.as_deref().unwrap_or("equal"))?;
            }
            Ok(status)
        }))
    }

    fn compatible_both_ways(first: &Path, second: &Path) -> Verdict {
        let own = |path: &Path| {
            print::read(&file(path)?)
                .map_err(|refusal| format!("{path:?} is no build's whole set: {refusal:?}"))
        };
        let ((first_build, first), (second_build, second)) = (own(first)?, own(second)?);
        let mut report = format!(
            "first {}\nsecond {}\n",
            print::build_line(first_build.as_ref()),
            print::build_line(second_build.as_ref())
        );
        let mut status = 0;
        for (present, target, sets) in [
            ("first", "second", (&first, &second)),
            ("second", "first", (&second, &first)),
        ] {
            let result = match compatible(sets.0, sets.1) {
                Ok(()) => "compatible".to_owned(),
                Err(refusal) => {
                    status = 1;
                    format!("refused {refusal:?}")
                }
            };
            report.push_str(&format!("present={present} target={target} {result}\n"));
        }
        Ok(Box::new(move |out| {
            out.write_all(report.as_bytes())?;
            Ok(status)
        }))
    }

    /// Runs the word `args` name, the command line behind `formats`, and returns its exit status.
    pub(super) fn run(mut args: impl Iterator<Item = OsString>) -> ExitCode {
        // A write at the process's file size limit comes back as that write's error, so a report that cannot be
        // written there ends 2 and not by the limit's signal. Set ahead of every write.
        if kestrike::soak::limits_as_errors().is_err() {
            return ExitCode::from(2);
        }
        let word = args.next();
        let paths: Vec<OsString> = args.collect();
        let paths: Vec<&Path> = paths.iter().map(Path::new).collect();
        let verdict = match (word.as_deref().and_then(OsStr::to_str), paths.as_slice()) {
            (Some("listed"), [file]) => listed(file),
            (Some("compare"), [listed, printed]) => compare(listed, printed),
            (Some("compatible"), [first, second]) => compatible_both_ways(first, second),
            _ => Err(USAGE.to_owned()),
        };
        // The report goes out through a buffered writer over a duplicate of standard output, whose write returns
        // the error the process's own handle hides for a descriptor open for reading alone. The duplicate is
        // taken behind the read of every file, so a refused file is reported ahead of a stream that takes no
        // byte.
        let written = verdict.and_then(|report| {
            let reported = || {
                let out = io::stdout().as_fd().try_clone_to_owned()?;
                let mut out = BufWriter::new(File::from(out));
                let status = report(&mut out)?;
                out.flush()?;
                Ok(status)
            };
            reported().map_err(|error: io::Error| format!("writing the report: {error}"))
        });
        match written {
            Ok(status) => ExitCode::from(status),
            Err(sentence) => {
                // A diagnostic that cannot be written changes no exit status.
                let _ = writeln!(io::stderr(), "kestrike-inspect: formats: {sentence}");
                ExitCode::from(2)
            }
        }
    }
}

mod bind_words {
    use std::ffi::OsString;
    use std::io::{self, Write};
    use std::path::PathBuf;
    use std::process::ExitCode;
    use std::time::{Duration, Instant};

    use kestrike::bind::{
        Asked, Host, LEAST_RAN, Lost, SysfsKernel, bounded, pause, record_reads, series,
    };

    const STARTS: &str = "give bind-starts --ran <seconds> [--span <seconds>]";
    const RECORD: &str =
        "give bind-record --state-dir <dir> --volume <id> --address <pci> [--eni <id>]";

    fn refused(word: &str, sentence: &str) -> ExitCode {
        let _ = writeln!(io::stderr(), "kestrike-inspect: {word}: {sentence}");
        ExitCode::from(2)
    }

    fn options<const N: usize>(
        names: [&str; N],
        mut args: impl Iterator<Item = OsString>,
    ) -> Result<[Option<OsString>; N], String> {
        let mut values = [const { None }; N];
        while let Some(arg) = args.next() {
            let named = arg
                .to_str()
                .and_then(|name| names.iter().position(|each| *each == name));
            let Some(at) = named else {
                return Err(format!("unknown argument {}", arg.display()));
            };
            let name = names[at];
            let Some(value) = args.next() else {
                return Err(format!("{name} needs a value"));
            };
            if values[at].replace(value).is_some() {
                return Err(format!("{name} is given twice"));
            }
        }
        Ok(values)
    }

    fn text<'v>(name: &str, value: &'v OsString) -> Result<&'v str, String> {
        value.to_str().ok_or_else(|| format!("{name} needs UTF-8"))
    }

    fn digits(field: &str, most: usize) -> bool {
        (1..=most).contains(&field.len()) && field.bytes().all(|each| each.is_ascii_digit())
    }

    pub(super) fn seconds(text: &str) -> Option<Duration> {
        let (whole, part) = text.split_once('.').unwrap_or((text, "0"));
        if !digits(whole, 6) || !digits(part, 3) {
            return None;
        }
        let thousandths: u64 = format!("{part:0<3}").parse().ok()?;
        let millis = whole
            .parse::<u64>()
            .ok()?
            .checked_mul(1000)?
            .checked_add(thousandths)?;
        Some(Duration::from_millis(millis)).filter(|ran| *ran >= LEAST_RAN)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the word reads the host's clock and pauses on its own thread"
    )]
    pub(super) fn starts(args: impl Iterator<Item = OsString>) -> ExitCode {
        let refused = |sentence: String| refused("bind-starts", &sentence);
        let [ran, span] = match options(["--ran", "--span"], args) {
            Ok(values) => values,
            Err(message) => return refused(format!("{message}; {STARTS}")),
        };
        let Some(ran) = ran.as_ref().and_then(|ran| ran.to_str()).and_then(seconds) else {
            return refused(format!(
                "--ran needs seconds from {} with at most three decimals, as 44.1; {STARTS}",
                LEAST_RAN.as_secs()
            ));
        };
        let span = match span.as_ref().map(|span| {
            span.to_str()
                .filter(|span| digits(span, 4))
                .and_then(|span| span.parse::<u64>().ok())
                .filter(|span| *span > 0)
        }) {
            None => Duration::from_secs(20),
            Some(Some(span)) => Duration::from_secs(span),
            Some(None) => {
                return refused(format!(
                    "--span needs whole seconds from 1 to 9999; {STARTS}"
                ));
            }
        };
        let start = Instant::now();
        let found = match series(&Host::system(), span, || start.elapsed(), pause) {
            Ok(found) => found,
            Err(Lost::Unread) => {
                return refused(
                    "no count of entered tasks could be read from /proc/stat: no series".to_owned(),
                );
            }
            Err(Lost::Count(readings)) => {
                return refused(format!(
                    "the count of entered tasks was lost behind {readings} readings of /proc/stat: no series"
                ));
            }
            Err(Lost::Pause(error)) => {
                return refused(format!(
                    "the wait between two readings failed: {error}: no series"
                ));
            }
        };
        let mut out = io::stdout();
        match out
            .write_all(found.report(ran).as_bytes())
            .and_then(|()| out.flush())
        {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => refused(format!("writing the report: {error}")),
        }
    }

    pub(super) fn record(args: impl Iterator<Item = OsString>) -> ExitCode {
        let refused = |sentence: String| refused("bind-record", &sentence);
        let names = ["--state-dir", "--volume", "--address", "--eni"];
        let [dir, volume, address, eni] = match options(names, args) {
            Ok(values) => values,
            Err(message) => return refused(format!("{message}; {RECORD}")),
        };
        let (Some(dir), Some(volume), Some(address)) = (dir, volume, address) else {
            return refused(format!(
                "--state-dir, --volume and --address are required; {RECORD}"
            ));
        };
        let words = text("--volume", &volume).and_then(|volume| {
            let address = text("--address", &address)?;
            let eni = eni.as_ref().map(|eni| text("--eni", eni)).transpose()?;
            Ok((volume, address, eni))
        });
        let asked = words.and_then(|(volume, address, eni)| {
            Asked::new(PathBuf::from(dir), volume, address, eni).map_err(str::to_owned)
        });
        let asked = match asked {
            Ok(asked) => asked,
            Err(message) => return refused(format!("{message}; {RECORD}")),
        };
        let mut out = io::stdout();
        let read = record_reads(
            &Host::system(),
            &asked,
            |read| bounded(&SysfsKernel, read),
            &mut out,
        );
        match read {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => refused(format!("writing the report: {error}")),
        }
    }
}

const SCAN_USAGE: &str = "give --image <path> [--range <start>:<end>]
  the scan reads 4096-byte unit boundaries from the window's start rounded up to one; a candidate is a boundary that starts with the record magic
  a window that starts at 0 and holds the first 32768 bytes has its two root slots read
  exit 0: a record found, every record valid and, where the root slots are read, one whole
  exit 1: a record failed, no record found, or the root slots read and none whole
  exit 2: a usage, open, size, read or write error";

/// `refused` returns status 2 even when writing to stderr fails.
fn refused(sentence: std::fmt::Arguments<'_>) -> ExitCode {
    let _ = writeln!(io::stderr(), "kestrike-inspect: {sentence}");
    ExitCode::from(2)
}

fn usage(message: &str) -> ExitCode {
    refused(format_args!("{message}; {SCAN_USAGE}"))
}

fn main() -> ExitCode {
    let words: Vec<OsString> = std::env::args_os().skip(1).collect();
    if version::asked(&words) {
        return ExitCode::from(version::answer("kestrike-inspect", REVISION, &FORMATS));
    }
    let mut args = words.into_iter().peekable();
    // The command words, one arm each; a first argument that is none of them belongs to the image scan.
    match args.peek().and_then(|word| word.to_str()) {
        Some("bind-record") => {
            args.next();
            bind_words::record(args)
        }
        Some("bind-starts") => {
            args.next();
            bind_words::starts(args)
        }
        Some("clock-probe") => {
            args.next();
            clock_probe::run(args)
        }
        Some("clock-writer") => {
            args.next();
            clock_writer::run(args)
        }
        Some("build") => {
            args.next();
            match args.next() {
                None => ExitCode::from(kestrike::failover::rollout::print::word()),
                Some(_) => {
                    // The refusal's line goes out behind the file size limit's signal taken as a write's error and
                    // through the writer that does not panic, so a standard error that takes no byte changes no
                    // status.
                    if kestrike::soak::limits_as_errors().is_ok() {
                        kestrike::soak::complain("kestrike-inspect: build takes no argument");
                    }
                    ExitCode::from(2)
                }
            }
        }
        Some("formats") => {
            args.next();
            formats::run(args)
        }
        _ => scan(args),
    }
}

/// The image scan over `args`, the command line behind the program's name.
fn scan(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    // `limits_as_errors` makes writes at the process's file size limit return an error.
    if kestrike::soak::limits_as_errors().is_err() {
        return ExitCode::from(2);
    }
    let (mut image, mut range) = (None::<PathBuf>, None);
    while let Some(arg) = args.next() {
        let Some(name) = arg.to_str() else {
            return usage(&format!("unknown argument {}", arg.display()));
        };
        if !matches!(name, "--image" | "--range") {
            return usage(&format!("unknown argument {name}"));
        }
        let Some(value) = args.next() else {
            return usage(&format!("{name} needs a value"));
        };
        let text = || {
            value
                .to_str()
                .ok_or_else(|| usage(&format!("{name} needs UTF-8")))
        };
        let parsed = match name {
            "--image" => {
                image = Some(PathBuf::from(&value));
                Ok(())
            }
            "--range" => text().and_then(|text| {
                match text
                    .split_once(':')
                    .and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?)))
                {
                    Some(bounds) => {
                        range = Some(bounds);
                        Ok(())
                    }
                    None => Err(usage("--range needs <start>:<end> byte offsets")),
                }
            }),
            _ => unreachable!("the name check above admits only these two"),
        };
        if let Err(code) = parsed {
            return code;
        }
    }
    let Some(path) = image else {
        return usage("--image is required");
    };
    // `Debug` escapes the bytes a path holds that are not UTF-8, so the
    // message names the path exactly.
    let shown = format!("{path:?}");
    // `O_NONBLOCK` keeps a FIFO with no writer from blocking the open, so
    // the file-type check below refuses it. Reads of a regular file or a
    // block device are unaffected by the flag.
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) => return refused(format_args!("opening {shown}: {error}")),
    };
    match file.metadata().map(|meta| meta.file_type()) {
        Ok(kind) if kind.is_file() || kind.is_block_device() => {}
        Ok(_) => {
            return refused(format_args!(
                "sizing {shown}: not a regular file or block device"
            ));
        }
        Err(error) => return refused(format_args!("sizing {shown}: {error}")),
    }
    let len = match file.seek(SeekFrom::End(0)) {
        Ok(len) => len,
        Err(error) => return refused(format_args!("sizing {shown}: {error}")),
    };
    let (start, end) = range.unwrap_or((0, len));
    let window = match Window::new(start, end, len) {
        Ok(window) => window,
        Err(error) => {
            return usage(&format!(
                "the range needs start <= end <= the image length: {error:?}"
            ));
        }
    };
    let mut out = match io::stdout().as_fd().try_clone_to_owned() {
        Ok(out) => BufWriter::new(File::from(out)),
        Err(error) => return refused(format_args!("standard output: {error}")),
    };
    let mut output_failed = false;
    let mut emit =
        |line: &dyn Display| writeln!(out, "{line}").inspect_err(|_| output_failed = true);
    let result = emit(&format_args!("image {shown} ({len} bytes)"))
        .and_then(|()| inspect(&file, window, Crc32c::detect(), |f| emit(&f)))
        .and_then(|report| emit(&report).map(|()| report));
    let result = result.and_then(|report| {
        out.flush()
            .inspect_err(|_| output_failed = true)
            .map(|()| report)
    });
    match result {
        Ok(report) if report.whole() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            let step = if output_failed {
                "writing the report of"
            } else {
                "reading"
            };
            refused(format_args!("{step} {shown}: {error}"))
        }
    }
}

#[cfg(test)]
mod clock_probe_tests {
    //! The word's decisions, over words and readings the cases write out and a clock that only the cases move: the
    //! lines `report` prints with the exit status they stand for, how long `take` goes on reading, what `words`
    //! takes from a command line, the wait that `wait` builds from it, the word `time_ns` gives for a process's `ns`
    //! directory, and the report `reported` writes over two
    //! inputs that give nothing and over a fresh segment that the case writes behind the reader's construction.

    use std::cell::{Cell, RefCell};
    use std::ffi::OsString;
    use std::io::{self, Write};
    use std::path::Path;
    use std::time::Duration;

    use kestrike::storage::portable::{
        ClockWriter, DEFAULT_MARKER, DEFAULT_SEGMENT, MarkerRead, Reading, SegmentV2Inputs,
    };
    use kestrike::storage::{ClockScale, Trust, Untrusted};

    use crate::clock_probe::{
        Observed, PAUSE, Standing, Taken, TimeNs, Wait, reader, report, reported, take, time_ns,
        wait, words,
    };

    /// The link text the cases give a run whose time namespace they do not judge.
    const TIME_NS: &str = "time:[4026531834]";

    /// The width the cases give the word, in nanoseconds.
    const WIDTH: u64 = 1_000_000;
    const EARLIEST: u64 = 1_700_000_000_000_000_000;

    fn trusted(width: u64) -> Reading {
        Reading {
            earliest: EARLIEST,
            latest: EARLIEST + width,
            trust: Trust::Trusted,
        }
    }

    fn inputs(snapshot: bool, marker: MarkerRead) -> SegmentV2Inputs {
        SegmentV2Inputs {
            opened: true,
            snapshot,
            marker,
        }
    }

    /// `reading` beside the observations of two passing reads.
    fn passing(reading: Reading) -> Observed {
        Observed {
            reading,
            inputs: PASSING,
            writer: ClockWriter::Target,
            settled: false,
        }
    }

    /// One reading behind two passing reads, taken at the run's start.
    fn once(reading: Reading) -> Taken {
        once_over(PASSING, reading)
    }

    /// One reading with the observations `inputs`, taken at the run's start.
    fn once_over(inputs: SegmentV2Inputs, reading: Reading) -> Taken {
        Taken {
            observed: Observed {
                reading,
                inputs,
                writer: ClockWriter::Target,
                settled: false,
            },
            readings: 1,
            waited: Duration::ZERO,
            late: false,
        }
    }

    const PASSING: SegmentV2Inputs = SegmentV2Inputs {
        opened: true,
        snapshot: true,
        marker: MarkerRead::Equal,
    };

    /// A trusted reading exactly as wide as the given width, behind a snapshot and an equal marker, is the one report
    /// that ends 0, and its three lines are exact.
    #[test]
    fn a_trusted_reading_inside_the_width_behind_two_passing_reads_ends_0() {
        let (lines, status) = report(&once(trusted(WIDTH)), &numeric());
        assert_eq!(
            lines,
            "read=1 readable\nread=2 equal\nread=3 trust=trusted cause=none earliest=1700000000000000000 latest=1700000000001000000 width=inside readings=1 waited-ms=0\n"
        );
        assert_eq!(status, 0);
        // A narrower reading lies inside the width as well.
        let (lines, status) = report(&once(trusted(WIDTH - 1)), &numeric());
        assert!(lines.contains(" width=inside "), "{lines}");
        assert_eq!(status, 0);
    }

    /// A trusted reading one nanosecond wider than the given width ends 1 and prints its bounds as trusted. So does
    /// a trusted reading whose bounds stand out of order, which has no width to lie inside the given one.
    #[test]
    fn a_trusted_reading_wider_than_the_width_ends_1() {
        let (lines, status) = report(&once(trusted(WIDTH + 1)), &numeric());
        assert_eq!(
            lines,
            "read=1 readable\nread=2 equal\nread=3 trust=trusted cause=none earliest=1700000000000000000 latest=1700000000001000001 width=wider readings=1 waited-ms=0\n"
        );
        assert_eq!(status, 1);
        let inverted = Reading {
            earliest: EARLIEST + 1,
            latest: EARLIEST,
            trust: Trust::Trusted,
        };
        let (lines, status) = report(&once(inverted), &numeric());
        assert!(lines.contains(" width=wider "), "{lines}");
        assert_eq!(status, 1);
    }

    /// The reading an AArch64 reader gives behind a writer's update, `UnorderedWriter`, ends 1 beside two passing
    /// reads, under its variant name and with no width judged.
    #[test]
    fn an_unordered_writer_s_reading_ends_1_beside_two_passing_reads() {
        let reading = Reading::untrusted(Untrusted::UnorderedWriter);
        let (lines, status) = report(&once(reading), &numeric());
        assert_eq!(
            lines,
            "read=1 readable\nread=2 equal\nread=3 trust=untrusted cause=UnorderedWriter earliest=0 latest=0 width=unjudged readings=1 waited-ms=0\n"
        );
        assert_eq!(status, 1);
    }

    #[test]
    fn read_3_ends_in_the_reader_s_word_of_its_writer_on_a_host_that_rests_on_a_record() {
        use kestrike::storage::portable::RecordRefusal;
        let over = |reading: Reading, writer: ClockWriter| {
            let taken = Taken {
                observed: Observed {
                    reading,
                    inputs: PASSING,
                    writer,
                    settled: false,
                },
                readings: 1,
                waited: Duration::ZERO,
                late: false,
            };
            report(&taken, &numeric())
        };
        let unordered = Reading::untrusted(Untrusted::UnorderedWriter);
        let third = "read=1 readable\nread=2 equal\nread=3 trust=untrusted cause=UnorderedWriter earliest=0 latest=0 width=unjudged readings=1 waited-ms=0";
        for (writer, member) in [
            (ClockWriter::Target, ""),
            (ClockWriter::NoRecord, " writer=no-record"),
            (
                ClockWriter::RecordRefused(RecordRefusal::Boot),
                " writer=record-refused:boot",
            ),
            (ClockWriter::Unseen, " writer=unseen"),
            (ClockWriter::Unaudited, " writer=unaudited"),
            (ClockWriter::Gone, " writer=gone"),
        ] {
            assert_eq!(
                over(unordered, writer),
                (format!("{third}{member}\n"), 1),
                "{writer:?}"
            );
        }
        let (lines, status) = over(trusted(WIDTH), ClockWriter::Admitted);
        assert!(
            lines.ends_with(" width=inside readings=1 waited-ms=0 writer=admitted\n"),
            "{lines}"
        );
        assert_eq!(status, 0);
    }

    #[test]
    fn a_wait_ends_at_once_behind_a_reading_that_no_wait_changes() {
        let wait = waiting(Duration::from_millis(35));
        let run = |settled: bool| {
            let clock = Cell::new(Duration::ZERO);
            let pauses = Cell::new(0);
            let taken = take(
                &wait,
                || Observed {
                    reading: Reading::untrusted(Untrusted::UnorderedWriter),
                    inputs: PASSING,
                    writer: ClockWriter::Unaudited,
                    settled,
                },
                || clock.get(),
                |pause| {
                    pauses.set(pauses.get() + 1);
                    clock.set(clock.get() + pause);
                },
            );
            (taken.readings, pauses.get(), report(&taken, &wait).1)
        };
        assert_eq!(run(true), (1, 0, 1));
        assert_eq!(run(false), (5, 4, 1), "a reading a wait can change");
        let unbounded = Wait {
            bound: None,
            ..wait
        };
        let unbound = |reading: Reading, settled: bool| {
            let observed = Observed {
                settled,
                writer: ClockWriter::Unaudited,
                ..passing(reading)
            };
            let taken = Taken {
                observed,
                readings: 1,
                waited: Duration::ZERO,
                late: false,
            };
            report(&taken, &unbounded)
        };
        let unordered = Reading::untrusted(Untrusted::UnorderedWriter);
        let (lines, status) = unbound(unordered, false);
        assert!(
            lines.contains("\nread=3 blocked trust=untrusted cause=UnorderedWriter "),
            "{lines}"
        );
        assert_eq!(status, 1);
        let (lines, status) = unbound(unordered, true);
        assert!(
            lines.contains("\nread=3 trust=untrusted cause=UnorderedWriter "),
            "{lines}"
        );
        assert_eq!(status, 1);
        for settled in [false, true] {
            let (lines, status) = unbound(trusted(WIDTH), settled);
            assert!(
                lines.contains("\nread=3 blocked trust=trusted "),
                "settled {settled}: {lines}"
            );
            assert_eq!(status, 1, "settled {settled}");
        }
    }

    /// Reads 1 and 2 are judged by themselves: a trusted reading inside the width ends 1 where the segment gave no
    /// snapshot or the marker device gave no equal marker, and each answer prints its own word. The last row is an
    /// answer the reader never gives, an equal marker with no snapshot: it ends 1 by read 1 alone.
    #[test]
    fn a_failed_first_or_second_read_ends_1_whatever_the_reading() {
        for (snapshot, marker, first, second) in [
            (false, MarkerRead::Unjudged, "unreadable", "unjudged"),
            (false, MarkerRead::Unreadable, "unreadable", "unreadable"),
            (true, MarkerRead::Unreadable, "readable", "unreadable"),
            (true, MarkerRead::Mismatch, "readable", "mismatch"),
            (false, MarkerRead::Equal, "unreadable", "equal"),
        ] {
            let (lines, status) =
                report(&once_over(inputs(snapshot, marker), trusted(1)), &numeric());
            let expected = format!("read=1 {first}\nread=2 {second}\nread=3 trust=trusted ");
            assert!(lines.starts_with(&expected), "{lines}");
            assert_eq!(status, 1, "{lines}");
        }
    }

    /// The third line counts the readings and prints the time waited in whole milliseconds; the time of a run that
    /// ended past its bound is rounded up.
    #[test]
    fn the_report_prints_the_count_of_readings_and_the_whole_milliseconds_waited() {
        let taken = Taken {
            observed: passing(Reading::untrusted(Untrusted::NoWriterUpdate)),
            readings: 7,
            waited: Duration::from_micros(2_345_999),
            late: false,
        };
        let (lines, status) = report(&taken, &numeric());
        assert!(
            lines.ends_with(
                "read=3 trust=untrusted cause=NoWriterUpdate earliest=0 latest=0 width=unjudged readings=7 waited-ms=2345\n"
            ),
            "{lines}"
        );
        let late = Taken {
            waited: Duration::from_micros(2_345_001),
            late: true,
            ..taken
        };
        let (lines, _) = report(&late, &numeric());
        assert!(lines.ends_with(" readings=7 waited-ms=2346\n"), "{lines}");
        assert_eq!(status, 1);
    }

    /// Runs `take` over `script`, one reading a call with the last one repeated, each beside two passing reads, and
    /// a clock that only the pauses
    /// move. Returns what `take` returned and each pause it asked for.
    fn taken(wait: Wait, script: &[Reading]) -> (Taken, Vec<Duration>) {
        oversleeping(wait, script, Duration::ZERO)
    }

    /// [`taken`] with pauses that each last `late` longer than the time they are asked for.
    fn oversleeping(wait: Wait, script: &[Reading], late: Duration) -> (Taken, Vec<Duration>) {
        let clock = Cell::new(Duration::ZERO);
        let pauses = RefCell::new(Vec::new());
        let mut at = 0;
        let taken = take(
            &wait,
            || {
                let reading = script[at.min(script.len() - 1)];
                at += 1;
                passing(reading)
            },
            || clock.get(),
            |pause| {
                clock.set(clock.get() + pause + late);
                pauses.borrow_mut().push(pause);
            },
        );
        assert_eq!(taken.readings, at as u64, "each reading taken is counted");
        (taken, pauses.into_inner())
    }

    fn waiting(bound: Duration) -> Wait {
        Wait {
            ordered: true,
            opened: true,
            max_uncertainty_ns: WIDTH,
            bound: Some(bound),
        }
    }

    /// The wait of a numeric one-shot, a bound of zero, where a wait applies: the cases of `report` that judge
    /// no mode give it.
    fn numeric() -> Wait {
        waiting(Duration::ZERO)
    }

    /// Inside its bound a wait ends at the first trusted reading no wider than the width: an untrusted reading and a
    /// wider trusted one are each followed by one pause and another reading.
    #[test]
    fn a_wider_trusted_reading_does_not_end_the_wait_and_one_inside_the_width_does() {
        let script = [
            Reading::untrusted(Untrusted::NoWriterUpdate),
            trusted(WIDTH + 1),
            trusted(WIDTH),
            Reading::untrusted(Untrusted::Stale),
        ];
        let (taken, pauses) = taken(waiting(Duration::from_secs(1)), &script);
        assert_eq!(
            taken,
            Taken {
                observed: passing(trusted(WIDTH)),
                readings: 3,
                waited: 2 * PAUSE,
                late: false,
            }
        );
        assert_eq!(pauses, [PAUSE, PAUSE]);
    }

    /// A wait with no such reading ends with the reading taken at its bound, the last of the run's readings: the
    /// last pause is cut to the time left, and no reading follows the bound.
    #[test]
    fn a_wait_with_no_passing_reading_ends_with_the_reading_taken_at_its_bound() {
        let bound = 2 * PAUSE + PAUSE / 2;
        let floor = Reading::untrusted(Untrusted::NoWriterUpdate);
        let script = [floor, floor, floor, trusted(WIDTH + 1)];
        let (taken, pauses) = taken(waiting(bound), &script);
        assert_eq!(
            taken,
            Taken {
                observed: passing(script[3]),
                readings: 4,
                waited: bound,
                late: false,
            }
        );
        assert_eq!(pauses, [PAUSE, PAUSE, PAUSE / 2]);
    }

    /// Where the bound is above zero, no later reading starts past it and a reading that ends past it earns nothing, the
    /// first included; each such run is late. Behind a pause that ends past the bound the run takes no further
    /// reading and stands on the one before.
    /// A reading that itself outlasts the bound is counted, and the run stands on the reading before it, though it
    /// is trusted inside the width. A first reading is timed at its end, so the case's first reading moves the clock
    /// itself: one that ends past the bound, as behind a slow open, is the reading the run stands on, it is late,
    /// the report prints it with a waited time above the bound, and ends 1; one that ends at the bound itself ended
    /// inside the wait and ends 0. At a bound of zero the first reading stands however late and ends 0.
    #[test]
    fn a_reading_that_ends_past_the_bound_is_no_verdict_inside_the_wait() {
        let floor = Reading::untrusted(Untrusted::NoWriterUpdate);
        let script = [floor, trusted(WIDTH)];
        let (overslept, pauses) = oversleeping(waiting(2 * PAUSE), &script, 3 * PAUSE);
        assert_eq!(
            overslept,
            Taken {
                observed: passing(floor),
                readings: 1,
                waited: 4 * PAUSE,
                late: true,
            }
        );
        assert_eq!(pauses, [PAUSE]);
        assert_eq!(report(&overslept, &numeric()).1, 1);
        let clock = Cell::new(Duration::ZERO);
        let mut reads = 0;
        let outlasted = take(
            &waiting(2 * PAUSE),
            || {
                reads += 1;
                if reads == 1 {
                    return passing(floor);
                }
                clock.set(clock.get() + 3 * PAUSE);
                passing(trusted(WIDTH))
            },
            || clock.get(),
            |pause| clock.set(clock.get() + pause),
        );
        assert_eq!(
            outlasted,
            Taken {
                observed: passing(floor),
                readings: 2,
                waited: 4 * PAUSE,
                late: true,
            }
        );
        assert_eq!(report(&outlasted, &numeric()).1, 1);
        let past = 2 * PAUSE + Duration::from_nanos(1);
        let first = |bound: Duration, ends: Duration| {
            let clock = Cell::new(Duration::ZERO);
            take(
                &waiting(bound),
                || {
                    clock.set(ends);
                    passing(trusted(WIDTH))
                },
                || clock.get(),
                |_| panic!("a first reading that stands is followed by no pause"),
            )
        };
        let late = first(2 * PAUSE, past);
        assert_eq!(
            late,
            Taken {
                observed: passing(trusted(WIDTH)),
                readings: 1,
                waited: past,
                late: true,
            }
        );
        let (lines, status) = report(&late, &numeric());
        assert!(
            lines.ends_with(" width=inside readings=1 waited-ms=21\n"),
            "{lines}"
        );
        assert_eq!(status, 1);
        let at = first(2 * PAUSE, 2 * PAUSE);
        assert_eq!(
            at,
            Taken {
                observed: passing(trusted(WIDTH)),
                readings: 1,
                waited: 2 * PAUSE,
                late: false,
            }
        );
        let (lines, status) = report(&at, &numeric());
        assert!(
            lines.ends_with(" width=inside readings=1 waited-ms=20\n"),
            "{lines}"
        );
        assert_eq!(status, 0);
        let alone = first(Duration::ZERO, past);
        assert!(!alone.late);
        assert_eq!(report(&alone, &numeric()).1, 0);
    }

    /// A late run reports the observations of the reading it stands on. The first reading sees no snapshot, so
    /// reads 1 and 2 give `unreadable` and `unjudged` beside its cause. The retry installs a snapshot with an equal
    /// marker and a trusted reading inside the width, and ends past the bound: `take` counts it and drops it with
    /// its two observations. The three lines are the first attempt's, the count and the time are the whole run's,
    /// and the run ends 1. A report that read the inputs once behind the last reading would print the retry's
    /// `readable` and `equal` above the first attempt's cause.
    #[test]
    fn a_late_run_reports_the_observations_of_the_reading_it_stands_on() {
        let first = Observed {
            reading: Reading::untrusted(Untrusted::NoSnapshot),
            inputs: inputs(false, MarkerRead::Unjudged),
            writer: ClockWriter::Target,
            settled: false,
        };
        let retry = passing(trusted(WIDTH));
        let clock = Cell::new(Duration::ZERO);
        let mut reads = 0;
        let taken = take(
            &waiting(2 * PAUSE),
            || {
                reads += 1;
                if reads == 1 {
                    return first;
                }
                clock.set(clock.get() + 3 * PAUSE);
                retry
            },
            || clock.get(),
            |pause| clock.set(clock.get() + pause),
        );
        assert_eq!(
            taken,
            Taken {
                observed: first,
                readings: 2,
                waited: 4 * PAUSE,
                late: true,
            }
        );
        let (lines, status) = report(&taken, &numeric());
        assert_eq!(
            lines,
            "read=1 unreadable\nread=2 unjudged\nread=3 trust=untrusted cause=NoSnapshot earliest=0 latest=0 width=unjudged readings=2 waited-ms=40\n"
        );
        assert_eq!(status, 1);
        // Inside the bound the same retry stands with its own observations, and the run ends 0.
        let mut reads = 0;
        let kept = take(
            &waiting(2 * PAUSE),
            || {
                reads += 1;
                if reads == 1 { first } else { retry }
            },
            || Duration::ZERO,
            |_| {},
        );
        let (lines, status) = report(&kept, &numeric());
        assert!(
            lines.starts_with("read=1 readable\nread=2 equal\nread=3 trust=trusted "),
            "{lines}"
        );
        assert_eq!((kept.readings, status), (2, 0));
    }

    /// No wait applies on a target whose reader trusts no reading, or where an input did not open: one reading is
    /// taken and no pause, however long the bound, and a passing reading that would follow is never read.
    #[test]
    fn one_reading_is_taken_where_no_wait_applies() {
        let script = [Reading::untrusted(Untrusted::Missing), trusted(WIDTH)];
        for (ordered, opened) in [(false, true), (true, false), (false, false)] {
            let wait = Wait {
                ordered,
                opened,
                ..waiting(Duration::from_secs(3_600))
            };
            let (taken, pauses) = taken(wait, &script);
            assert_eq!(taken, once(script[0]), "ordered {ordered}, opened {opened}");
            assert_eq!(pauses, [], "ordered {ordered}, opened {opened}");
        }
    }

    /// A bound of zero takes one reading where a wait applies as well.
    #[test]
    fn a_bound_of_zero_takes_one_reading() {
        let script = [
            Reading::untrusted(Untrusted::NoWriterUpdate),
            trusted(WIDTH),
        ];
        let (taken, pauses) = taken(waiting(Duration::ZERO), &script);
        assert_eq!(taken, once(script[0]));
        assert_eq!(pauses, []);
    }

    /// With no path the word takes the reader's two default paths, the paths the command for an owner host leaves
    /// out; a path it is given is taken as given; each scale's word names its scale; each count is the word's own;
    /// and the run's wait is built from those words.
    #[test]
    fn the_words_take_the_reader_s_default_paths_and_each_scale_by_its_word() {
        let parsed = |more: &[&str], scale: &str| {
            let settings = [
                "--read-attempts",
                "4",
                "--bracket-limit-ns",
                "5",
                "--max-uncertainty-ns",
                "6",
                "--wait-ms",
                "7",
                "--scale",
                scale,
            ];
            let args = more.iter().chain(&settings).map(OsString::from);
            words(args).unwrap_or_else(|refusal| panic!("{refusal}"))
        };
        let defaults = parsed(&[], "utc-stepped");
        assert_eq!(defaults.segment, Path::new(DEFAULT_SEGMENT));
        assert_eq!(defaults.marker, Path::new(DEFAULT_MARKER));
        assert_eq!(defaults.scale, ("utc-stepped", ClockScale::UtcStepped));
        assert_eq!(
            (
                defaults.read_attempts,
                defaults.bracket_limit_ns,
                defaults.max_uncertainty_ns,
                defaults.wait_ms
            ),
            (4, 5, 6, Some(7))
        );
        let given = parsed(&["--marker", "/b", "--segment", "/a"], "utc-smeared");
        assert_eq!(given.segment, Path::new("/a"));
        assert_eq!(given.marker, Path::new("/b"));
        assert_eq!(given.scale, ("utc-smeared", ClockScale::UtcSmeared));
        for (arch, ordered) in [("x86_64", true), ("aarch64", true), ("riscv64", false)] {
            for opened in [true, false] {
                assert_eq!(
                    wait(&defaults, opened, arch),
                    Wait {
                        ordered,
                        opened,
                        max_uncertainty_ns: 6,
                        bound: Some(Duration::from_millis(7)),
                    }
                );
            }
        }
    }

    /// A report's bytes, which a case reads while the run that writes them is under way.
    struct Shared<'a>(&'a RefCell<Vec<u8>>);

    impl Write for Shared<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// A run over two inputs that opened and give nothing waits to its bound on x86-64 and takes one reading on
    /// AArch64; over an input that did not open it takes one reading on x86-64 as well. `/dev/null` opens and gives
    /// no byte, so every reading is `Missing`, and no path under it opens; the clock is the case's own and only the
    /// pauses move it. The report holds the first line with the paths, the target's name and the inputs that opened, each read as the
    /// reader gave it, and the count of readings behind the pauses the run asked for. The first line is written
    /// ahead of the first reading and the three reads behind the last: at each sample of the run's clock, the first
    /// of which follows the first reading, the report holds the first line alone.
    #[test]
    fn a_run_over_two_opened_inputs_waits_to_its_bound_on_x86_64_and_aarch64() {
        let (waited, counts): (&[Duration], &str) = if host_settles() {
            (&[], "readings=1 waited-ms=0")
        } else {
            (&[PAUSE, PAUSE, PAUSE / 2], "readings=4 waited-ms=25")
        };
        for (arch, marker, opened, expected, counts) in [
            ("x86_64", "/dev/null", "both-opened", waited, counts),
            ("aarch64", "/dev/null", "both-opened", waited, counts),
            (
                "riscv64",
                "/dev/null",
                "both-opened",
                &[][..],
                "readings=1 waited-ms=0",
            ),
            (
                "x86_64",
                "/dev/null/absent",
                "marker-unopened",
                &[][..],
                "readings=1 waited-ms=0",
            ),
        ] {
            let settings = format!(
                "--segment /dev/null --marker {marker} --scale utc-smeared --read-attempts 4 --bracket-limit-ns 1000000 --max-uncertainty-ns 6 --wait-ms 25"
            );
            let words = words(settings.split(' ').map(OsString::from))
                .unwrap_or_else(|refusal| panic!("{refusal}"));
            let (reader, inputs) = reader(&words).unwrap_or_else(|refusal| panic!("{refusal}"));
            let clock = Cell::new(Duration::ZERO);
            let pauses = RefCell::new(Vec::new());
            let out = RefCell::new(Vec::new());
            let held = RefCell::new(Vec::new());
            let status = reported(
                &words,
                reader,
                &Standing {
                    arch,
                    time_ns: &TimeNs::Link(TIME_NS.into()),
                    inputs,
                },
                &mut Shared(&out),
                || {
                    held.borrow_mut().push(out.borrow().clone());
                    clock.get()
                },
                |pause| {
                    clock.set(clock.get() + pause);
                    pauses.borrow_mut().push(pause);
                },
            )
            .unwrap();
            assert_eq!(status, 1, "{arch} {marker}");
            assert_eq!(pauses.into_inner(), expected, "{arch} {marker}");
            let first = format!(
                "clock-probe segment=\"/dev/null\" marker=\"{marker}\" scale=utc-smeared read-attempts=4 bracket-limit-ns=1000000 max-uncertainty-ns=6 wait-ms=25 arch={arch} time-ns=\"{TIME_NS}\" inputs={opened}\n"
            );
            let held = held.into_inner();
            assert!(
                !held.is_empty() && held.iter().all(|report| *report == first.as_bytes()),
                "{arch} {marker}: the first line stands alone from the first reading to the last"
            );
            assert_eq!(
                writerless(&String::from_utf8(out.into_inner()).unwrap()),
                format!(
                    "{first}read=1 unreadable\nread=2 unreadable\nread=3 trust=untrusted cause=Missing earliest=0 latest=0 width=unjudged {counts}\n"
                )
            );
        }
    }

    fn host_settles() -> bool {
        cfg!(target_arch = "aarch64") && kestrike::storage::portable::AUDITED_WRITERS.is_empty()
    }

    /// The host architecture determines the expected `writer` suffix even when a test supplies a different `Standing.arch`. AArch64 hosts require the suffix; `writerless` strips it before comparison.
    fn writerless(report: &str) -> String {
        let body = report
            .strip_suffix('\n')
            .expect("a report ends in a line feed");
        let cut = body
            .rfind(" writer=")
            .filter(|at| !body[*at + 1..].contains([' ', '\n']));
        assert_eq!(cut.is_some(), cfg!(target_arch = "aarch64"), "{report}");
        format!("{}\n", &body[..cut.unwrap_or(body.len())])
    }

    /// The first line of a run that is given `time_ns`, over two inputs that give nothing, on a target where the run
    /// takes one reading.
    fn first_line(time_ns: &TimeNs) -> String {
        let settings = "--segment /dev/null --marker /dev/null --scale utc-smeared --read-attempts 1 --bracket-limit-ns 1000000 --max-uncertainty-ns 6 --wait-ms 0";
        let words = words(settings.split(' ').map(OsString::from))
            .unwrap_or_else(|refusal| panic!("{refusal}"));
        let (reader, inputs) = reader(&words).unwrap_or_else(|refusal| panic!("{refusal}"));
        let mut out = Vec::new();
        reported(
            &words,
            reader,
            &Standing {
                arch: "aarch64",
                time_ns,
                inputs,
            },
            &mut out,
            || Duration::ZERO,
            |_| panic!("one reading is followed by no pause"),
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        out.lines().next().unwrap().to_owned()
    }

    /// The first line's last word names the time namespace of the process whose `ns` directory the word is given.
    /// Read on this process's own directory, it is the text of the link `/proc/self/ns/time` in quotes, as
    /// `readlink` gives it here, where the kernel keeps one. Read on a directory that lists links and no entry
    /// `time`, here the
    /// process's directory of open files, it is `absent`, and read where the entry is reached through no directory,
    /// here under a device, it is `unreadable`. A link's text prints in quotes with the bytes that are not UTF-8
    /// escaped, so a link whose text is the word `absent` is not read as the bare word.
    #[test]
    fn the_first_line_names_the_time_namespace_by_its_link_or_as_absent_or_unreadable() {
        use std::os::unix::ffi::OsStrExt;

        let own = Path::new("/proc/self/ns");
        let read = time_ns(own);
        match std::fs::read_link(own.join("time")) {
            Ok(text) => {
                let line = first_line(&read);
                let word = format!(
                    " wait-ms=0 arch=aarch64 time-ns={:?} inputs=both-opened",
                    text.as_os_str()
                );
                assert!(line.ends_with(&word), "{line}");
                assert_eq!(read, TimeNs::Link(text.into_os_string()));
            }
            Err(error) => assert!(!matches!(read, TimeNs::Link(_)), "no link is read: {error}"),
        }
        assert_eq!(time_ns(Path::new("/proc/self/fd")), TimeNs::Absent);
        assert_eq!(time_ns(Path::new("/dev/null")), TimeNs::Unreadable);
        let bytes = std::ffi::OsStr::from_bytes(b"time:[\xff]");
        for (word, printed) in [
            (TimeNs::Link(TIME_NS.into()), "\"time:[4026531834]\""),
            (TimeNs::Link(bytes.into()), "\"time:[\\xFF]\""),
            (TimeNs::Link("absent".into()), "\"absent\""),
            (TimeNs::Absent, "absent"),
            (TimeNs::Unreadable, "unreadable"),
        ] {
            let line = first_line(&word);
            assert!(
                line.ends_with(&format!(
                    " wait-ms=0 arch=aarch64 time-ns={printed} inputs=both-opened"
                )),
                "{word:?}: {line}"
            );
        }
    }

    /// A missing entry `time` reads `absent` only on evidence: where the directory lists another namespace entry,
    /// which is a link, as the process's directory of open files lists links and no entry `time`. A directory that
    /// is missing and one that lists entries of which none is a link, here the kernel's settings under
    /// `/proc/sys/kernel`, each read `unreadable`, as a masked or partial `/proc` gives them, so the word counts
    /// no such directory as a kernel with one time namespace. The premises show that the entry `time` is missing
    /// in each, and that the second directory lists entries.
    #[test]
    fn a_missing_time_entry_reads_absent_only_where_the_directory_lists_another_namespace_entry() {
        assert_eq!(time_ns(Path::new("/proc/self/fd")), TimeNs::Absent);
        for ns in ["/proc/self/ns/missing", "/proc/sys/kernel"].map(Path::new) {
            let missing = std::fs::read_link(ns.join("time")).unwrap_err();
            assert_eq!(
                missing.kind(),
                io::ErrorKind::NotFound,
                "premise: {}",
                ns.display()
            );
            assert_eq!(time_ns(ns), TimeNs::Unreadable, "{}", ns.display());
        }
        let mut listed = std::fs::read_dir("/proc/sys/kernel").unwrap();
        assert!(
            listed.next().is_some(),
            "premise: the directory lists entries"
        );
    }

    /// The run for a change that supplied no bound takes one reading and never a second. Where a wait applies, on
    /// an ordered target with both inputs open, its third line reads blocked and the run ends 1 whatever the
    /// sample shows: a fresh trusted reading inside the width behind two passing reads, an untrusted one, and a
    /// trusted one behind a marker that differs. Reads 1 and 2 print as observed, and the members behind the word
    /// `blocked` are the sample's. The numeric one-shot is the control: at a bound of zero the same fresh reading
    /// prints with no such word and ends 0. Where no wait applies, with an input unopened or on a target whose
    /// reader trusts no reading, a run with no bound prints read 3 as failed with its cause and not as blocked.
    #[test]
    fn a_run_with_no_wait_bound_reads_read_3_blocked_where_a_wait_applies() {
        let no_bound = |ordered: bool, opened: bool| Wait {
            ordered,
            opened,
            max_uncertainty_ns: WIDTH,
            bound: None,
        };
        let fresh = trusted(WIDTH);
        let floor = Reading::untrusted(Untrusted::NoWriterUpdate);
        for first in [fresh, floor] {
            let (taken, pauses) = taken(no_bound(true, true), &[first, fresh]);
            assert_eq!(taken, once(first));
            assert_eq!(pauses, []);
        }
        let (lines, status) = report(&once(fresh), &no_bound(true, true));
        assert_eq!(
            lines,
            "read=1 readable\nread=2 equal\nread=3 blocked trust=trusted cause=none earliest=1700000000000000000 latest=1700000000001000000 width=inside readings=1 waited-ms=0\n"
        );
        assert_eq!(status, 1);
        let (lines, status) = report(&once(floor), &no_bound(true, true));
        assert!(
            lines.ends_with(
                "read=3 blocked trust=untrusted cause=NoWriterUpdate earliest=0 latest=0 width=unjudged readings=1 waited-ms=0\n"
            ),
            "{lines}"
        );
        assert_eq!(status, 1);
        let differs = once_over(inputs(true, MarkerRead::Mismatch), fresh);
        let (lines, status) = report(&differs, &no_bound(true, true));
        assert!(
            lines.starts_with("read=1 readable\nread=2 mismatch\nread=3 blocked trust=trusted "),
            "{lines}"
        );
        assert_eq!(status, 1);
        let (lines, status) = report(&once(fresh), &numeric());
        assert_eq!(
            lines,
            "read=1 readable\nread=2 equal\nread=3 trust=trusted cause=none earliest=1700000000000000000 latest=1700000000001000000 width=inside readings=1 waited-ms=0\n"
        );
        assert_eq!(status, 0);
        let missing = once_over(
            inputs(false, MarkerRead::Unreadable),
            Reading::untrusted(Untrusted::Missing),
        );
        for (ordered, opened) in [(false, true), (true, false), (false, false)] {
            let (lines, status) = report(&missing, &no_bound(ordered, opened));
            assert_eq!(
                lines,
                "read=1 unreadable\nread=2 unreadable\nread=3 trust=untrusted cause=Missing earliest=0 latest=0 width=unjudged readings=1 waited-ms=0\n",
                "ordered {ordered}, opened {opened}"
            );
            assert_eq!(status, 1);
        }
    }

    /// `--no-wait-bound` is a word of its own with no value: alone it gives a run with no bound, whose wait holds
    /// none, while `--wait-ms 0` stays a bound of zero. Beside `--wait-ms`, in either order, the command line is
    /// refused, and so is one with neither word and one that gives the word twice. A text behind the word is the
    /// next argument and no value of it.
    #[test]
    fn the_words_refuse_no_wait_bound_beside_wait_ms() {
        let parsed = |more: &[&str]| {
            let settings = [
                "--scale",
                "utc-smeared",
                "--read-attempts",
                "4",
                "--bracket-limit-ns",
                "5",
                "--max-uncertainty-ns",
                "6",
            ];
            words(settings.iter().chain(more).map(OsString::from))
        };
        let taken = |more: &[&str]| parsed(more).unwrap_or_else(|refusal| panic!("{refusal}"));
        let no_bound = taken(&["--no-wait-bound"]);
        assert_eq!(no_bound.wait_ms, None);
        assert_eq!(wait(&no_bound, true, "x86_64").bound, None);
        let zero = taken(&["--wait-ms", "0"]);
        assert_eq!(zero.wait_ms, Some(0));
        assert_eq!(wait(&zero, true, "x86_64").bound, Some(Duration::ZERO));
        let together = "--wait-ms and --no-wait-bound are given together";
        for (more, sentence) in [
            (&["--wait-ms", "0", "--no-wait-bound"][..], together),
            (&["--no-wait-bound", "--wait-ms", "7"][..], together),
            (&[][..], "--wait-ms or --no-wait-bound is required"),
            (
                &["--no-wait-bound", "--no-wait-bound"][..],
                "--no-wait-bound is given twice",
            ),
            (&["--no-wait-bound", "0"][..], "unknown argument 0"),
        ] {
            assert_eq!(parsed(more).err().as_deref(), Some(sentence), "{more:?}");
        }
    }

    /// Two inputs that opened and gave nothing and two that did not open print the same three reads under a bound,
    /// and differ in the first line's word `inputs`, which names each input that did not open. In a run with no
    /// bound on x86-64 the pair that opened reads read 3 blocked, and a pair with an input unopened reads it
    /// failed with its cause, as every pair does on AArch64 and under a bound of zero. `/dev/null` opens and gives
    /// no byte, and no path under it opens.
    #[test]
    fn two_empty_inputs_and_two_absent_inputs_print_different_first_lines() {
        let absent = "/dev/null/absent";
        let third = "trust=untrusted cause=Missing earliest=0 latest=0 width=unjudged readings=1 waited-ms=0\n";
        for (segment, marker, opened) in [
            ("/dev/null", "/dev/null", "both-opened"),
            (absent, "/dev/null", "segment-unopened"),
            ("/dev/null", absent, "marker-unopened"),
            (absent, absent, "both-unopened"),
        ] {
            for (arch, mode, bound) in [
                ("x86_64", "--no-wait-bound", "no-wait-bound"),
                ("aarch64", "--no-wait-bound", "no-wait-bound"),
                ("x86_64", "--wait-ms 0", "wait-ms=0"),
            ] {
                let settings = format!(
                    "--segment {segment} --marker {marker} --scale utc-smeared --read-attempts 1 --bracket-limit-ns 1000000 --max-uncertainty-ns 6 {mode}"
                );
                let words = words(settings.split(' ').map(OsString::from))
                    .unwrap_or_else(|refusal| panic!("{refusal}"));
                let (reader, inputs) = reader(&words).unwrap_or_else(|refusal| panic!("{refusal}"));
                let mut out = Vec::new();
                let status = reported(
                    &words,
                    reader,
                    &Standing {
                        arch,
                        time_ns: &TimeNs::Link(TIME_NS.into()),
                        inputs,
                    },
                    &mut out,
                    || Duration::ZERO,
                    |_| panic!("one reading is followed by no pause"),
                )
                .unwrap();
                let blocked =
                    bound == "no-wait-bound" && opened == "both-opened" && !host_settles();
                let verdict = if blocked { "blocked " } else { "" };
                assert_eq!(
                    writerless(&String::from_utf8(out).unwrap()),
                    format!(
                        "clock-probe segment=\"{segment}\" marker=\"{marker}\" scale=utc-smeared read-attempts=1 bracket-limit-ns=1000000 max-uncertainty-ns=6 {bound} arch={arch} time-ns=\"{TIME_NS}\" inputs={opened}\nread=1 unreadable\nread=2 unreadable\nread=3 {verdict}{third}"
                    ),
                    "{settings} on {arch}"
                );
                assert_eq!(status, 1, "{settings} on {arch}");
            }
        }
    }

    /// The monotonic clock's sample, in nanoseconds since its origin.
    #[allow(
        clippy::disallowed_methods,
        reason = "the case stamps a segment for the production reader, which compares it with the host's own monotonic clock: the use lies outside simulation"
    )]
    fn monotonic_ns() -> u64 {
        let mut sample = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `sample` is a valid `timespec`, which the call writes and nothing else reads meanwhile.
        let read = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut sample) };
        assert_eq!(read, 0, "the monotonic clock reads");
        u64::try_from(sample.tv_sec).unwrap() * 1_000_000_000
            + u64::try_from(sample.tv_nsec).unwrap()
    }

    /// The 80 bytes of a protocol v2 segment behind an update of the daemon at the monotonic instant `as_of`:
    /// generation 4, void an hour behind `as_of`, a bound of 500 µs, the marker `MARKER`, a drift rate of zero,
    /// the status synchronized and disruption support on. A trusted reading of it is twice the bound wide.
    fn fresh_segment(as_of: u64) -> Vec<u8> {
        let mut bytes = vec![0; 80];
        bytes[..8].copy_from_slice(&[0x4E, 0x5A, 0x4D, 0x41, 0x00, 0x02, 0x42, 0x43]);
        bytes[8..12].copy_from_slice(&80u32.to_le_bytes());
        bytes[12..14].copy_from_slice(&2u16.to_le_bytes());
        bytes[14..16].copy_from_slice(&4u16.to_le_bytes());
        let void_after = as_of + 3_600_000_000_000;
        for (at, instant) in [(16, as_of), (32, void_after)] {
            bytes[at..at + 8].copy_from_slice(&(instant / 1_000_000_000).to_le_bytes());
            bytes[at + 8..at + 16].copy_from_slice(&(instant % 1_000_000_000).to_le_bytes());
        }
        bytes[48..56].copy_from_slice(&BOUND.to_le_bytes());
        bytes[56..64].copy_from_slice(&MARKER.to_le_bytes());
        bytes[68..72].copy_from_slice(&1i32.to_le_bytes());
        bytes[72] = 1;
        bytes
    }

    /// The bound of the fresh segment's snapshot, in nanoseconds.
    const BOUND: u64 = 500_000;
    const MARKER: u64 = 0xD15C;

    /// A fresh segment with an equal marker, through the word's own report, in one thread and with no pause. The
    /// case constructs the reader over two files it owns and then writes the segment with an `as_of` sampled behind
    /// that construction, so the writer's update stands behind the reader's floor, and calls `reported` with a
    /// bound of zero and a clock that stands still. The bracket limit it gives the reader is an hour, wider than any
    /// pause of the host, so neither the bracket of the reader's construction nor that of its reading rests on how
    /// soon the case's thread runs again between two clock samples. On x86-64 the reading is trusted and twice the
    /// bound wide: with that width given the run ends 0 as inside, and with a width one nanosecond short it ends 1
    /// as wider. A third run is given no bound, by `--no-wait-bound`, beside the first as its numeric control: the
    /// same fresh reading inside the width prints behind the word `blocked`, and the run ends 1. On AArch64 the
    /// reader withholds trust by the writer's order, and each run ends 1 behind two passing reads, the run with no
    /// bound as failed with that cause and not as blocked.
    #[test]
    fn a_fresh_segment_with_an_equal_marker_ends_0_on_x86_64_and_1_by_the_writer_s_order_on_aarch64()
     {
        use std::os::fd::{AsRawFd, FromRawFd};

        let anonymous = |name: &std::ffi::CStr| {
            // SAFETY: `name` ends in a NUL byte, and the descriptor the call returns belongs to the file made of it alone.
            let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
            assert!(fd >= 0, "{}", io::Error::last_os_error());
            // SAFETY: `fd` is an open descriptor that nothing else owns.
            unsafe { std::fs::File::from_raw_fd(fd) }
        };
        let held = (anonymous(c"shm0"), anonymous(c"vmclock0"));
        let link = |file: &std::fs::File| {
            std::path::PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
        };
        let (segment, marker) = (link(&held.0), link(&held.1));
        let mut device = [0; 24];
        device[..4].copy_from_slice(&0x4B4C_4356u32.to_le_bytes());
        device[16..].copy_from_slice(&MARKER.to_le_bytes());
        std::fs::write(&marker, device).unwrap();
        std::fs::write(&segment, fresh_segment(0)).unwrap();
        // Neither file has a name in any directory, so no other account can lead a write by its path elsewhere.
        for path in [&segment, &marker] {
            let names = std::os::unix::fs::MetadataExt::nlink(&std::fs::metadata(path).unwrap());
            assert_eq!(names, 0, "{}", path.display());
        }
        let arch = std::env::consts::ARCH;
        for (width, inside, mode, bound) in [
            (2 * BOUND, true, "--wait-ms 0", "wait-ms=0"),
            (2 * BOUND - 1, false, "--wait-ms 0", "wait-ms=0"),
            (2 * BOUND, true, "--no-wait-bound", "no-wait-bound"),
        ] {
            let blocked = mode == "--no-wait-bound";
            let settings = format!(
                "--scale utc-smeared --read-attempts 3 --bracket-limit-ns 3600000000000 --max-uncertainty-ns {width} {mode}"
            );
            let paths = [
                "--segment".into(),
                segment.clone().into_os_string(),
                "--marker".into(),
                marker.clone().into_os_string(),
            ];
            let words = words(
                paths
                    .into_iter()
                    .chain(settings.split(' ').map(OsString::from)),
            )
            .unwrap_or_else(|refusal| panic!("{refusal}"));
            let (reader, inputs) = reader(&words).unwrap_or_else(|refusal| panic!("{refusal}"));
            std::fs::write(&segment, fresh_segment(monotonic_ns())).unwrap();
            let mut out = Vec::new();
            let status = reported(
                &words,
                reader,
                &Standing {
                    arch,
                    time_ns: &TimeNs::Link(TIME_NS.into()),
                    inputs,
                },
                &mut out,
                || Duration::ZERO,
                |_| panic!("one reading is followed by no pause"),
            )
            .unwrap();
            let out = String::from_utf8(out).unwrap();
            let lines: Vec<&str> = out.lines().collect();
            assert_eq!(lines.len(), 4, "{out}");
            assert_eq!(
                lines[0],
                format!(
                    "clock-probe segment={segment:?} marker={marker:?} scale=utc-smeared read-attempts=3 bracket-limit-ns=3600000000000 max-uncertainty-ns={width} {bound} arch={arch} time-ns=\"{TIME_NS}\" inputs=both-opened"
                )
            );
            assert_eq!(lines[1..3], ["read=1 readable", "read=2 equal"], "{out}");
            if cfg!(target_arch = "x86_64") {
                let judged = if inside { "inside" } else { "wider" };
                let verdict = if blocked { "blocked " } else { "" };
                assert!(
                    lines[3].starts_with(&format!(
                        "read=3 {verdict}trust=trusted cause=none earliest="
                    )),
                    "{out}"
                );
                assert!(
                    lines[3].ends_with(&format!(" width={judged} readings=1 waited-ms=0")),
                    "{out}"
                );
                assert_eq!(status, u8::from(!inside || blocked), "{out}");
            } else {
                let verdict = if blocked && !host_settles() {
                    "blocked "
                } else {
                    ""
                };
                assert_eq!(
                    writerless(&format!("{}\n", lines[3])),
                    format!(
                        "read=3 {verdict}trust=untrusted cause=UnorderedWriter earliest=0 latest=0 width=unjudged readings=1 waited-ms=0\n"
                    )
                );
                assert_eq!(status, 1);
            }
        }
    }
}
