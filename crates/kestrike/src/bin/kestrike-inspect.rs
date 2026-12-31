//! ```text
//! kestrike-inspect --image <path> [--range <start>:<end>] [--serial <serial> | --sha256 <digest>]
//! kestrike-inspect clock-probe [--segment <path>] [--marker <path>] --scale <utc-smeared|utc-stepped>
//!     --read-attempts <n> --bracket-limit-ns <n> --max-uncertainty-ns <n> <--wait-ms <n>|--no-wait-bound>
//! kestrike-inspect clock-writer --pid <n> [--segment <path>]
//! kestrike-inspect formats listed <file>
//! kestrike-inspect formats compare <listed file> <printed file>
//! kestrike-inspect formats built --record <file> [--laid <file>]... [--printed <file>]...
//! kestrike-inspect bind-record --state-dir <dir> --address <pci> --volume <id> [--eni <id>]
//! kestrike-inspect bind-record --state-dir <dir> --address <pci> --eni <id>
//! kestrike-inspect bind-starts --ran <seconds> [--span <seconds>]
//! kestrike-inspect format-set
//! kestrike-inspect format-compare --present <file> --target <file> [--command start|rollback]
//! kestrike-inspect owners [--locks <dir>]
//! kestrike-inspect plan --volume-bytes <n> --keys-max <n> --object-bytes <n> [--engine-bytes <n>]
//!     [--kind <ebs|nvme|hdd>] [--volume-iops <n> --volume-bytes-per-sec <n>]
//! kestrike-inspect plan --config <file>
//! kestrike-inspect --version
//! ```
//!
//! `main` answers `--version` or `-V` anywhere among the arguments through `version::answer` and returns its
//! status. Otherwise the first argument selects the command. `clock-probe` makes the bounded-clock reader's three preflight
//! reads, as the `clock_probe` module states them. `bind-record` and `bind-starts` run `bind_words::record` and
//! `bind_words::starts`. `format-set` and `format-compare` run `format_words::set` and `format_words::compare`.
//! `plan` prints the start plan's figures for an owner's sizing values and its volume's two rates, or the bounds that
//! the plan of one configuration file asks of its volume, and exits 1 with the plan's refusal.
//! `owners` prints each running owner of the host's table of owner budgets with its bytes and its processor,
//! and each ended owner whose start's files stand.
//! `formats` reads files of the sets `format-set` prints, and a build record that holds such sets, as the
//! `formats` module states its three words.
//! The image scan is the default after the version check and first-argument command dispatch.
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
//! image length. Each option is given once: a second `--image` or `--range`
//! is refused. The usage behind a refused command line names the command
//! words a first argument selects.
//! Messages quote the path with its non-UTF-8 bytes escaped, so they name it
//! exactly. The image is only read.
//!
//! `--serial <serial>` and `--sha256 <digest>` state the image the caller expects. The scan exits 2 when
//! the opened image differs from the stated value, and when a file's length, modification time or change
//! time changes between its digest and the scan's end.
//!
//! The scan writes the image's line ahead of its first read of a unit; the
//! reads of a stated digest stand ahead of that line. It writes the
//! lines it holds at a reading of its clock that stands `LONGEST_HOLD` or
//! more behind the last write a reading called for, and takes a reading
//! where a read stands `CLOCK_STRIDE` past the last one, as `Hold` states:
//! a line is held for one hold and the time the reads take to the next
//! reading, and for as long as one read takes. A scan that is stopped has
//! so written what it found up to its last write. A read that fails, in
//! the digest's pass or in the scan's, ends the scan with exit status 2 and
//! a line that names the read's length and offset; the scan reads no
//! further unit and prints no closing line.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use kestrike::bind::Host;
use kestrike::failover::rollout::Family;
use kestrike::storage::{
    Crc32c, Image, Node, Opened, Report, Stated, Target, Window, Withheld, inspect, withheld,
};
use kestrike::version::{self, Access, Format};

const REVISION: Option<&str> = version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));

const FORMATS: [Format; 3] = [
    Format::Family(Family::RecordHeader, Access::Reads),
    Format::Family(Family::RecoveryBlock, Access::Reads),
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
    //! reading and prints reads 1 and 2 as that reading observed them. `--wait-ms 0` is a bound of zero, the numeric one-shot: one reading,
    //! which stands and can end 0.
    //!
    //! Where
    //! `--wait-ms` is above zero, a reading that ends past it is counted and is no verdict inside the wait, the first
    //! included: a run that stands on such a first reading prints it, with a waited time above `--wait-ms`, and its
    //! exit status is 1. Reads 1 and 2 are taken with each reading and are kept or dropped with it: the three lines
    //! of a report are of the one reading the run stands on, and the count of readings and the time waited are
    //! the whole run's. At `--wait-ms 0` the word takes one reading, which stands.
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
    //! line on standard output. The reader reads no pipe.

    use std::ffi::{OsStr, OsString};
    use std::fs::{File, OpenOptions};
    use std::io::{self, Write};
    use std::os::fd::AsRawFd;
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
    pub(super) fn set<T>(slot: &mut Option<T>, name: &str, value: T) -> Result<(), String> {
        match slot.replace(value) {
            None => Ok(()),
            Some(_) => Err(format!("{name} is given twice")),
        }
    }

    /// The decimal count `value` holds for the word `name`.
    fn count<T: FromStr + ToString>(name: &str, value: &OsStr) -> Result<T, String> {
        kestrike::bind::canonical_number(value.as_encoded_bytes())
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
        pub(super) ordered: bool,
        /// Whether the segment and the marker device both opened at the reader's construction.
        pub(super) opened: bool,
        pub(super) max_uncertainty_ns: u64,
        /// The time from the run's start at which the wait ends: no reading follows one taken at or behind it.
        /// None where the run was given no bound: it takes one reading, and where a wait would apply its report
        /// reads read 3 blocked.
        pub(super) bound: Option<Duration>,
    }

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
    /// `admitted` returns an error naming `named` when the opened descriptor's metadata identifies a FIFO. It
    /// admits a descriptor of every other kind and clears `O_NONBLOCK` on it.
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
        let mut out = match super::standard_output() {
            Ok(out) => out,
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
    use std::io::{self, Write};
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
        let written = super::standard_output().and_then(|mut out| {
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
    //! `kestrike-inspect formats`: three words over files of declared format sets, the text a program's word
    //! `format-set` writes, and for the third over a build record that holds such sets.
    //!
    //! ```text
    //! kestrike-inspect formats listed <file>
    //! kestrike-inspect formats compare <listed file> <printed file>
    //! kestrike-inspect formats built --record <file> [--laid <file>]... [--printed <file>]...
    //! ```
    //!
    //! A file of sets holds sets, none, one or several, each a form line, a digest line and the family rows
    //! under them, as `kestrike::failover::rollout::print` states the lines. The words read a file through
    //! that module's `entries`, which refuses three lines alone: one that is no line of an entry in its place,
    //! a row with a range that runs high to low, and a row that names a family a second time in its entry. So
    //! an entry that lacks a family of the set, or names one beyond it, is read and compared.
    //!
    //! - `listed` prints each entry of the file as a set, in the file's order.
    //! - `compare` takes each entry of the printed file in turn and prints one verdict behind its digest line:
    //!   `absent` where the listed file holds no entry of that digest; `equal` where every listed entry of that
    //!   digest holds the entry's rows; and otherwise `differs` with the first family in which the entry
    //!   differs from the first listed entry of that digest, in the file's order, that holds other rows, and
    //!   with the side that holds it, `listed`, `printed`, `both` or `neither`. Two entries hold equal rows
    //!   only family by family, in the read range and in the write range, over each family of the set in the
    //!   set's order and then each further family either entry names; a family that one side alone holds is a
    //!   difference, and so is a family of the set that neither holds, so two entries are equal only where each
    //!   holds every family of the set. Under a `differs` line stands the row each side holds of that family,
    //!   behind the side's name. A printed file that holds no entry gets the one line
    //!   `absent: the printed file states no build`.
    //! - `built` holds laid files and captured prints to a build record, as the module `built` states it.
    //!
    //! `equal` holds the rows of two entries of one digest to each other and says nothing more: it shows
    //! neither that the listed file is a release's whole list nor where either file came from. Whether two
    //! builds' sets are compatible is the word `format-compare` of this program, over two files of one set
    //! each; these three words say nothing of it.
    //!
    //! Exit status: 0 where `listed` printed its file, where `compare` printed `equal` for each entry of a
    //! printed file that holds one or more, and where `built` read every output's laid file and every
    //! capture as `equal`; 1 for another verdict, the `unread` among them that `built` gives a laid file
    //! which is no regular file or which is not read whole; 2 for a refused command line, for a file of
    //! sets or a build record that is no regular file, that cannot be read as text of at most [`LIMIT`]
    //! bytes or that its reader refuses, and for a report that cannot be written, at the process's file
    //! size limit too, where no signal ends the run. Each word opens the files it is given for reading and
    //! writes to its two standard streams alone. A word reads its files whole and refuses them ahead of its
    //! first write. `listed` and `compare` then write each entry or verdict as they decide it, so they hold
    //! no report; `built` holds the lines of the record's outputs and of the laid files, which the record's
    //! bound and the command line bound, and writes each capture's verdict as it decides it. A report that
    //! cannot be written can end 2 behind the lines that were.

    use std::ffi::{OsStr, OsString};
    use std::fs::{File, OpenOptions};
    use std::io::{self, BufWriter, Read, Write};
    use std::os::fd::AsFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::Path;
    use std::process::ExitCode;

    use kestrike::failover::rollout::Family;
    use kestrike::failover::rollout::print::{self, Entry};
    use kestrike::failover::zone_loop::directory::MAX_HOSTS;
    use kestrike::version;

    const USAGE: &str = "give formats listed <file>, formats compare <listed file> <printed file> or formats built --record <file> [--laid <file>]... [--printed <file>]...";

    /// The most bytes of one file a word takes as text; it reads one byte more to tell a longer file. A release
    /// lists at most `MAX_HOSTS + 1` format sets, one for each host a directory lists and one for its target,
    /// and a set of the families holds under 2 KiB, so a file of a release's whole list stands within the
    /// bound: 8,390,656 bytes.
    const LIMIT: u64 = (MAX_HOSTS as u64 + 1) * 2048;

    /// What a word writes behind its files, which it has read and has not refused: it writes its report to the
    /// writer it is given, each entry or verdict as it decides it, and returns its exit status.
    type Report = Box<dyn FnOnce(&mut dyn Write) -> io::Result<u8>>;

    /// A word's report, or the sentence that refuses the run with status 2.
    type Verdict = Result<Report, String>;

    /// The file at `path`, opened for reading as a regular file. The open waits for no other process
    /// (`O_NONBLOCK`), so the open of a pipe with no writer returns at once, and a file that is no regular
    /// file is refused by the kind of the opened descriptor, ahead of a read: a read of a pipe would wait for
    /// a writer. The flag stays set, since a read of a regular file waits for no process with it or without
    /// it.
    fn opened(path: &Path) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("not a regular file"));
        }
        Ok(file)
    }

    /// The text of the file at `path`, a regular file that [`opened`] gives. `Debug` escapes the bytes a
    /// path holds that are not UTF-8, so a refusal names the path exactly.
    fn file(path: &Path) -> Result<String, String> {
        let mut text = String::new();
        let read = opened(path).and_then(|file| file.take(LIMIT + 1).read_to_string(&mut text));
        match read {
            Ok(_) if text.len() as u64 > LIMIT => Err(format!(
                "reading {path:?}: the file holds more than {LIMIT} bytes"
            )),
            Ok(_) => Ok(text),
            Err(error) => Err(format!("reading {path:?}: {error}")),
        }
    }

    /// The entries of the file of sets at `path`.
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
            Some(format!(
                "\n{side} {}",
                version::family_row(family, versions)
            ))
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

    /// Writes the verdict of each entry of `printed` against the entries of `listed`, as the word `compare`
    /// states its verdicts: one line behind the entry's digest line, with the rows of a difference under
    /// it, and for a list of no entry the one line that says so. Returns the digest of each entry that read
    /// `equal`, one for each such entry.
    fn verdicts(
        listed: &[Entry],
        printed: &[Entry],
        out: &mut dyn Write,
    ) -> io::Result<Vec<[u8; 32]>> {
        if printed.is_empty() {
            out.write_all(b"absent: the printed file states no build\n")?;
        }
        let mut equal = Vec::new();
        for build in printed {
            let named = |entry: &&Entry| entry.digest == build.digest;
            let same: Vec<&Entry> = listed.iter().filter(named).collect();
            // The verdict other than `equal`, where the build has one.
            let other = if same.is_empty() {
                Some("absent".to_owned())
            } else {
                same.iter().find_map(|entry| difference(entry, build))
            };
            if other.is_none() {
                equal.push(build.digest);
            }
            let line = build.digest_line();
            writeln!(out, "{line} {}", other.as_deref().unwrap_or("equal"))?;
        }
        Ok(equal)
    }

    fn compare(listed: &Path, printed: &Path) -> Verdict {
        let (listed, printed) = (entries(listed)?, entries(printed)?);
        Ok(Box::new(move |out| {
            let equal = verdicts(&listed, &printed, out)?;
            Ok(u8::from(printed.is_empty() || equal.len() != printed.len()))
        }))
    }

    mod built {
        //! `kestrike-inspect formats built`: holds laid files and captured prints to a build record, the
        //! file that the tool `build-record write` leaves of one build.
        //!
        //! RECORD-FORM: a record is these lines, in this order, as the tool's module `record` states them:
        //!
        //! ```text
        //! build-record=1
        //! source-revision=<the commit's full name>
        //! output=<name> executable-sha256=<digest> set-printed-by=<digest>
        //! output=kestrike-owner executable-sha256=<digest> set-printed-by=<digest> because=it-prints-none
        //! format-set=1
        //! executable-sha256=<digest>
        //! family=<name> reads=<low>-<high> writes=<low>-<high>
        //! ```
        //!
        //! The form holds two names, [`OWNER`] and [`INSPECTOR`], as the tool holds them: the line of the
        //! output named `kestrike-owner` ends in `because=it-prints-none` and names, as the file whose
        //! print is its set, the digest of the output named `kestrike-inspect`. The line of every other
        //! output states no `because=` and names the output's own digest twice.
        //!
        //! The word refuses a record whole, ahead of its first line, that is not of that form: a line that
        //! is no line of a record in its place; a revision that is not 40 or 64 lowercase hexadecimal
        //! digits; an output's name out of the names' order, and a name or a digest that two outputs share;
        //! an output that takes another file's set with no `because=`, or states one for its own; an
        //! output other than `kestrike-owner` that states a `because=`; a line of `kestrike-owner` that
        //! states none, or that names another digest than that of the output `kestrike-inspect`; a set
        //! with no row, a second set of one digest, and a set that is the print of no output, which is one
        //! whose digest is no output's own with that output naming it as its print; an output whose set
        //! the record does not hold; and a last line that no line feed ends. The sets are read by
        //! `print::entries`, with its three refusals.
        //!
        //! BOUND-BY-DIGEST: the word computes the SHA-256 of each laid file itself and calls the file
        //! `equal` only where that digest is the record's for the output whose name is the last name of the
        //! file's path. It matches no file by its digest alone and trusts no digest that a file states of
        //! itself. A capture is held to the record's set of the capture's digest, as `compare` holds a
        //! printed entry to a listed one.
        //!
        //! The lines, in this order: the record's own SHA-256 with its revision; each output's line of the
        //! record with its verdict, `equal`, `differs` with the digest computed, `unread`, each with the
        //! laid path, or `missing` where no laid file has that name; `unrecorded` for each laid file of no
        //! output's name, with its digest or `unread`; each capture's verdicts; and the counts, the outputs
        //! that read `equal` of all outputs and the record's sets that an equal capture states of all its
        //! sets. The owner's line says, as the record does, that its set is the print of another file. The
        //! word prints no set of a release's list and reads none, and no line holds a time.
        //!
        //! A pass holds the laid files to the record and says nothing of the record's source: the record
        //! carries no signature, and whoever can write it can write one for other files.

        use std::ffi::{OsStr, OsString};
        use std::io::{self, Read};
        use std::path::{Path, PathBuf};

        use kestrike::bind::escaped_path;
        use kestrike::failover::rollout::print::{self, Entry, RowRefusal};
        use kestrike::version;
        use sha2::{Digest, Sha256};

        use super::{USAGE, Verdict, entries, file, opened, verdicts};

        /// The name of the output that prints no set, whose line of a record alone takes another file's
        /// set: `OWNER` of the tool `build-record` (RECORD-FORM).
        pub(super) const OWNER: &str = "kestrike-owner";

        /// The name of the output whose print stands in a record for the owner's file: `INSPECTOR` of
        /// the tool `build-record` (RECORD-FORM).
        pub(super) const INSPECTOR: &str = "kestrike-inspect";

        /// One output line of a record.
        struct Output<'r> {
            /// The line as the record holds it.
            line: &'r str,
            name: &'r str,
            /// The digest of the output's file, as the line spells it.
            own: &'r str,
            /// The digest of the file whose print is the output's set.
            set: &'r str,
        }

        /// The 64 lowercase hexadecimal digits of `bytes`.
        fn hex(bytes: &[u8]) -> String {
            bytes.iter().map(|byte| format!("{byte:02x}")).collect()
        }

        /// The digest `field` spells, as the field: 64 lowercase hexadecimal digits.
        pub(super) fn spelled(field: &str) -> Option<&str> {
            let lower = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
            (field.len() == 64 && field.bytes().all(lower)).then_some(field)
        }

        /// Whether `name` is a name of a record's form: one or more ASCII letters, digits, `-`, `_` and `.`.
        pub(super) fn named(name: &str) -> bool {
            let of_the_form = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
            !name.is_empty() && name.bytes().all(of_the_form)
        }

        /// The output that `line` states and whether it states `because=it-prints-none`; none for a line
        /// that is no output line. A name is one that [`named`] takes.
        fn output(line: &str) -> Option<(Output<'_>, bool)> {
            let mut fields = line.strip_prefix("output=")?.split(' ');
            let name = fields.next()?;
            let own = spelled(fields.next()?.strip_prefix("executable-sha256=")?)?;
            let set = spelled(fields.next()?.strip_prefix("set-printed-by=")?)?;
            let because = match (fields.next(), fields.next()) {
                (None, _) => false,
                (Some("because=it-prints-none"), None) => true,
                _ => return None,
            };
            let stated = Output {
                line,
                name,
                own,
                set,
            };
            let formed = named(name) && !(because && own == set);
            formed.then_some((stated, because))
        }

        /// The revision, the outputs and the sets of the record `text` (RECORD-FORM).
        ///
        /// # Errors
        ///
        /// The sentence of the first fault of the record's form, with its line counted from 1. A last line
        /// that no line feed ends is that fault ahead of each line's own.
        fn record(text: &str) -> Result<(&str, Vec<Output<'_>>, Vec<Entry>), String> {
            let place =
                |line: usize| format!("line {line} is no line of a build record in its place");
            // The form ends each line by a line feed, and `print::entries` takes a last row that has
            // none, so the text is held to its last line feed here, ahead of the sets. A text of no
            // byte has no line: it is refused below as one that lacks its first.
            if !text.is_empty() && !text.ends_with('\n') {
                let last = text.lines().count();
                return Err(format!("line {last} is not ended by a line feed"));
            }
            let mut lines = text.split_terminator('\n');
            if lines.next() != Some("build-record=1") {
                return Err(place(1));
            }
            let revision = lines
                .next()
                .and_then(|line| line.strip_prefix("source-revision="));
            let revision = revision.ok_or_else(|| place(2))?;
            if !matches!(revision.len(), 40 | 64) || !version::is_revision(revision) {
                return Err(
                    "line 2 states no revision of 40 or 64 lowercase hexadecimal digits".to_owned(),
                );
            }
            let mut outputs: Vec<Output<'_>> = Vec::new();
            // The bytes of the lines ahead of the sets: the two head lines and each output line.
            let mut head = "build-record=1\nsource-revision=\n".len() + revision.len();
            for line in lines.take_while(|line| line.starts_with("output=")) {
                let number = outputs.len() + 3;
                let (stated, because) = output(line).ok_or_else(|| place(number))?;
                let last = outputs.last().map(|output| output.name);
                if last == Some(stated.name) {
                    return Err(format!(
                        "line {number} names an output that an earlier line names"
                    ));
                }
                if last.is_some_and(|last| last > stated.name) {
                    return Err(format!(
                        "line {number} names an output out of the order of the names"
                    ));
                }
                if outputs.iter().any(|output| output.own == stated.own) {
                    return Err(format!(
                        "line {number} states a digest that an earlier output holds"
                    ));
                }
                // The names stand in their order, so the inspector's line stands ahead of the owner's.
                let inspector = outputs.iter().find(|output| output.name == INSPECTOR);
                let fault = if !because && stated.own != stated.set {
                    Some("takes another file's set with no because=")
                } else if stated.name != OWNER {
                    because.then_some("states because= for an output other than kestrike-owner")
                } else if !because {
                    Some("gives kestrike-owner a set of its own print")
                } else if inspector.is_none_or(|inspector| inspector.own != stated.set) {
                    Some("takes the set of another file than kestrike-inspect")
                } else {
                    None
                };
                if let Some(fault) = fault {
                    return Err(format!("line {number} {fault}"));
                }
                head += line.len() + 1;
                outputs.push(stated);
            }
            if outputs.is_empty() {
                return Err(place(3));
            }
            let above = outputs.len() + 2;
            let sets =
                print::entries(text.get(head..).unwrap_or("")).map_err(
                    |refusal| match refusal {
                        RowRefusal::Line(line) => place(line + above),
                        RowRefusal::Range(line) => {
                            format!("line {} holds a range that runs high to low", line + above)
                        }
                        RowRefusal::Repeated(line) => format!(
                            "line {} names a family a second time in its set",
                            line + above
                        ),
                    },
                )?;
            let stated = |set: &Entry| hex(&set.digest);
            let mut opens = above + 1;
            for (at, set) in sets.iter().enumerate() {
                let digest = stated(set);
                let prints = |output: &Output<'_>| output.own == digest && output.set == digest;
                let fault = if set.rows.is_empty() {
                    Some("a set with no row")
                } else if sets[..at].iter().any(|held| held.digest == set.digest) {
                    Some("a second set of one digest")
                } else if !outputs.iter().any(prints) {
                    Some("a set that no output of the record prints")
                } else {
                    None
                };
                if let Some(fault) = fault {
                    return Err(format!("line {opens} opens {fault}"));
                }
                opens += set.rows.len() + 2;
            }
            for (at, output) in outputs.iter().enumerate() {
                if !sets.iter().any(|set| stated(set) == output.set) {
                    return Err(format!(
                        "line {} names a set that the record does not hold",
                        at + 3
                    ));
                }
            }
            Ok((revision, outputs, sets))
        }

        /// The files a command line names: the record, the laid files, no two of one last name and each
        /// with one, and the captures. None for a command line the word refuses.
        fn words(args: &[OsString]) -> Option<(PathBuf, Vec<PathBuf>, Vec<PathBuf>)> {
            let (mut record, mut laid, mut printed) = (None, Vec::<PathBuf>::new(), Vec::new());
            let mut args = args.iter();
            while let Some(option) = args.next() {
                let value = PathBuf::from(args.next()?);
                match option.to_str()? {
                    "--record" if record.is_none() => record = Some(value),
                    "--laid" => {
                        let name = value.file_name()?;
                        if laid.iter().any(|held| held.file_name() == Some(name)) {
                            return None;
                        }
                        laid.push(value);
                    }
                    "--printed" => printed.push(value),
                    _ => return None,
                }
            }
            Some((record?, laid, printed))
        }

        /// The SHA-256 of the regular file at `path`, as its 64 digits; none for a file that
        /// [`opened`] refuses or that is not read whole.
        fn digest(path: &Path) -> Option<String> {
            let mut file = opened(path).ok()?;
            let mut hash = Sha256::new();
            let mut buffer = vec![0; 1 << 16];
            loop {
                match file.read(&mut buffer) {
                    Ok(0) => return Some(hex(&hash.finalize())),
                    Ok(count) => hash.update(&buffer[..count]),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => return None,
                }
            }
        }

        /// The word's report for the command line `args` behind `built`.
        pub(super) fn built(args: &[OsString]) -> Verdict {
            let (path, laid, printed) = words(args).ok_or_else(|| USAGE.to_owned())?;
            let text = file(&path)?;
            let (revision, outputs, sets) =
                record(&text).map_err(|sentence| format!("{path:?}: {sentence}"))?;
            let captures: Vec<Vec<Entry>> = (printed.iter())
                .map(|path| entries(path))
                .collect::<Result<_, _>>()?;
            let mut lines = format!(
                "build-record-sha256={} source-revision={revision}\n",
                hex(&Sha256::digest(text.as_bytes()))
            );
            let named = |path: &&PathBuf, name: &str| path.file_name() == Some(OsStr::new(name));
            let mut equal = 0;
            for output in &outputs {
                let verdict = match laid.iter().find(|path| named(path, output.name)) {
                    None => "missing".to_owned(),
                    Some(path) => match digest(path) {
                        None => format!("unread path={}", escaped_path(path)),
                        Some(digest) if digest == output.own => {
                            equal += 1;
                            format!("equal path={}", escaped_path(path))
                        }
                        Some(digest) => {
                            format!("differs laid-sha256={digest} path={}", escaped_path(path))
                        }
                    },
                };
                lines.push_str(&format!("{} {verdict}\n", output.line));
            }
            let further = |path: &&PathBuf| !outputs.iter().any(|output| named(path, output.name));
            let mut whole = equal == outputs.len();
            for path in laid.iter().filter(further) {
                whole = false;
                let digest = digest(path).map_or_else(
                    || "unread".to_owned(),
                    |digest| format!("laid-sha256={digest}"),
                );
                lines.push_str(&format!(
                    "unrecorded {digest} path={}\n",
                    escaped_path(path)
                ));
            }
            let outputs = outputs.len();
            Ok(Box::new(move |out| {
                out.write_all(lines.as_bytes())?;
                let mut stated = Vec::new();
                for capture in &captures {
                    let read = verdicts(&sets, capture, out)?;
                    whole &= !capture.is_empty() && read.len() == capture.len();
                    stated.extend(read);
                }
                let printed = sets.iter().filter(|set| stated.contains(&set.digest));
                let printed = printed.count();
                writeln!(
                    out,
                    "laid={equal}/{outputs} printed={printed}/{}",
                    sets.len()
                )?;
                Ok(u8::from(!whole))
            }))
        }
    }

    /// Runs the word `args` name, the command line behind `formats`, and returns its exit status.
    pub(super) fn run(mut args: impl Iterator<Item = OsString>) -> ExitCode {
        // A write at the process's file size limit comes back as that write's error, so a report that cannot be
        // written there ends 2 and not by the limit's signal. Set ahead of every write.
        if kestrike::soak::limits_as_errors().is_err() {
            return ExitCode::from(2);
        }
        let word = args.next();
        let rest: Vec<OsString> = args.collect();
        let paths: Vec<&Path> = rest.iter().map(Path::new).collect();
        let verdict = match (word.as_deref().and_then(OsStr::to_str), paths.as_slice()) {
            (Some("listed"), [file]) => listed(file),
            (Some("compare"), [listed, printed]) => compare(listed, printed),
            (Some("built"), _) => built::built(&rest),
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

    #[cfg(test)]
    mod release {
        //! The reader of a release descriptor: the file that states one release of default builds, its id,
        //! its target and its whole list, one entry a digest with every ground for which the entry stands.
        //!
        //! DESCRIPTOR-FORM: a descriptor is these lines, in this order, each ended by a line feed:
        //!
        //! ```text
        //! release-descriptor=1
        //! id=<number> source=<source>
        //! target-sha256=<digest> source=<source>
        //! configuration-sha256=<digest> source=<source>
        //! policy=<number> source=<source>
        //! color-order=<color>,<color> source=<source>
        //! entries=<count>
        //! <the five sentences of SENTENCES, one a line>
        //! entry=<digest> output=<name> printer=<name> set-printed-by=<digest> source=<source> grounds=<count> rows=<count>
        //! ground=target source=<source>
        //! ground=reported host=<name> source=<source>
        //! ground=reported-stale host=<name> source=<source>
        //! ground=startable host=<name> source=<source>
        //! format-set=1
        //! executable-sha256=<digest>
        //! family=<name> reads=<low>-<high> writes=<low>-<high>
        //! end-release-descriptor=1
        //! ```
        //!
        //! A source is `<kind>:<digest>:<line>`: the kind of the record a value was taken from,
        //! `build-record`, `deployment-record` or `host-record`, the SHA-256 of that record's file and the
        //! line of it, counted from 1. The id and the three members behind the target each name a build
        //! record or a deployment record; the target and each entry name a build record; a ground of a host
        //! names a host record. Each of the three members behind the target may have no source: its line is
        //! then its key and ` source=none`, and it states no value. The id is below 2^64, the policy below
        //! 2^32 and a color below 2^16, and a color stands once in the order, which is the source's and is
        //! not sorted.
        //!
        //! An entry is its line, as many ground lines as the line counts, and its set: the form line, the
        //! digest line with the entry's digest and as many rows as the line counts, one or more. The
        //! descriptor holds as many entries as `entries=` counts. The first is the target's: its digest is
        //! the target's, its output is [`OWNER`], whose default build prints no set, so its rows are the
        //! print of the build's [`INSPECTOR`], which the line names with that file's digest, another than
        //! its own; and its first ground is the one `ground=target` of the file. Every other entry names its
        //! own output as its printer and its own digest as the print's, and the digests of those entries
        //! rise, so no digest has two entries. Behind an entry's `ground=target` its grounds stand in the
        //! order of their hosts' names, a host's report ahead of its `startable`, and no two of one host
        //! and one kind.
        //!
        //! WHOLE-BEFORE-PRINT: [`sets`] reads a descriptor through its counts, its trailer and its end and
        //! refuses a file that departs from the form in any line, so a file cut behind a whole entry gives
        //! no list, and neither does a loose file of sets, which opens with another line.

        use kestrike::failover::rollout::print::{self, RowRefusal};

        use super::built::{INSPECTOR, OWNER, named, spelled};

        /// The five sentences every descriptor carries behind its count of entries, each one line.
        const SENTENCES: [&str; 5] = [
            "The target runs no owner. The owner's declared format set is unread.",
            "The default file only refuses and reads and writes no sealed root.",
            "This descriptor was written from the build's record, for a deployment that serves no customer, by the people who took the step. No release pipeline and no controller wrote it.",
            "No gate took it and it shows nothing of a send.",
            "It is not the release a gate-opening change would roll out; step 11 is taken again whole, with its own comparison record, for that release.",
        ];

        /// The kinds of record that state a release's id and its three further members.
        const STATING: [&str; 2] = ["build-record", "deployment-record"];

        /// The lines of a text whose last line a line feed ends, taken in their order.
        struct Lines<'t> {
            text: &'t str,
            /// The byte at which the next line opens.
            at: usize,
            /// The number of the line taken last, counted from 1; 0 ahead of the first.
            number: usize,
        }

        impl<'t> Lines<'t> {
            /// The next line, without its line feed; none at the text's end.
            fn next(&mut self) -> Option<&'t str> {
                let rest = &self.text[self.at..];
                let line = &rest[..rest.find('\n')?];
                self.at += line.len() + 1;
                self.number += 1;
                Some(line)
            }

            /// The next line, which the form owes as `owed`.
            fn owed(&mut self, owed: &str) -> Result<&'t str, String> {
                let behind = self.number;
                self.next()
                    .ok_or_else(|| format!("the file ends behind line {behind}, ahead of {owed}"))
            }

            /// The refusal of the line taken last, which is no line of the form in its place.
            fn misplaced<T>(&self) -> Result<T, String> {
                let number = self.number;
                Err(format!(
                    "line {number} is no line of a release descriptor in its place"
                ))
            }
        }

        /// The number `field` spells: `0`, or digits that open with no `0`, within `T`.
        fn number<T: std::str::FromStr>(field: &str) -> Option<T> {
            let spelled = field == "0" || !field.starts_with('0');
            let digits = !field.is_empty() && field.bytes().all(|byte| byte.is_ascii_digit());
            (spelled && digits).then(|| field.parse().ok())?
        }

        /// Whether `field` is a source of one of `kinds`: the kind, a digest and a line from 1 up.
        fn source(field: &str, kinds: &[&str]) -> bool {
            let mut parts = field.splitn(3, ':');
            let kind = parts.next().is_some_and(|kind| kinds.contains(&kind));
            let digest = parts.next().and_then(spelled).is_some();
            let line = parts.next().and_then(number::<u64>);
            kind && digest && line.is_some_and(|line| line > 0)
        }

        /// The value of the member `key` on `line`, `key=<value> source=<source>` with a source of
        /// [`STATING`]; none for another line.
        fn member<'t>(line: &'t str, key: &str) -> Option<&'t str> {
            let stated = line.strip_prefix(key)?.strip_prefix('=')?;
            let (value, from) = stated.split_once(" source=")?;
            source(from, &STATING).then_some(value)
        }

        /// Whether `line` states the member `key` with a value that `valued` takes, or states that the
        /// member has no source.
        fn optional(line: &str, key: &str, valued: impl Fn(&str) -> bool) -> bool {
            let none = line.strip_prefix(key) == Some(" source=none");
            none || member(line, key).is_some_and(valued)
        }

        /// Whether `order` names one color or more, each below 2^16 and once.
        fn colors(order: &str) -> bool {
            let mut seen = Vec::new();
            order.split(',').all(|color| {
                let color = number::<u16>(color);
                let fresh = color.is_some_and(|color| !seen.contains(&color));
                seen.extend(color);
                fresh
            })
        }

        /// One entry's line: its digest, whether it is the form of the owner's line, and its two counts.
        struct Stated<'t> {
            digest: &'t str,
            /// Whether the line names [`OWNER`] as its output and [`INSPECTOR`] as its printer, with
            /// another digest for the print than its own. Every other line names its own output and its
            /// own digest.
            owner: bool,
            grounds: usize,
            rows: usize,
        }

        /// The entry `line` states; none for a line that is no entry line.
        fn entry(line: &str) -> Option<Stated<'_>> {
            let mut fields = line.strip_prefix("entry=")?.split(' ');
            let digest = spelled(fields.next()?)?;
            let output = fields.next()?.strip_prefix("output=")?;
            let printer = fields.next()?.strip_prefix("printer=")?;
            let print = spelled(fields.next()?.strip_prefix("set-printed-by=")?)?;
            let from = fields.next()?.strip_prefix("source=")?;
            let grounds = number::<u32>(fields.next()?.strip_prefix("grounds=")?)?;
            let rows = number::<u32>(fields.next()?.strip_prefix("rows=")?)?;
            let owner = output == OWNER;
            let bound = match owner {
                true => printer == INSPECTOR && print != digest,
                false => named(output) && printer == output && print == digest,
            };
            let counted = grounds > 0 && rows > 0 && fields.next().is_none();
            (bound && counted && source(from, &["build-record"])).then_some(Stated {
                digest,
                owner,
                grounds: grounds as usize,
                rows: rows as usize,
            })
        }

        /// The place of the ground `line` states among an entry's grounds: none for `ground=target`, and
        /// for a host's ground the host's name and 0 for its report or 1 for its `startable`. The outer
        /// none is for a line that is no ground line.
        fn ground(line: &str) -> Option<Option<(&str, u8)>> {
            let stated = line.strip_prefix("ground=")?;
            if let Some(from) = stated.strip_prefix("target source=") {
                return source(from, &["build-record"]).then_some(None);
            }
            let (kind, stated) = stated.split_once(" host=")?;
            let (host, from) = stated.split_once(" source=")?;
            let rank = match kind {
                "reported" | "reported-stale" => 0,
                "startable" => 1,
                _ => return None,
            };
            (named(host) && source(from, &["host-record"])).then_some(Some((host, rank)))
        }

        /// The set of each entry of the descriptor `text`, in the file's order: the form line, the digest
        /// line and the rows as the file holds them, each line with its line feed (DESCRIPTOR-FORM,
        /// WHOLE-BEFORE-PRINT).
        ///
        /// # Errors
        ///
        /// The sentence of the first fault of the descriptor's form, with its line counted from 1. A last
        /// line that no line feed ends is that fault ahead of each line's own.
        pub(super) fn sets(text: &str) -> Result<Vec<&str>, String> {
            if !text.ends_with('\n') {
                let last = text.lines().count();
                return Err(format!("line {last} is not ended by a line feed"));
            }
            let mut lines = Lines {
                text,
                at: 0,
                number: 0,
            };
            if lines.owed("the form line")? != "release-descriptor=1" {
                return lines.misplaced();
            }
            let id = member(lines.owed("the id")?, "id");
            if id.and_then(number::<u64>).is_none() {
                return lines.misplaced();
            }
            let stated = lines.owed("the target")?.strip_prefix("target-sha256=");
            let stated = stated.and_then(|stated| stated.split_once(" source="));
            let target = match stated {
                Some((digest, from)) if source(from, &["build-record"]) => spelled(digest),
                _ => None,
            };
            let Some(target) = target else {
                return lines.misplaced();
            };
            let mut further = |key: &str, valued: &dyn Fn(&str) -> bool| match optional(
                lines.owed(key)?,
                key,
                valued,
            ) {
                true => Ok(()),
                false => lines.misplaced(),
            };
            further("configuration-sha256", &|value| spelled(value).is_some())?;
            further("policy", &|value| number::<u32>(value).is_some())?;
            further("color-order", &colors)?;
            let count = lines.owed("the count of entries")?;
            let count = count.strip_prefix("entries=").and_then(number::<u32>);
            let Some(count) = count.filter(|count| *count > 0) else {
                return lines.misplaced();
            };
            for sentence in SENTENCES {
                if lines.owed("a sentence of the form")? != sentence {
                    return lines.misplaced();
                }
            }
            let mut sets = Vec::new();
            // The digest of the entry read last behind the target's.
            let mut last = None;
            for at in 0..count {
                let owed = format!("entry {} of {count}", at + 1);
                let Some(stated) = entry(lines.owed(&owed)?) else {
                    return lines.misplaced();
                };
                let first = at == 0;
                let placed = match first {
                    true => stated.owner && stated.digest == target,
                    false => !stated.owner && stated.digest != target && last < Some(stated.digest),
                };
                if !placed {
                    return Err(format!(
                        "line {} states an entry out of its place: the target's stands first, as the \
                         owner's, and each further digest once, in rising order",
                        lines.number
                    ));
                }
                if !first {
                    last = Some(stated.digest);
                }
                // The place of the ground read last; the target's ground stands ahead of each host's.
                let mut held = None;
                for index in 0..stated.grounds {
                    let Some(place) = ground(lines.owed("a ground of the entry")?) else {
                        return lines.misplaced();
                    };
                    let ordered = match place {
                        None => first && index == 0,
                        Some(place) => !(first && index == 0) && held < Some(place),
                    };
                    if !ordered {
                        return Err(format!(
                            "line {} states a ground out of its place: the target's entry opens with \
                             the one ground=target, and an entry's further grounds stand once each, \
                             by host and a report ahead of startable",
                            lines.number
                        ));
                    }
                    held = place.or(held);
                }
                let (opens, above) = (lines.at, lines.number);
                if lines.owed("the entry's set")? != "format-set=1" {
                    return lines.misplaced();
                }
                let digest = lines.owed("the digest line of the entry's set")?;
                if digest.strip_prefix("executable-sha256=") != Some(stated.digest) {
                    return lines.misplaced();
                }
                for _ in 0..stated.rows {
                    lines.owed("a row of the entry's set")?;
                }
                let set = &text[opens..lines.at];
                let read = print::entries(set).map_err(|refusal| match refusal {
                    RowRefusal::Line(line) => {
                        format!(
                            "line {} is no line of a release descriptor in its place",
                            line + above
                        )
                    }
                    RowRefusal::Range(line) => {
                        format!("line {} holds a range that runs high to low", line + above)
                    }
                    RowRefusal::Repeated(line) => format!(
                        "line {} names a family a second time in its set",
                        line + above
                    ),
                })?;
                if !matches!(read.as_slice(), [one] if one.rows.len() == stated.rows) {
                    return Err(format!(
                        "line {} opens a set that is not one set of {} rows",
                        above + 1,
                        stated.rows
                    ));
                }
                sets.push(set);
            }
            if lines.owed("the trailer")? != "end-release-descriptor=1" {
                return lines.misplaced();
            }
            match lines.next() {
                None => Ok(sets),
                Some(_) => lines.misplaced(),
            }
        }

        #[cfg(test)]
        mod tests {
            use super::sets;

            /// The fixture's descriptor, written by hand over the digests of the build record's fixture.
            const DESCRIPTOR: &str =
                include_str!("../../tests/support/release_descriptor/descriptor");

            /// The 26 rows of the build record's fixture, which each entry of the descriptor holds.
            const ROWS: &str = include_str!("../../tests/support/build_record/rows");

            /// The digests of the descriptor's four entries, in the file's order, written out: the
            /// target's, the owner's, first, and then the binder's, the inspector's and the client's in
            /// rising order.
            const DIGESTS: [&str; 4] = [
                "3c11e1e66cd8a544d0bd38e4a7ff4735d11d7bfbca2b9ebb9f403b76198f49ca",
                "3af29e0852d11728a785fea909afba3ce63e4fe6ccef0c9466703c589d32d55b",
                "a83c21db39f510ac3cfe3453ef0773404d188029ad01c6b20d95c28f8fce4e7a",
                "d1781260bdead674d5bad55d80765b52c307fb1e7e9448aa2fa50e0720136d0c",
            ];

            /// The fixture's descriptor reads whole and gives the set of each of its four entries through
            /// the last row: the form line, the entry's digest and the 26 rows, the owner's entry under
            /// the owner's digest though the inspector printed its rows. The fixture states an id, a
            /// policy and a color order of 3, 1 and 2 with their sources and a configuration with none, so
            /// a reader that took no member without a source, or held the colors to a sorted order, would
            /// refuse it.
            #[test]
            fn the_fixture_s_descriptor_gives_the_set_of_each_entry_through_the_last_row() {
                let expected: Vec<String> = DIGESTS
                    .iter()
                    .map(|digest| format!("format-set=1\nexecutable-sha256={digest}\n{ROWS}"))
                    .collect();
                assert_eq!(
                    sets(DESCRIPTOR),
                    Ok(expected.iter().map(String::as_str).collect())
                );
                assert!(DESCRIPTOR.contains("\nconfiguration-sha256 source=none\n"));
                assert!(DESCRIPTOR.contains("\ncolor-order=3,1,2 source=deployment-record:"));
            }

            /// A descriptor cut behind its whole target entry, the entry's last row with its line feed,
            /// is refused by the count of its entries: the file ends ahead of the second of four. A
            /// reader that took the text's end behind a whole entry for the descriptor's end would give
            /// the one set of the target as the release's whole list.
            #[test]
            fn a_descriptor_cut_behind_its_whole_target_entry_is_refused_by_its_count() {
                let cut: String = DESCRIPTOR.split_inclusive('\n').take(44).collect();
                assert!(cut.ends_with("\nfamily=SuffixBound reads=1-2 writes=2-2\n"));
                assert_eq!(
                    cut.matches("\nentry=").count(),
                    1,
                    "premise: one whole entry"
                );
                let refusal = "the file ends behind line 44, ahead of entry 2 of 4";
                assert_eq!(sets(&cut), Err(refusal.to_owned()));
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
    const RECORD: &str = "give bind-record --state-dir <dir> --address <pci> with --volume <id> [--eni <id>], or with --eni <id> alone";

    pub(super) fn refused(word: &str, sentence: &str) -> ExitCode {
        let _ = writeln!(io::stderr(), "kestrike-inspect: {word}: {sentence}");
        ExitCode::from(2)
    }

    pub(super) fn options<const N: usize>(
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

    pub(super) fn text<'v>(name: &str, value: &'v OsString) -> Result<&'v str, String> {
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
        if kestrike::soak::limits_as_errors().is_err() {
            return ExitCode::from(2);
        }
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
        let written = super::standard_output().and_then(|mut out| {
            out.write_all(found.report(ran).as_bytes())?;
            out.flush()
        });
        match written {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => refused(format!("writing the report: {error}")),
        }
    }

    pub(super) fn record(args: impl Iterator<Item = OsString>) -> ExitCode {
        if kestrike::soak::limits_as_errors().is_err() {
            return ExitCode::from(2);
        }
        let refused = |sentence: String| refused("bind-record", &sentence);
        let names = ["--state-dir", "--volume", "--address", "--eni"];
        let [dir, volume, address, eni] = match options(names, args) {
            Ok(values) => values,
            Err(message) => return refused(format!("{message}; {RECORD}")),
        };
        let (Some(dir), Some(address)) = (dir, address) else {
            return refused(format!("--state-dir and --address are required; {RECORD}"));
        };
        let words = text("--address", &address).and_then(|address| {
            let volume = volume.as_ref().map(|volume| text("--volume", volume));
            let eni = eni.as_ref().map(|eni| text("--eni", eni)).transpose()?;
            Ok((volume.transpose()?, address, eni))
        });
        let asked = words.and_then(|(volume, address, eni)| {
            Asked::new(PathBuf::from(dir), volume, address, eni).map_err(str::to_owned)
        });
        let asked = match asked {
            Ok(asked) => asked,
            Err(message) => return refused(format!("{message}; {RECORD}")),
        };
        let read = super::standard_output().and_then(|mut out| {
            record_reads(
                &Host::system(),
                &asked,
                |read| bounded(&SysfsKernel, read),
                &mut out,
            )
        });
        match read {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => refused(format!("writing the report: {error}")),
        }
    }
}

mod format_words {
    use std::ffi::OsString;
    use std::fs::{File, OpenOptions};
    use std::io::{self, Write};
    use std::os::fd::AsFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::process::ExitCode;

    use kestrike::failover::report::BuildIdentity;
    use kestrike::failover::rollout::compatible;
    use kestrike::version::{self, Declared};

    use super::bind_words::{options, refused};

    const SET: &str = "give format-set
  prints format-set=<form>, then executable-sha256= with the SHA-256 of the regular file at /proc/self/exe, which on the kernel's own /proc is the file the kernel started, the kestrike-inspect executable where the program is started by its path, then one line for each format family of this build: family=<name> reads=<low>-<high> writes=<low>-<high>
  the digest is of that file alone: a release lists a set under the digest of the executable that seals a host's report
  exit 0: the set is printed
  exit 2: an argument, an executable that cannot be read or a set that cannot be written";

    const COMPARE: &str = "give format-compare --present <file> --target <file> [--command start|rollback]
  each file holds one set as format-set prints it, and each row is read by its family's name
  --command names the direction the answer is for, start where it is not given, and for a command that names a gate's installed release it is the word of the command that installed that release: in the Link family a start needs the target to read every version the present build writes, and a rollback needs the present build to read every version the target writes
  exit 0: compatible: in every other family each of the two builds reads every version the other writes, and the Link family reads as the command needs; the word compares neither TakeoverFence nor WaveGrade, which a gate compares with its own build
  exit 1: incompatible, with the first family that fails: PresentReads where the present build does not read a version the target writes, TargetReads where the target does not read a version the present build writes
  exit 2: an argument, a file that cannot be read, a file that is no set of this build's form with each family of this build once, or an answer that cannot be written";

    pub(super) fn put(word: &str, text: &str, status: u8) -> ExitCode {
        let written = (io::stdout().as_fd().try_clone_to_owned())
            .map(File::from)
            .and_then(|mut out| out.write_all(text.as_bytes()));
        match written {
            Ok(()) => ExitCode::from(status),
            Err(error) => refused(word, &format!("writing the answer: {error}")),
        }
    }

    pub(super) fn set(mut args: impl Iterator<Item = OsString>) -> ExitCode {
        if kestrike::soak::limits_as_errors().is_err() {
            return ExitCode::from(2);
        }
        if let Some(arg) = args.next() {
            let sentence = format!("unknown argument {}; {SET}", arg.display());
            return refused("format-set", &sentence);
        }
        match BuildIdentity::running().digest {
            Some(digest) => put("format-set", &version::set_text(&digest), 0),
            None => refused("format-set", "reading /proc/self/exe failed: no set"),
        }
    }

    fn read(name: &str, path: &OsString) -> Result<Declared, String> {
        let refusal = |cause: &dyn std::fmt::Display| format!("{name} {path:?}: {cause}");
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .map_err(|error| refusal(&error))?;
        match file.metadata() {
            Ok(kind) if kind.is_file() => {}
            Ok(_) => return Err(refusal(&"not a regular file")),
            Err(error) => return Err(refusal(&error)),
        }
        match Declared::text(file) {
            Ok(Some(text)) => Declared::read(&text).map_err(|refused| refusal(&refused)),
            Ok(None) => Err(refusal(&format_args!(
                "longer than {} bytes",
                version::SET_BYTES
            ))),
            Err(error) => Err(refusal(&error)),
        }
    }

    pub(super) fn compare(args: impl Iterator<Item = OsString>) -> ExitCode {
        let refused = |sentence: String| refused("format-compare", &sentence);
        if kestrike::soak::limits_as_errors().is_err() {
            return ExitCode::from(2);
        }
        let [present, target, command] = match options(["--present", "--target", "--command"], args)
        {
            Ok(values) => values,
            Err(message) => return refused(format!("{message}; {COMPARE}")),
        };
        let (Some(present), Some(target)) = (present, target) else {
            return refused(format!("--present and --target are required; {COMPARE}"));
        };
        let rollback = match command.as_ref().map(|word| word.to_str()) {
            None | Some(Some("start")) => false,
            Some(Some("rollback")) => true,
            Some(_) => return refused(format!("--command takes start or rollback; {COMPARE}")),
        };
        let sets = read("--present", &present)
            .and_then(|present| Ok((present, read("--target", &target)?)));
        let (present, target) = match sets {
            Ok(sets) => sets,
            Err(sentence) => return refused(sentence),
        };
        match compatible(&present.set, &target.set, rollback) {
            Ok(()) => put("format-compare", "compatible\n", 0),
            Err(refusal) => put(
                "format-compare",
                &format!("incompatible refusal={refusal:?}\n"),
                1,
            ),
        }
    }
}

mod plan_word {
    use std::ffi::OsString;
    use std::path::Path;
    use std::process::ExitCode;

    use kestrike::bind::{Mappings, NvmeBinding};
    use kestrike::failover::records::Layout;
    use kestrike::host::config::{Config, ENGINE_BYTES};
    use kestrike::host::plan::{Plan, sizing::Sizing};
    use kestrike::storage::CpuSet;

    use super::bind_words::{options, refused, text};
    use super::format_words::put;

    const PLAN: &str = "give plan --config <file>, or plan --volume-bytes <n> --keys-max <n> --object-bytes <n> [--engine-bytes <n>] [--kind <ebs|nvme|hdd>] [--volume-iops <n> --volume-bytes-per-sec <n>]
  each value is a decimal count with no sign and no leading zero, as an owner's configuration holds it under volume_bytes, keys_max, object_bytes, engine_bytes, volume_iops and volume_bytes_per_sec; without --engine-bytes the plan takes 268435456, the value of a configuration that omits the key, and on nvme and hdd the bytes of the tables of shared tail pages beside it; the two rates are given together or not at all, and without them the plan is of a configuration that omits both keys
  --kind is the kind that the mappings of the owner's host record of its device; without it the plan is of kind ebs; with nvme or hdd it is the plan of an owner's start on that kind, which takes neither rate, so a rate beside it is refused by both keys, as at a start
  builds the start plan of the values with no device, store or port, and prints a first line, sizing, with the values and the kind where it is given
  every other key of an owner's configuration is held at the values of an owner of one client, with a registrant_max of 8 and a report_deadline_us of 100000, either of which can move the arena's pages, and a plan of kind ebs is of a volume with no mapped device: exit 0 judges these values for the planned kind alone
  for a sizing the plan admits, six lines follow: layout, with units, slots, slot_units and entries of the volume record's layout and its delta_blocks; engine, with charge_bytes, the engine bytes of the storage and its index ahead of the places that keep records' last bytes, budget_bytes, their limit, which is engine_bytes, kept_places, the object slots of an ebs or nvme owner that such a place backs, and tails_lack_bytes, the bytes by which engine_bytes falls short of the tables of shared tail pages, 0 where no figure is known, and - where the plan has the tables or its kind asks for none: a volume with an object on such a page refuses a start whose plan lacks them; budgets, with start_bytes, the most a start charges, headroom_bytes, the most a capture pass charges, and sum_bytes, the two with engine_bytes, which an owner's start holds its host's available memory to; rest, with objects, the most objects that rest while maintenance can evict, placed_bytes, the bytes of each with its metadata, which is the largest object the storage places, and fills_a_second, the fills a second whose removals the free slots of a full table hold for 132 ms, three calls of a store of 44 ms; journal, with the journal blocks a second that a volume of each kind and these keys carries over a full table, by its passes' unit commands alone, one pass behind another; arena, with pages, the huge pages that the owner's arena maps, page_bytes, the bytes of each, and bytes, those of all of them; with kind hdd a seventh line, queue, follows, with open_writes, the most writes that the owner holds open at its device, and open_writes_at_64_entries, that count on a host whose EBS controller gives a queue pair 64 entries, where a large read leaves in parts and each write as one command
  the owner's process takes more of its host's pool than the arena's pages: the native libraries take a share of their own, which is read at a start and is no figure of the plan; step 9 of docs/runbooks/failover/RB-activation.md names the line in which a start prints how far the free pages fell over the arena and that share together
  for a sizing the plan refuses, one line follows: the plan's refusal, which names the keys
  --config stands alone and takes an owner's configuration file; its plan is of the device that the mappings file of the configuration's state directory records, at the configuration's rates; one line is printed: shape=, one JSON object of the bounds that the plan asks of its volume, under the names an owner's own line shape= has, then kind=, body_check_threads=, the checking threads that the plan asks, and tails_lack_bytes=, as on the line engine; an owner whose driver keeps fewer commands runs lower bounds than these; for a device of kind hdd open_writes_at_64_entries= ends the line, the open writes of a start whose controller gives a queue pair 64 entries
  exit 0: the plan's figures are printed
  exit 1: the plan refuses the values
  exit 2: an argument, or an answer that cannot be written";

    fn count(name: &str, value: &OsString, least: u64) -> Result<u64, String> {
        let given = text(name, value)?;
        let parsed = given.parse::<u64>().ok();
        parsed
            .filter(|count| *count >= least && count.to_string() == given)
            .ok_or_else(|| format!("{name} needs a decimal count from {least} to {}", u64::MAX))
    }

    fn lacks(tails: Option<u64>) -> String {
        tails.map_or_else(|| "-".to_owned(), |bytes| bytes.to_string())
    }

    fn figures(sizing: &Sizing) -> String {
        let Layout {
            units,
            slots,
            slot_units,
            entries,
        } = sizing.layout;
        let Sizing {
            delta_blocks,
            engine_charge,
            kept_places,
            tails_lack,
            engine_budget,
            allowance,
            headroom,
            budgets,
            placed_bytes,
            rest,
            fills,
            journal,
            arena_bytes,
            arena_page,
            open_writes,
            short_open_writes,
            ..
        } = *sizing;
        let queue = short_open_writes.map_or_else(String::new, |short| {
            format!("queue open_writes={open_writes} open_writes_at_64_entries={short}\n")
        });
        let journal = journal.map(|(kind, blocks)| format!(" {kind}_blocks_a_second={blocks}"));
        let pages = arena_bytes / arena_page;
        format!(
            "layout units={units} slots={slots} slot_units={slot_units} entries={entries} delta_blocks={delta_blocks}\n\
             engine charge_bytes={engine_charge} budget_bytes={engine_budget} kept_places={kept_places} tails_lack_bytes={}\n\
             budgets start_bytes={allowance} headroom_bytes={headroom} sum_bytes={budgets}\n\
             rest objects={rest} placed_bytes={placed_bytes} fills_a_second={fills}\n\
             journal{}\n\
             arena pages={pages} page_bytes={arena_page} bytes={arena_bytes}\n{queue}",
            lacks(tails_lack),
            journal.concat()
        )
    }

    /// The line of the plan that an owner's start makes of the configuration at `path`: `Err` holds the refusal's
    /// words and whether the plan is what refused.
    fn started(path: &OsString) -> Result<String, (bool, String)> {
        let path = Path::new(path);
        let config = Config::load(path)
            .map_err(|refused| (false, format!("--config {path:?}: {refused:?}")))?;
        let mappings = Mappings::ruled_at(&config.state).map_err(|refused| {
            (
                false,
                format!("the mappings of {:?}: {refused:?}", config.state),
            )
        })?;
        let mapped = (mappings.nvme).ok_or_else(|| {
            (
                false,
                format!("the mappings of {:?} record no volume", config.state),
            )
        })?;
        let plan = Plan::starting(&config, CpuSet::empty(), Some(&mapped))
            .map_err(|refused| (true, refused.to_string()))?;
        let short = plan.short_open_writes().map_or_else(String::new, |short| {
            format!(" open_writes_at_64_entries={short}")
        });
        Ok(format!(
            "shape={} kind={} body_check_threads={} tails_lack_bytes={}{short}\n",
            plan.run_bounds(),
            mapped.kind,
            plan.body_checkers(),
            lacks(plan.tails_lack())
        ))
    }

    pub(super) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
        if kestrike::soak::limits_as_errors().is_err() {
            return ExitCode::from(2);
        }
        let refused = |sentence: String| refused("plan", &sentence);
        let names = [
            "--volume-bytes",
            "--keys-max",
            "--object-bytes",
            "--engine-bytes",
            "--volume-iops",
            "--volume-bytes-per-sec",
            "--kind",
            "--config",
        ];
        let values = match options(names, args) {
            Ok(values) => values,
            Err(message) => return refused(format!("{message}; {PLAN}")),
        };
        if let [None, None, None, None, None, None, None, Some(path)] = &values {
            return match started(path) {
                Ok(line) => put("plan", &line, 0),
                Err((true, refusal)) => put("plan", &format!("{refusal}\n"), 1),
                Err((false, sentence)) => refused(sentence),
            };
        }
        let [
            Some(volume),
            Some(keys),
            Some(object),
            engine,
            iops,
            bytes,
            kind,
            None,
        ] = values
        else {
            return refused(format!(
                "--volume-bytes, --keys-max and --object-bytes are required, or --config alone; {PLAN}"
            ));
        };
        let rates = match (iops, bytes) {
            (Some(iops), Some(bytes)) => Some((iops, bytes)),
            (None, None) => None,
            _ => {
                return refused(format!(
                    "--volume-iops and --volume-bytes-per-sec are given together or not at all; {PLAN}"
                ));
            }
        };
        let counts = count(names[0], &volume, 0).and_then(|volume| {
            let (keys, object) = (count(names[1], &keys, 0)?, count(names[2], &object, 0)?);
            let engine = (engine.map(|engine| count(names[3], &engine, 0))).transpose()?;
            let rates = rates.map(|(iops, bytes)| {
                Ok::<_, String>((count(names[4], &iops, 1)?, count(names[5], &bytes, 1)?))
            });
            let kinded = |value: OsString| {
                let word = text(names[6], &value)?;
                let kind = NvmeBinding::of_kind(word);
                kind.ok_or_else(|| format!("{} needs ebs, nvme or hdd, not {word:?}", names[6]))
            };
            let kind = kind.map(kinded).transpose()?;
            Ok((volume, keys, object, engine, rates.transpose()?, kind))
        });
        let (volume, keys, object, engine, rates, kind) = match counts {
            Ok(counts) => counts,
            Err(message) => return refused(format!("{message}; {PLAN}")),
        };
        let stated = rates.map_or_else(String::new, |(iops, bytes)| {
            format!(" volume_iops={iops} volume_bytes_per_sec={bytes}")
        });
        let kind = kind.as_ref();
        let planned = kind.map_or_else(String::new, |entry| format!(" kind={}", entry.kind));
        let asked = format!(
            "sizing volume_bytes={volume} keys_max={keys} object_bytes={object} engine_bytes={}{stated}{planned}\n",
            engine.unwrap_or(ENGINE_BYTES)
        );
        match Sizing::on_kind(volume, keys, object, engine, rates, kind) {
            Ok(sizing) => put("plan", &format!("{asked}{}", figures(&sizing)), 0),
            Err(refusal) => put("plan", &format!("{asked}{refusal}\n"), 1),
        }
    }
}

mod owners_word {
    use std::ffi::OsString;
    use std::io::{self, Write};
    use std::path::PathBuf;
    use std::process::ExitCode;

    use kestrike::bind::{Counted, DEVICE_LOCKS, OwnerBudgets};

    use super::bind_words::{options, refused};
    use super::format_words::put;

    const OWNERS: &str = "give owners [--locks <dir>]
  reads the host's table of owner budgets in <dir>, /run/kestrike-bind without --locks, under the table's lock, as a start of an owner does; run it as the owners' user
  prints one line for each running owner: owner, with bytes, the budgets its start entered, processor, the processor its start took, or unknown for an entry that names none, and name, its configuration's path as the entry holds it; one line for each ended owner whose start's files stand: ended, with the same keys, its name followed by where the files stand, and a processor that a start reads as free; then one line owners, with count and sum_bytes of the running owners and ended and ended_bytes of the ended ones, whose bytes a start counts for the node of their processor
  an entry whose owner ended with no file standing is removed, as a start removes it, and the table's lock is made where none stands; a directory that does not stand reads as no owner, and none is made
  exit 0: the lines are printed
  exit 1: the table does not read
  exit 2: an argument, or an answer that cannot be written";

    fn listed(counted: &[Counted]) -> String {
        let mut text = String::new();
        let (mut running, mut ended) = ((0_usize, 0_u128), (0_usize, 0_u128));
        for owner in counted {
            let processor = owner.processor.map(|processor| processor.to_string());
            let processor = processor.unwrap_or_else(|| "unknown".to_owned());
            let (bytes, name) = (owner.bytes, &owner.name);
            let (word, tally) = match owner.ended {
                true => ("ended", &mut ended),
                false => ("owner", &mut running),
            };
            text.push_str(&format!(
                "{word} bytes={bytes} processor={processor} name={name}\n"
            ));
            *tally = (tally.0 + 1, tally.1 + u128::from(bytes));
        }
        let ((count, sum), (gone, held)) = (running, ended);
        text.push_str(&format!(
            "owners count={count} sum_bytes={sum} ended={gone} ended_bytes={held}\n"
        ));
        text
    }

    pub(super) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
        if kestrike::soak::limits_as_errors().is_err() {
            return ExitCode::from(2);
        }
        let [locks] = match options(["--locks"], args) {
            Ok(values) => values,
            Err(message) => return refused("owners", &format!("{message}; {OWNERS}")),
        };
        let locks = locks.map_or_else(|| PathBuf::from(DEVICE_LOCKS), PathBuf::from);
        match OwnerBudgets::counted(&locks) {
            Ok(counted) => put("owners", &listed(&counted), 0),
            Err(unread) => {
                let _ = writeln!(io::stderr(), "kestrike-inspect: owners: {unread}");
                ExitCode::from(1)
            }
        }
    }
}

const SCAN_USAGE: &str = "give --image <path> [--range <start>:<end>] [--serial <serial> | --sha256 <digest>]
  a first argument of clock-probe, clock-writer, bind-record, bind-starts, format-set, format-compare, owners, plan or formats runs that command in place of the scan
  the scan reads 4096-byte unit boundaries from the window's start rounded up to one; a candidate is a boundary that starts with the record magic, and the scan steps over the units of a record that reads valid
  a window that starts at 0 and holds the first 32768 bytes has its two root slots read
  --serial states the serial of the controller of a whole namespace and --sha256 the SHA-256 of a whole file, which takes no --range; the scan holds the opened image to the stated value ahead of its first line
  a file must stay unwritten while a scan with --sha256 runs: the scan holds its length and its modification and change times at its end, which is no snapshot of its bytes
  exit 0: a record found, every record valid and, where the root slots are read, one whole
  exit 1: a record failed, no record found, or the root slots read and none whole
  exit 2: a usage, open, size, read or write error, an image that is not the stated one, or a standard stream that takes no line: the image, a block device, or a file beside an image that could not be compared";

/// `refused` returns status 2 even when writing to stderr fails.
fn refused(sentence: std::fmt::Arguments<'_>) -> ExitCode {
    let _ = writeln!(io::stderr(), "kestrike-inspect: {sentence}");
    ExitCode::from(2)
}

fn standard_output() -> io::Result<File> {
    io::stdout().as_fd().try_clone_to_owned().map(File::from)
}

fn usage(message: &str) -> ExitCode {
    refused(format_args!("{message}; {SCAN_USAGE}"))
}

fn main() -> ExitCode {
    let words: Vec<OsString> = std::env::args_os().skip(1).collect();
    let scanning = !matches!(
        words.first().and_then(|word| word.to_str()),
        Some(
            "bind-record"
                | "bind-starts"
                | "clock-probe"
                | "clock-writer"
                | "format-compare"
                | "format-set"
                | "formats"
                | "owners"
                | "plan"
        )
    );
    let image = match scanning.then(|| images(&words)).transpose() {
        Ok(image) => image.flatten(),
        Err(code) => return code,
    };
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
        Some("format-compare") => {
            args.next();
            format_words::compare(args)
        }
        Some("format-set") => {
            args.next();
            format_words::set(args)
        }
        Some("clock-writer") => {
            args.next();
            clock_writer::run(args)
        }
        Some("owners") => {
            args.next();
            owners_word::run(args)
        }
        Some("plan") => {
            args.next();
            plan_word::run(args)
        }
        Some("formats") => {
            args.next();
            formats::run(args)
        }
        _ => scan(args, image),
    }
}

struct Words {
    range: Option<(u64, u64)>,
    stated: Option<Stated>,
}

fn words(args: impl Iterator<Item = OsString>) -> Result<Words, String> {
    let names = ["--image", "--range", "--serial", "--sha256"];
    let [_image, range, serial, sha256] = bind_words::options(names, args)?;
    let range = match range {
        None => None,
        Some(value) => Some(
            bind_words::text("--range", &value)?
                .split_once(':')
                .and_then(|(start, end)| {
                    let offset = |text: &str| kestrike::bind::canonical_number(text.as_bytes());
                    Some((offset(start)?, offset(end)?))
                })
                .ok_or("--range needs <start>:<end> byte offsets")?,
        ),
    };
    let stated = match (serial, sha256) {
        (Some(_), Some(_)) => return Err("--serial and --sha256 are given together".to_owned()),
        (Some(serial), None) => {
            let serial = serial.to_str().and_then(Stated::serial);
            Some(serial.ok_or("--serial needs 1 to 20 printable characters, no space or =")?)
        }
        (None, Some(digest)) => {
            let digest = digest.to_str().and_then(Stated::sha256);
            Some(digest.ok_or("--sha256 needs 64 hexadecimal digits in lowercase")?)
        }
        (None, None) => None,
    };
    if range.is_some() && stated.as_ref().is_some_and(Stated::is_digest) {
        return Err("--sha256 and --range are given together".to_owned());
    }
    Ok(Words { range, stated })
}

fn apart(named: &[(String, Target)]) -> Result<(), ExitCode> {
    let reason = |name: &str, stream: io::Result<OwnedFd>| {
        let node = stream
            .and_then(|stream| File::from(stream).metadata())
            .map(|stream| Node::of(&stream));
        let held = |node| {
            named
                .iter()
                .find_map(|(shown, target)| Some((shown, withheld(*target, node)?)))
        };
        match node.map(held) {
            Ok(None) => None,
            Ok(Some((shown, Withheld::Image))) => Some(format!(
                "{name} is the image {shown}: the scan writes no line to its image"
            )),
            Ok(Some((shown, why))) => Some(format!(
                "{name} {why} {shown}: the scan writes no line to it"
            )),
            Err(error) => Some(format!("{name}: {error}")),
        }
    };
    let out = reason("standard output", io::stdout().as_fd().try_clone_to_owned());
    let err = reason("standard error", io::stderr().as_fd().try_clone_to_owned());
    if (out.is_some() || err.is_some()) && kestrike::soak::limits_as_errors().is_err() {
        return Err(ExitCode::from(2));
    }
    match (out, err) {
        (None, None) => return Ok(()),
        (Some(out), None) => {
            let _ = refused(format_args!("{out}"));
        }
        (None, Some(err)) => {
            let _ = writeln!(io::stdout(), "kestrike-inspect: {err}");
        }
        (Some(_), Some(_)) => {}
    }
    Err(ExitCode::from(2))
}

type Read = Result<Opened, (&'static str, io::Error)>;

fn images(args: &[OsString]) -> Result<Option<(String, Read)>, ExitCode> {
    let (mut image, mut named) = (None, Vec::new());
    for (at, word) in args.iter().enumerate() {
        let Some(path) = args.get(at + 1).filter(|_| word == "--image") else {
            continue;
        };
        let path = Path::new(path);
        // `Debug` escapes the bytes a path holds that are not UTF-8, so the
        // message names the path exactly.
        let shown = format!("{path:?}");
        // `O_NONBLOCK` keeps a FIFO with no writer from blocking the open, so
        // the file-type check below refuses it. Reads of a regular file or a
        // block device are unaffected by the flag.
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path);
        let target = Target::of(match &file {
            Ok(file) => file.metadata(),
            Err(_) => std::fs::metadata(path),
        });
        named.push((shown.clone(), target));
        if at % 2 == 0 && image.is_none() {
            let opened = file.map_err(|error| ("opening", error)).and_then(|file| {
                Opened::of(file, &Host::system()).map_err(|error| ("sizing", error))
            });
            image = Some((shown, opened));
        }
    }
    apart(&named)?;
    Ok(image)
}

/// The image scan over `args`, the command line behind the program's name.
#[expect(
    clippy::disallowed_methods,
    reason = "the scan runs on an operator's host and on no simulated path: it reads the host's monotonic clock to bound how long it holds a line"
)]
fn scan(args: impl Iterator<Item = OsString>, image: Option<(String, Read)>) -> ExitCode {
    // `limits_as_errors` makes writes at the process's file size limit return an error.
    if kestrike::soak::limits_as_errors().is_err() {
        return ExitCode::from(2);
    }
    let words = match words(args) {
        Ok(words) => words,
        Err(message) => return usage(&message),
    };
    let Some((shown, opened)) = image else {
        return usage("--image is required");
    };
    let opened = match opened {
        Ok(opened) => opened,
        Err((step, error)) => return refused(format_args!("{step} {shown}: {error}")),
    };
    let len = opened.identity().bytes();
    let (start, end) = words.range.unwrap_or((0, len));
    let window = match Window::new(start, end, len) {
        Ok(window) => window,
        Err(error) => {
            return usage(&format!(
                "the range needs start <= end <= the image length: {error:?}"
            ));
        }
    };
    let compared = match &words.stated {
        None => "nothing compared".to_owned(),
        Some(stated) => match opened.differs(stated) {
            Ok(None) => format!("{stated} as stated"),
            Ok(Some(differs)) => return refused(format_args!("{shown}: {differs}")),
            Err((failed, error)) => {
                return refused(format_args!("{} {shown}: {error}", reading(failed)));
            }
        },
    };
    let out = match standard_output() {
        Ok(out) => held(out),
        Err(error) => return refused(format_args!("standard output: {error}")),
    };
    let changed = RefCell::new(None);
    let closing = || match words.stated.as_ref().map(|_| opened.moved()) {
        None | Some(Ok(None)) => Ok(()),
        Some(Ok(Some(differs))) => {
            let error = io::Error::other(differs.to_string());
            changed.replace(Some(differs));
            Err(("comparing".to_owned(), error))
        }
        Some(Err(error)) => Err(("reading".to_owned(), error)),
    };
    let identity = opened.identity();
    let start = Instant::now();
    // `out` lives to the end of this function. Behind an error the diagnostic so goes to standard error
    // first, and the drop of `out` then offers the lines it holds to standard output once more and drops
    // that write's error: an output that takes no byte holds no diagnostic back.
    match scanned(
        opened.file(),
        window,
        &format_args!("image {shown}: {identity}; {compared}"),
        &out,
        || start.elapsed(),
        closing,
    ) {
        Ok(report) if report.whole() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err((step, error)) => match changed.take() {
            Some(differs) => refused(format_args!("{shown}: {differs}")),
            None => refused(format_args!("{step} {shown}: {error}")),
        },
    }
}

/// The age of the rule's last write at which a reading of the scan's clock sends the held lines out: a working
/// value. A line is held for this long and the time the reads take to the next reading, as [`Hold`] states.
const LONGEST_HOLD: Duration = Duration::from_secs(1);

/// The distance the image scan's reads advance between two readings of its clock: sixteen units.
const CLOCK_STRIDE: u64 = 65_536;

/// The bytes of lines the image scan holds before it writes them out whatever its clock reads: eight times the
/// writer's default of 8,192. A scan of records that verify fills them many times a second and so makes about
/// an eighth of the writes it makes at the default, which a scan onto a file or a pipe shows in its time.
const HELD_BYTES: usize = 65_536;

/// When the image scan writes out the lines it holds.
///
/// The scan asks ahead of each read. A read takes a reading of the clock only where it stands [`CLOCK_STRIDE`]
/// or more past the read that took the last one, or behind that read, as a unit's read behind a record that
/// failed at a later chunk stands; so a scan pays one reading for each stride its reads advance and none for
/// each unit or record inside one. The lines go out at a reading that stands [`LONGEST_HOLD`] or more behind
/// the last write the rule called for, or behind the scan's start until it calls for one: the write of the
/// image's line and a write of a full buffer leave that reading as it is. A scan that is stopped has so
/// written each line it had one hold, and the time its reads took to the next reading, ahead of its stop. A
/// read holds the lines for as long as it takes: one that does not return, or one of a chunk longer than a
/// stride, holds them that long.
#[derive(Debug, Default)]
struct Hold {
    /// The offset of the read that took the last reading of the clock, zero until a read takes one.
    last: Cell<u64>,
    /// The clock's reading at the last write the rule called for, zero until it calls for one.
    written: Cell<Duration>,
}

impl Hold {
    /// Whether the read at `offset` takes a reading of the clock, which costs a read one comparison.
    #[inline]
    fn reads(&self, offset: u64) -> bool {
        offset.wrapping_sub(self.last.get()) >= CLOCK_STRIDE
    }

    /// Takes the clock's reading `now` at the read at `offset`: whether the held lines go out ahead of it.
    fn due(&self, offset: u64, now: Duration) -> bool {
        self.last.set(offset);
        let due = now.saturating_sub(self.written.get()) >= LONGEST_HOLD;
        if due {
            self.written.set(now);
        }
        due
    }
}

/// The image as the scan reads it. Ahead of each read the held lines go out where [`Hold`] says so, and a
/// read that fails is kept for its line.
struct Watched<'a, I: ?Sized, F, C> {
    image: &'a I,
    /// Writes the held lines out.
    write: F,
    /// Reads the scan's clock.
    elapsed: C,
    hold: Hold,
    /// The offset and the length of the read that failed.
    failed: Cell<Option<(u64, usize)>>,
}

impl<I, F, C> Watched<'_, I, F, C>
where
    I: ?Sized,
    F: Fn() -> io::Result<()>,
    C: Fn() -> Duration,
{
    /// Takes the clock's reading at the read at `offset` and writes the held lines out where they are due.
    /// The clock's call, the rule's arithmetic and the write stand out of line here, apart from `read_into`,
    /// which is marked to be inlined at each of the scan's reads: with them inline there a scan of records that
    /// verify is slower.
    #[cold]
    #[inline(never)]
    fn reading(&self, offset: u64) -> io::Result<()> {
        if self.hold.due(offset, (self.elapsed)()) {
            (self.write)()?;
        }
        Ok(())
    }
}

impl<I, F, C> Image for Watched<'_, I, F, C>
where
    I: Image + ?Sized,
    F: Fn() -> io::Result<()>,
    C: Fn() -> Duration,
{
    #[inline]
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        if self.hold.reads(offset) {
            self.reading(offset)?;
        }
        let len = buf.len();
        self.image
            .read_into(buf, offset)
            .inspect_err(|_| self.failed.set(Some((offset, len))))
    }
}

/// The words that name the failed read `(offset, len)` in the scan's diagnostic, ahead of the image: its
/// length and its offset. A read of a stated digest and a read of a unit are named by the same words.
fn reading((offset, len): (u64, usize)) -> String {
    format!("reading {len} bytes at {offset} of")
}

/// The buffer the scan writes its lines through: [`HELD_BYTES`] of them over `out`, shared by the scan's lines
/// and the rule's writes. Each caller of [`scanned`] builds its buffer here, so its size stands in one place.
fn held<W: Write>(out: W) -> RefCell<BufWriter<W>> {
    RefCell::new(BufWriter::with_capacity(HELD_BYTES, out))
}

/// Scans `image` over `window` and writes through `out`, a buffer of [`held`], the line `first`, each
/// finding's line and the report. `first` goes out ahead of the first read, each later line as [`Hold`] says
/// ahead of a read or where [`HELD_BYTES`] of lines are held, and what is held behind the report with it.
/// `elapsed` reads the scan's clock, and `closing` judges the image behind the last read and ahead of the report.
///
/// # Errors
///
/// The error that ended the scan, behind the words that name its step in the scan's diagnostic: the write of
/// the report, the failed read with its length and its offset, or what `closing` returns. The scan makes no read behind that error,
/// and behind a failed read it writes no report. The lines it holds at the error stay in `out`: the caller
/// writes its diagnostic and then drops `out`, which offers them to the output as far as it takes them.
fn scanned<I: Image + ?Sized, W: Write>(
    image: &I,
    window: Window,
    first: &dyn Display,
    out: &RefCell<BufWriter<W>>,
    elapsed: impl Fn() -> Duration,
    closing: impl FnOnce() -> Result<(), (String, io::Error)>,
) -> Result<Report, (String, io::Error)> {
    let keep = |line: &dyn Display| writeln!(out.borrow_mut(), "{line}");
    let write = || out.borrow_mut().flush();
    let watched = Watched {
        image,
        write,
        elapsed,
        hold: Hold::default(),
        failed: Cell::default(),
    };
    let named = |error| {
        // The scan's one other source of an error is a write of its lines.
        let step = match watched.failed.get() {
            Some(failed) => reading(failed),
            None => "writing the report of".to_owned(),
        };
        (step, error)
    };
    let report = keep(first)
        .and_then(|()| write())
        .and_then(|()| inspect(&watched, window, Crc32c::detect(), |finding| keep(&finding)))
        .map_err(named)?;
    closing()?;
    keep(&report).and_then(|()| write()).map_err(named)?;
    Ok(report)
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
        let (waited, counts): (&[Duration], &str) =
            (&[PAUSE, PAUSE, PAUSE / 2], "readings=4 waited-ms=25");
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

    #[test]
    fn each_count_takes_the_one_decimal_spelling_of_its_number() {
        let parsed = |name: &str, value: &str| {
            let mut settings = [
                ("--scale", "utc-smeared"),
                ("--read-attempts", "4"),
                ("--bracket-limit-ns", "5"),
                ("--max-uncertainty-ns", "6"),
                ("--wait-ms", "7"),
            ];
            let given = settings.iter_mut().find(|(word, _)| *word == name);
            given.expect("a word of the settings").1 = value;
            let args = settings.iter().flat_map(|(word, value)| [*word, *value]);
            words(args.map(OsString::from)).map(|words| match name {
                "--read-attempts" => u64::from(words.read_attempts),
                "--bracket-limit-ns" => words.bracket_limit_ns,
                "--max-uncertainty-ns" => words.max_uncertainty_ns,
                _ => words.wait_ms.expect("a bound"),
            })
        };
        const U32: (&str, &str) = ("4294967295", "4294967296");
        const U64: (&str, &str) = ("18446744073709551615", "18446744073709551616");
        for (name, (greatest, above)) in [
            ("--read-attempts", U32),
            ("--bracket-limit-ns", U64),
            ("--max-uncertainty-ns", U64),
            ("--wait-ms", U64),
        ] {
            let refusal = format!("{name} needs a decimal count");
            for value in ["+3", "003", "00", above] {
                assert_eq!(parsed(name, value), Err(refusal.clone()), "{name} {value}");
            }
            assert_eq!(
                parsed(name, greatest),
                Ok(greatest.parse().unwrap()),
                "{name}"
            );
            // `count` accepts "0"; `--max-uncertainty-ns` requires a positive width.
            let zero = match name {
                "--max-uncertainty-ns" => {
                    Err("--max-uncertainty-ns needs a width above zero".to_owned())
                }
                _ => Ok(0),
            };
            assert_eq!(parsed(name, "0"), zero, "{name} 0");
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
                let blocked = bound == "no-wait-bound" && opened == "both-opened";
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
            let (reader, inputs, written) = (0..8)
                .find_map(|_| {
                    let written = monotonic_ns();
                    let as_of = written + 50_000_000;
                    std::fs::write(&segment, fresh_segment(as_of)).unwrap();
                    let (reader, inputs) =
                        reader(&words).unwrap_or_else(|refusal| panic!("{refusal}"));
                    (monotonic_ns() < as_of).then_some((reader, inputs, written))
                })
                .expect("premise: a reader opens within 50 ms of the segment's write");
            while monotonic_ns() < written + 80_000_000 {
                std::hint::spin_loop();
            }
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
                let verdict = if blocked { "blocked " } else { "" };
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

#[cfg(test)]
mod scan_tests {
    //! What the image scan writes and when, over images the cases hold in memory, a clock that only the cases
    //! move and an output the cases read while the scan runs: the readings `Hold` takes and the writes it calls
    //! for, the lines a scan has written at each of its reads, and the words that name a failed read or write.

    use std::cell::{Cell, RefCell};
    use std::io::{self, Write};
    use std::ops::Range;
    use std::time::Duration;

    use kestrike::storage::{Image, Window};

    use crate::{CLOCK_STRIDE, Hold, LONGEST_HOLD, held, scanned};

    /// The one-record fixture, which fills less than a unit.
    const BODY: &[u8] = include_bytes!("../storage/record/fixtures/body.rec");
    const UNIT: usize = 4096;

    /// The scan's output: each write lands in the bytes the case shares with its image, but the writes whose
    /// numbers, counted from zero, stand in `refuses`.
    struct Sink<'a> {
        written: &'a RefCell<Vec<u8>>,
        /// How many writes the scan has asked.
        asked: usize,
        refuses: Range<usize>,
    }

    impl Write for Sink<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let number = self.asked;
            self.asked += 1;
            if self.refuses.contains(&number) {
                return Err(io::ErrorKind::StorageFull.into());
            }
            self.written.borrow_mut().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// An image over `bytes` that notes each read with what the scan has written by then, moves the clock by
    /// `step` behind it, and refuses the read at `refuse`.
    struct Noting<'a> {
        bytes: &'a [u8],
        written: &'a RefCell<Vec<u8>>,
        clock: &'a Cell<Duration>,
        step: Duration,
        refuse: Option<u64>,
        reads: RefCell<Vec<(u64, usize, String)>>,
    }

    impl Image for Noting<'_> {
        fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
            let written = String::from_utf8(self.written.borrow().clone()).unwrap();
            self.reads.borrow_mut().push((offset, buf.len(), written));
            self.clock.set(self.clock.get() + self.step);
            if self.refuse == Some(offset) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.bytes.read_into(buf, offset)
        }
    }

    /// What one scan gave.
    struct Scanned {
        /// How the scan ended: the words and the kind of the error that ended it.
        ended: Result<(), (String, io::ErrorKind)>,
        /// Each read asked, in order: its offset, its length and the scan's output at it.
        reads: Vec<(u64, usize, String)>,
        /// The scan's output when `scanned` returned, ahead of the drop of its buffer.
        returned: String,
        /// The scan's whole output, behind that drop.
        written: String,
        /// How many readings the scan took of its clock.
        readings: u32,
    }

    /// Scans the whole of `bytes` under the first line `image`, with the clock at zero ahead of the first read,
    /// into an output that refuses the writes numbered in `refuses`: none for `0..0`, and each write behind
    /// the first for `1..usize::MAX`.
    fn scan(bytes: &[u8], step: Duration, refuse: Option<u64>, refuses: Range<usize>) -> Scanned {
        let (written, clock) = (RefCell::new(Vec::new()), Cell::new(Duration::ZERO));
        let readings = Cell::new(0);
        let image = Noting {
            bytes,
            written: &written,
            clock: &clock,
            step,
            refuse,
            reads: RefCell::new(Vec::new()),
        };
        let window = Window::new(0, bytes.len() as u64, bytes.len() as u64).unwrap();
        let out = held(Sink {
            written: &written,
            asked: 0,
            refuses,
        });
        let elapsed = || {
            readings.set(readings.get() + 1);
            clock.get()
        };
        let ended = scanned(&image, window, &"image", &out, elapsed, || Ok(()))
            .map(|_| ())
            .map_err(|(step, error)| (step, error.kind()));
        let returned = String::from_utf8(written.borrow().clone()).unwrap();
        drop(out);
        Scanned {
            ended,
            reads: image.reads.into_inner(),
            returned,
            written: String::from_utf8(written.into_inner()).unwrap(),
            readings: readings.get(),
        }
    }

    /// One record and zeros to four strides.
    fn record_and_zeros() -> Vec<u8> {
        let mut bytes = BODY.to_vec();
        bytes.resize(4 * CLOCK_STRIDE as usize, 0);
        bytes
    }

    /// The rule takes a reading of the clock where a read stands a stride or more past the read that took the
    /// last one, or behind it, and calls for a write at a reading one hold or more behind the last write it
    /// called for. Each row is a read: its offset, the clock at it, whether the rule takes a reading there and
    /// whether the lines go out. A rule that read the clock at every read fails the rows inside a stride, where
    /// the clock stands seconds on. One that wrote at every reading fails the readings a nanosecond short of
    /// the hold. One that wrote once for two strides or more, whatever its clock read, fails one of the two
    /// writes one stride apart, at 262,144 and at 327,680. One that took no reading behind a read it had passed
    /// fails the unit's read behind a failed record's chunk, at 266,240, and the root slots' read at offset 0.
    /// One that kept the farthest read as the last reading's fails the row between those two, a read one unit
    /// on that takes none. The last three rows stand behind the reading at offset 0. One that took a reading
    /// only where a read stood a stride's exact length on fails the first, which stands 73,728 on. One that
    /// took a reading where a read's offset had passed a multiple of the stride fails the second, 61,440 past
    /// the last reading and across 131,072. One that wrote where the clock's whole second had moved fails the
    /// third, a tenth of a second behind the write at the first.
    #[test]
    fn a_write_is_due_one_hold_behind_the_last_at_a_clock_reading_taken_once_a_stride() {
        assert_eq!(
            (LONGEST_HOLD, CLOCK_STRIDE),
            (Duration::from_secs(1), 65_536),
            "the working values"
        );
        let second = Duration::from_secs(1);
        let short = Duration::from_nanos(999_999_999);
        let tenth = Duration::from_millis(100);
        let rows = [
            (0, Duration::ZERO, false, false),
            (4_096, 5 * second, false, false),
            (65_535, 5 * second, false, false),
            (65_536, short, true, false),
            (69_632, 5 * second, false, false),
            (131_072, second, true, true),
            (196_608, second + short, true, false),
            (262_144, 2 * second, true, true),
            (327_680, 3 * second, true, true),
            (266_240, 3 * second + short, true, false),
            (270_336, 9 * second, false, false),
            (0, 9 * second, true, true),
            (73_728, 11 * second - tenth, true, true),
            (135_168, 11 * second, false, false),
            (139_264, 11 * second, true, false),
        ];
        let hold = Hold::default();
        for (offset, clock, reads, due) in rows {
            let read = hold.reads(offset);
            assert_eq!(
                (read, read && hold.due(offset, clock)),
                (reads, due),
                "the read at {offset} with the clock at {clock:?}"
            );
        }
    }

    /// A scan that stops at any of its reads has written what the rule says. The image is a record at offset 0,
    /// a second record at the first stride and zeros to four strides, and each read moves the clock one second.
    /// At each read inside the first stride the output holds the image's line alone, written ahead of the first
    /// read. From the first read at the stride on it holds the first record's line as well, and from the first
    /// read at the second stride on the second record's: a scan that kept its lines to its end fails at the
    /// first stride, one that wrote each line when it had it fails inside the first stride and inside the
    /// second, and one that wrote at its first due reading alone fails at the second stride. With the clock
    /// still, no read finds a record's line written, and the whole output is the same. Each scan takes four
    /// readings of its clock, at the three strides and at the root slots' read behind them: a scan that read
    /// its clock at every read takes one for each read.
    #[test]
    fn a_scan_has_written_at_each_read_the_lines_it_held_one_hold_and_one_stride_before() {
        let mut bytes = record_and_zeros();
        let stride = CLOCK_STRIDE as usize;
        bytes[stride..stride + BODY.len()].copy_from_slice(BODY);
        // Whether `written` is the image's line and the lines of the first `records` records, in order.
        let holds = |written: &str, records: usize| {
            let lines: Vec<&str> = written.lines().collect();
            let found = ["record at 0 ", "record at 65536 "];
            lines.len() == 1 + records
                && lines[0] == "image"
                && lines[1..]
                    .iter()
                    .zip(found)
                    .all(|(line, record)| line.starts_with(record))
        };

        let moving = scan(&bytes, Duration::from_secs(1), None, 0..0);
        assert_eq!(moving.ended, Ok(()));
        let at = |from: u64| {
            moving
                .reads
                .iter()
                .position(|(offset, ..)| *offset >= from)
                .expect("a read at the stride")
        };
        let (first, second) = (at(CLOCK_STRIDE), at(2 * CLOCK_STRIDE));
        assert!(
            first > 1 && second > first + 1,
            "premise: each record's reads stand ahead of the stride behind it"
        );
        for (offset, _, held) in &moving.reads[..first] {
            assert_eq!(
                held, "image\n",
                "at the read at {offset}, inside the first stride"
            );
        }
        for (offset, _, held) in &moving.reads[first..second] {
            assert!(
                holds(held, 1),
                "at the read at {offset}, a second and a stride on, inside the second stride: {held}"
            );
        }
        for (offset, _, held) in &moving.reads[second..] {
            assert!(
                holds(held, 2),
                "at the read at {offset}, from the second stride on: {held}"
            );
        }
        assert!(
            holds(
                &moving
                    .written
                    .lines()
                    .take(3)
                    .collect::<Vec<_>>()
                    .join("\n"),
                2
            ),
            "{}",
            moving.written
        );
        assert!(
            moving
                .written
                .lines()
                .nth(3)
                .is_some_and(|line| line.starts_with("scanned [0, 262144) ")),
            "{}",
            moving.written
        );

        let still = scan(&bytes, Duration::ZERO, None, 0..0);
        assert_eq!(still.ended, Ok(()));
        for (offset, _, held) in &still.reads {
            assert_eq!(
                held, "image\n",
                "at the read at {offset}, with the clock still"
            );
        }
        assert_eq!(
            still.written, moving.written,
            "the lines are the same whenever they go out"
        );
        assert_eq!((moving.readings, still.readings), (4, 4));
    }

    /// A read that fails is named by its own length and offset, the scan asks no read behind it, and the
    /// line it held goes out with no line of a report behind it. The image is two records, and the refused
    /// read is the last read of the second, which stands at no unit's start and has another length than a
    /// unit's first read, so a scan that named its first read, its last whole one or the unit fails the
    /// words. The reads the scan asks are the whole scan's reads up to the refused one: a scan that asked
    /// the refused read again fails them. The first record's line is held at the refused read, the clock
    /// being still: a scan that dropped what it held behind a failed read fails the output. The line is
    /// still held when `scanned` returns, so that the caller's diagnostic goes ahead of it, and leaves at the
    /// drop of the buffer: a `scanned` that wrote it out itself fails what the output held at its return. Over
    /// an output that refuses the held line the scan ends by the read all the same: a scan that let the error
    /// of that last write through under the read's words fails the error's kind.
    #[test]
    fn a_failed_read_is_named_by_its_own_length_and_offset_and_ends_the_scan() {
        let mut bytes = vec![0; 3 * UNIT];
        bytes[..BODY.len()].copy_from_slice(BODY);
        bytes[UNIT..UNIT + BODY.len()].copy_from_slice(BODY);
        let whole = scan(&bytes, Duration::ZERO, None, 0..0);
        assert_eq!(whole.ended, Ok(()));
        let &(offset, len, _) = whole
            .reads
            .iter()
            .rfind(|(offset, ..)| (UNIT..2 * UNIT).contains(&(*offset as usize)))
            .unwrap();
        assert!(
            !(offset as usize).is_multiple_of(UNIT) && len != whole.reads[0].1,
            "premise: the record's last read is no read of a unit's start: {len} bytes at {offset}"
        );

        let ended = scan(&bytes, Duration::ZERO, Some(offset), 0..0);
        assert_eq!(
            ended.ended,
            Err((
                format!("reading {len} bytes at {offset} of"),
                io::ErrorKind::TimedOut
            ))
        );
        let asked = |reads: &[(u64, usize, String)]| -> Vec<(u64, usize)> {
            reads
                .iter()
                .map(|&(offset, len, _)| (offset, len))
                .collect()
        };
        let refused = whole
            .reads
            .iter()
            .position(|read| read.0 == offset)
            .unwrap();
        assert_eq!(
            asked(&ended.reads),
            asked(&whole.reads[..=refused]),
            "the whole scan's reads up to the refused one, and no read behind it"
        );
        assert_eq!(
            ended.reads.last(),
            Some(&(offset, len, "image\n".to_owned())),
            "the refused read is the last, and the first record's line is held at it"
        );
        assert_eq!(
            ended.returned, "image\n",
            "the first record's line is held when `scanned` returns"
        );
        let lines: Vec<&str> = ended.written.lines().collect();
        assert_eq!(lines.len(), 2, "{}", ended.written);
        assert!(
            lines[0] == "image"
                && lines[1].starts_with("record at 0 ")
                && lines[1].ends_with(" valid"),
            "{}",
            ended.written
        );

        let unwritten = scan(&bytes, Duration::ZERO, Some(offset), 1..usize::MAX);
        assert_eq!(
            unwritten.ended, ended.ended,
            "the read's words and its error, over an output that refuses the held line"
        );
        assert_eq!(unwritten.written, "image\n");
    }

    /// A write that fails behind the image's line ends the scan at that write, in the words of a write. The
    /// output takes the image's line and refuses each later write. With the clock moving a second a read,
    /// the record's line is due at the first read past the stride, the write ahead of that read is refused
    /// and the read is not asked: a scan that dropped that error reads on. With the clock still, the refused
    /// write is the last one, behind every read: a scan that dropped that error ends with a report. Over 300
    /// records with the clock still, the refused write is the first of a full buffer, inside a record's line:
    /// the last read asked is of the first record whose line does not fit 65,536 bytes of lines, counted in
    /// the whole scan's output. A scan that dropped a line's error reads on, and a scan under a buffer a line
    /// or more smaller or larger, the writer's default of 8,192 bytes among them, stops at another record. Over
    /// as many records as fit the buffer, the write the output refuses, once, is the one the closing report
    /// makes as it passes the buffer's end, behind every read: a scan that dropped that error and made its
    /// last write ends with a report. A
    /// scan that kept each read it asked as the failed one names a read in each. An output that refuses its
    /// first write ends the scan ahead of its first read.
    #[test]
    fn a_write_that_fails_behind_the_first_line_ends_the_scan_as_a_write() {
        let bytes = record_and_zeros();
        let refused = Err((
            "writing the report of".to_owned(),
            io::ErrorKind::StorageFull,
        ));
        let whole = scan(&bytes, Duration::ZERO, None, 0..0);
        assert_eq!(whole.ended, Ok(()));

        let due = scan(&bytes, Duration::from_secs(1), None, 1..usize::MAX);
        assert_eq!(due.ended, refused);
        assert_eq!(
            due.reads.last().map(|read| read.0),
            Some(CLOCK_STRIDE - UNIT as u64),
            "the read at the stride is not asked"
        );
        assert_eq!(due.written, "image\n");

        let last = scan(&bytes, Duration::ZERO, None, 1..usize::MAX);
        assert_eq!(last.ended, refused);
        assert_eq!(
            last.reads.len(),
            whole.reads.len(),
            "every read is asked ahead of the last write"
        );
        assert_eq!(last.written, "image\n");

        let mut unit = BODY.to_vec();
        unit.resize(UNIT, 0);
        let dense = scan(&unit.repeat(300), Duration::ZERO, None, 0..0);
        assert_eq!(dense.ended, Ok(()));
        // How many records' lines the buffer holds behind the image's line, which is written by itself.
        let mut lines = 0;
        let fit = dense
            .written
            .lines()
            .skip(1)
            .take_while(|line| {
                lines += line.len() + 1;
                line.starts_with("record at ") && lines <= 65_536
            })
            .count();
        assert!(
            (1..299).contains(&fit),
            "premise: the lines of 300 records pass 65,536 bytes: those of {fit} fit"
        );
        let full = scan(&unit.repeat(300), Duration::ZERO, None, 1..usize::MAX);
        assert_eq!(full.ended, refused);
        assert_eq!(
            full.reads.last().map(|read| read.0 as usize / UNIT),
            Some(fit),
            "the last read asked is of the first record whose line does not fit 65,536 bytes"
        );
        assert_eq!(full.written, "image\n");

        let fitting = scan(&unit.repeat(fit), Duration::ZERO, None, 0..0);
        assert_eq!(fitting.ended, Ok(()));
        assert!(
            fitting.reads.iter().all(|read| read.2 == "image\n")
                && fitting.written.len() - "image\n".len() > 65_536,
            "premise: the lines of {fit} records are held at every read, and the closing report passes 65,536 bytes behind them"
        );
        let closing = scan(&unit.repeat(fit), Duration::ZERO, None, 1..2);
        assert_eq!(closing.ended, refused);
        assert_eq!(
            closing.reads.len(),
            fitting.reads.len(),
            "every read is asked ahead of the closing report"
        );

        let first = scan(&bytes, Duration::ZERO, None, 0..usize::MAX);
        assert_eq!(first.ended, refused);
        assert!(first.reads.is_empty() && first.written.is_empty());
    }
}
