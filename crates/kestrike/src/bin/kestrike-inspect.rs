//! ```text
//! kestrike-inspect --image <path> --chunk-len <bytes> [--range <start>:<end>]
//! kestrike-inspect clock-probe [--segment <path>] [--marker <path>] --scale <utc-smeared|utc-stepped>
//!     --read-attempts <n> --bracket-limit-ns <n> --max-uncertainty-ns <n> --wait-ms <n>
//! ```
//!
//! The first argument selects the command. `clock-probe` makes the bounded-clock reader's three preflight
//! reads, as the `clock_probe` module states them; every other first argument, and none, runs the image scan.
//!
//! The image scan exits 0 when all candidates verify, empty windows included.
//! The process exits with status 1 when a candidate fails and status 2 for
//! a usage, open, size, read, or write error. Sizing accepts only a regular
//! file or a block device.
//! The scan covers the whole image by default.
//!
//! Arguments are read as OS strings: `--image` takes any path the OS can
//! name, its bytes passed through unchanged. Option names must be UTF-8,
//! `--chunk-len` is a decimal `u32`, and `--range` is two decimal `u64`
//! offsets with `start <= end <=` the image length.
//! Messages quote the path with its non-UTF-8 bytes escaped, so they name it
//! exactly. The image is only read.

use std::ffi::OsString;
use std::fmt::Display;
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::PathBuf;
use std::process::ExitCode;

use kestrike::storage::{Crc32c, RecordConfig, Window, inspect};

mod clock_probe {
    //! `kestrike-inspect clock-probe`: the three preflight reads of the bounded-clock reader, on one host.
    //!
    //! ```text
    //! kestrike-inspect clock-probe [--segment <path>] [--marker <path>] --scale <utc-smeared|utc-stepped>
    //!     --read-attempts <n> --bracket-limit-ns <n> --max-uncertainty-ns <n> --wait-ms <n>
    //! ```
    //!
    //! The word opens one reader on the two paths, by default the reader's `DEFAULT_SEGMENT` and
    //! `DEFAULT_MARKER`: it opens each path itself, for reading and without waiting for another process, and
    //! constructs the reader over the opened files by `SegmentV2::from_files`, with the scale, the read attempts and
    //! the bracket limit it is given. It takes the reader's `read`, and
    //! prints on standard output what each read gave:
    //!
    //! - a first line with the words it took, the target architecture and the word `time-ns`, written once the reader
    //!   stands. `time-ns` names the time namespace of the word's own process, the one whose clocks its reader samples:
    //!   the text of the link `/proc/self/ns/time`, in quotes, as the word read it once ahead of its first reading;
    //!   `time-ns=absent` where that directory lists another namespace entry and no entry `time`, the evidence of a
    //!   kernel that keeps one time namespace; and `time-ns=unreadable` where the link cannot be read for another
    //!   cause, a directory that is missing, cannot be listed or lists no namespace entry among them;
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
    //! exit status is 1. Reads 1 and 2 are taken with each reading and are kept or dropped with it: the three lines
    //! of a report are of the one reading the run stands on, and the count of readings and the time waited are
    //! the whole run's. At `--wait-ms 0` the word takes one reading, which stands. On AArch64, where the reader
    //! trusts no reading, and where the segment or the marker device did not open at the reader's construction, it
    //! takes one reading and waits for none.
    //!
    //! Exit status: 0 where reads 1 and 2 pass and read 3 is a trusted reading inside the width that ended inside
    //! the wait; 1 for every other reading; 2 for a refused command line, an input that opens as a pipe, a reader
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
    /// does not end it. Where no wait applies the function takes one reading. Where the bound is above zero, it is
    /// checked ahead of each later reading, and a reading that ends past it is counted and is no verdict inside the
    /// wait, the first included: behind a pause that ends past the bound, as the last pause of a wait on the host's
    /// clock does, the run takes no further reading, and a later reading that itself outlasts the bound is dropped
    /// with its two observations and leaves the run on the reading before it. The first reading is taken whatever
    /// the bound: one that starts or ends past it is the one the run stands on. Each such run is returned as late,
    /// and its report ends 1. At a bound of
    /// zero the one reading stands. `read` takes one reading with its two observations, `elapsed` gives the time
    /// since the run's start and `pause`
    /// waits the time it is given: the function reads no clock and no file of its own.
    pub(super) fn take(
        wait: &Wait,
        mut read: impl FnMut() -> Observed,
        mut elapsed: impl FnMut() -> Duration,
        mut pause: impl FnMut(Duration),
    ) -> Taken {
        let (observed, waited) = (read(), elapsed());
        let mut taken = Taken {
            observed,
            readings: 1,
            waited,
            late: !wait.bound.is_zero() && waited > wait.bound,
        };
        let stands = |reading: &Reading| width(reading, wait.max_uncertainty_ns) == Width::Inside;
        while wait.ordered
            && wait.opened
            && !stands(&taken.observed.reading)
            && taken.waited < wait.bound
        {
            pause(PAUSE.min(wait.bound - taken.waited));
            // No later reading starts past the bound. The last pause is cut to the time left, and a pause on the
            // host's clock ends past the time it is given, so there the run waits out its bound and takes no
            // reading at it.
            taken.waited = elapsed();
            if taken.waited > wait.bound {
                taken.late = true;
                break;
            }
            let observed = read();
            taken.readings += 1;
            taken.waited = elapsed();
            if taken.waited > wait.bound {
                taken.late = true;
                break;
            }
            taken.observed = observed;
        }
        taken
    }

    /// The report's three lines, each with its line feed, and the exit status they stand for: 0 where the segment gave
    /// a snapshot, the marker device gave an equal marker and the reading is trusted inside `max_uncertainty_ns` and
    /// not late, and 1 for every other reading. Reads 1 and 2 are the observations `taken` holds beside its reading.
    pub(super) fn report(taken: &Taken, max_uncertainty_ns: u64) -> (String, u8) {
        let Observed { reading, inputs } = &taken.observed;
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

    /// The reader of a run with `words`, over the two inputs as [`admitted`] opens them, or the sentence that
    /// refuses the run: an input that opens as a pipe, the segment's ahead of the marker device's, or a reader
    /// that refuses its construction. The segment's first open suppresses access-time updates, as the reader's
    /// own open does; where that open fails, as for a caller that neither owns the file nor holds `CAP_FOWNER`,
    /// the second opens without it.
    pub(super) fn reader(words: &Words) -> Result<SegmentV2, String> {
        let segment = admitted(&words.segment, "segment", &[libc::O_NOATIME, 0])?;
        let marker = admitted(&words.marker, "marker device", &[0])?;
        SegmentV2::from_files(
            segment,
            marker,
            words.scale.1,
            words.read_attempts,
            words.bracket_limit_ns,
        )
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
        let reader = match reader(&words) {
            Ok(reader) => reader,
            Err(sentence) => return refused(sentence),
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
            &time_ns,
            &mut out,
            || start.elapsed(),
            std::thread::sleep,
        ) {
            Ok(status) => ExitCode::from(status),
            Err(error) => refused(format!("writing the report: {error}")),
        }
    }

    /// Writes the report of one run on the target `arch` to `out` and returns its exit status: the first line once
    /// the reader stands and ahead of the first reading, with `time_ns` as its last word, then the three reads behind
    /// the last reading. `elapsed`
    /// gives the time since the run's start and `pause` waits the time it is given, so the function reads no clock
    /// of its own beside the reader's.
    pub(super) fn reported(
        words: &Words,
        mut reader: SegmentV2,
        arch: &str,
        time_ns: &TimeNs,
        out: &mut impl Write,
        elapsed: impl FnMut() -> Duration,
        pause: impl FnMut(Duration),
    ) -> io::Result<u8> {
        // `Debug` escapes the bytes a path holds that are not UTF-8, so the line names each path exactly. The line
        // goes out in one write.
        let first = format!(
            "clock-probe segment={:?} marker={:?} scale={} read-attempts={} bracket-limit-ns={} max-uncertainty-ns={} wait-ms={} arch={arch} time-ns={}\n",
            words.segment,
            words.marker,
            words.scale.0,
            words.read_attempts,
            words.bracket_limit_ns,
            words.max_uncertainty_ns,
            words.wait_ms,
            time_ns.word(),
        );
        out.write_all(first.as_bytes())?;
        out.flush()?;
        let wait = wait(words, reader.inputs().opened, arch);
        // Each candidate reading carries what the two inputs gave behind it.
        let observe = || {
            let reading = reader.read();
            Observed {
                reading,
                inputs: reader.inputs(),
            }
        };
        let taken = take(&wait, observe, elapsed, pause);
        let (lines, status) = report(&taken, words.max_uncertainty_ns);
        out.write_all(lines.as_bytes())?;
        out.flush()?;
        Ok(status)
    }
}

fn usage(message: &str) -> ExitCode {
    eprintln!(
        "kestrike-inspect: {message}; give --image <path> --chunk-len <bytes> [--range <start>:<end>]"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    // The command words, one arm each; a first argument that is none of them belongs to the image scan.
    match args.peek().and_then(|word| word.to_str()) {
        Some("clock-probe") => {
            args.next();
            clock_probe::run(args)
        }
        _ => scan(args),
    }
}

/// The image scan over `args`, the command line behind the program's name.
fn scan(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    let (mut image, mut chunk_len, mut range) = (None::<PathBuf>, None, None);
    while let Some(arg) = args.next() {
        let Some(name) = arg.to_str() else {
            return usage(&format!("unknown argument {}", arg.display()));
        };
        if !matches!(name, "--image" | "--chunk-len" | "--range") {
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
            "--chunk-len" => text().and_then(|text| match text.parse::<u32>() {
                Ok(len) => {
                    chunk_len = Some(len);
                    Ok(())
                }
                Err(_) => Err(usage("--chunk-len needs a byte count")),
            }),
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
            _ => unreachable!("the name check above admits only these three"),
        };
        if let Err(code) = parsed {
            return code;
        }
    }
    let (Some(path), Some(chunk_len)) = (image, chunk_len) else {
        return usage("--image and --chunk-len are required");
    };
    // `Debug` escapes the bytes a path holds that are not UTF-8, so the
    // message names the path exactly.
    let shown = format!("{path:?}");
    let config = match (RecordConfig { chunk_len }).validate() {
        Ok(config) => config,
        Err(error) => return usage(&format!("--chunk-len {chunk_len}: {error:?}")),
    };
    // `O_NONBLOCK` keeps a FIFO with no writer from blocking the open, so
    // the file-type check below refuses it. Reads of a regular file or a
    // block device are unaffected by the flag.
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) => {
            eprintln!("kestrike-inspect: opening {shown}: {error}");
            return ExitCode::from(2);
        }
    };
    match file.metadata().map(|meta| meta.file_type()) {
        Ok(kind) if kind.is_file() || kind.is_block_device() => {}
        Ok(_) => {
            eprintln!("kestrike-inspect: sizing {shown}: not a regular file or block device");
            return ExitCode::from(2);
        }
        Err(error) => {
            eprintln!("kestrike-inspect: sizing {shown}: {error}");
            return ExitCode::from(2);
        }
    }
    let len = match file.seek(SeekFrom::End(0)) {
        Ok(len) => len,
        Err(error) => {
            eprintln!("kestrike-inspect: sizing {shown}: {error}");
            return ExitCode::from(2);
        }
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
    let mut out = BufWriter::new(io::stdout().lock());
    let mut output_failed = false;
    let mut emit =
        |line: &dyn Display| writeln!(out, "{line}").inspect_err(|_| output_failed = true);
    let result = emit(&format_args!("image {shown} ({len} bytes)"))
        .and_then(|()| inspect(&file, window, Crc32c::detect(), &config, |f| emit(&f)))
        .and_then(|report| emit(&report).map(|()| report));
    let result = result.and_then(|report| {
        out.flush()
            .inspect_err(|_| output_failed = true)
            .map(|()| report)
    });
    match result {
        Ok(report) if report.verified() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            let step = if output_failed {
                "writing the report of"
            } else {
                "reading"
            };
            eprintln!("kestrike-inspect: {step} {shown}: {error}");
            ExitCode::from(2)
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
        DEFAULT_MARKER, DEFAULT_SEGMENT, MarkerRead, Reading, SegmentV2Inputs,
    };
    use kestrike::storage::{ClockScale, Trust, Untrusted};

    use crate::clock_probe::{
        Observed, PAUSE, Taken, TimeNs, Wait, reader, report, reported, take, time_ns, wait, words,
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
        }
    }

    /// One reading behind two passing reads, taken at the run's start.
    fn once(reading: Reading) -> Taken {
        once_over(PASSING, reading)
    }

    /// One reading with the observations `inputs`, taken at the run's start.
    fn once_over(inputs: SegmentV2Inputs, reading: Reading) -> Taken {
        Taken {
            observed: Observed { reading, inputs },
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
        let (lines, status) = report(&once(trusted(WIDTH)), WIDTH);
        assert_eq!(
            lines,
            "read=1 readable\nread=2 equal\nread=3 trust=trusted cause=none earliest=1700000000000000000 latest=1700000000001000000 width=inside readings=1 waited-ms=0\n"
        );
        assert_eq!(status, 0);
        // A narrower reading lies inside the width as well.
        let (lines, status) = report(&once(trusted(WIDTH - 1)), WIDTH);
        assert!(lines.contains(" width=inside "), "{lines}");
        assert_eq!(status, 0);
    }

    /// A trusted reading one nanosecond wider than the given width ends 1 and prints its bounds as trusted. So does
    /// a trusted reading whose bounds stand out of order, which has no width to lie inside the given one.
    #[test]
    fn a_trusted_reading_wider_than_the_width_ends_1() {
        let (lines, status) = report(&once(trusted(WIDTH + 1)), WIDTH);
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
        let (lines, status) = report(&once(inverted), WIDTH);
        assert!(lines.contains(" width=wider "), "{lines}");
        assert_eq!(status, 1);
    }

    /// The reading an AArch64 reader gives behind a writer's update, `UnorderedWriter`, ends 1 beside two passing
    /// reads, under its variant name and with no width judged.
    #[test]
    fn an_unordered_writer_s_reading_ends_1_beside_two_passing_reads() {
        let reading = Reading::untrusted(Untrusted::UnorderedWriter);
        let (lines, status) = report(&once(reading), WIDTH);
        assert_eq!(
            lines,
            "read=1 readable\nread=2 equal\nread=3 trust=untrusted cause=UnorderedWriter earliest=0 latest=0 width=unjudged readings=1 waited-ms=0\n"
        );
        assert_eq!(status, 1);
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
            let (lines, status) = report(&once_over(inputs(snapshot, marker), trusted(1)), WIDTH);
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
        let (lines, status) = report(&taken, WIDTH);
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
        let (lines, _) = report(&late, WIDTH);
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
            bound,
        }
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
        assert_eq!(report(&overslept, WIDTH).1, 1);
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
        assert_eq!(report(&outlasted, WIDTH).1, 1);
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
        let (lines, status) = report(&late, WIDTH);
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
        let (lines, status) = report(&at, WIDTH);
        assert!(
            lines.ends_with(" width=inside readings=1 waited-ms=20\n"),
            "{lines}"
        );
        assert_eq!(status, 0);
        let alone = first(Duration::ZERO, past);
        assert!(!alone.late);
        assert_eq!(report(&alone, WIDTH).1, 0);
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
        let (lines, status) = report(&taken, WIDTH);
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
        let (lines, status) = report(&kept, WIDTH);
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
            (4, 5, 6, 7)
        );
        let given = parsed(&["--marker", "/b", "--segment", "/a"], "utc-smeared");
        assert_eq!(given.segment, Path::new("/a"));
        assert_eq!(given.marker, Path::new("/b"));
        assert_eq!(given.scale, ("utc-smeared", ClockScale::UtcSmeared));
        // The run's wait is the words' own: the bound in milliseconds, the width, what the reader says of its two
        // inputs, and x86-64 as the one target on which a wait applies.
        for (arch, ordered) in [("x86_64", true), ("aarch64", false)] {
            for opened in [true, false] {
                assert_eq!(
                    wait(&defaults, opened, arch),
                    Wait {
                        ordered,
                        opened,
                        max_uncertainty_ns: 6,
                        bound: Duration::from_millis(7),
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
    /// pauses move it. The report holds the first line with the paths and the target's name, each read as the
    /// reader gave it, and the count of readings behind the pauses the run asked for. The first line is written
    /// ahead of the first reading and the three reads behind the last: at each sample of the run's clock, the first
    /// of which follows the first reading, the report holds the first line alone.
    #[test]
    fn a_run_over_two_opened_inputs_waits_to_its_bound_on_x86_64_alone() {
        let waited: &[Duration] = &[PAUSE, PAUSE, PAUSE / 2];
        for (arch, marker, expected, counts) in [
            ("x86_64", "/dev/null", waited, "readings=4 waited-ms=25"),
            ("aarch64", "/dev/null", &[][..], "readings=1 waited-ms=0"),
            (
                "x86_64",
                "/dev/null/absent",
                &[][..],
                "readings=1 waited-ms=0",
            ),
        ] {
            let settings = format!(
                "--segment /dev/null --marker {marker} --scale utc-smeared --read-attempts 4 --bracket-limit-ns 1000000 --max-uncertainty-ns 6 --wait-ms 25"
            );
            let words = words(settings.split(' ').map(OsString::from))
                .unwrap_or_else(|refusal| panic!("{refusal}"));
            let reader = reader(&words).unwrap_or_else(|refusal| panic!("{refusal}"));
            let clock = Cell::new(Duration::ZERO);
            let pauses = RefCell::new(Vec::new());
            let out = RefCell::new(Vec::new());
            let held = RefCell::new(Vec::new());
            let status = reported(
                &words,
                reader,
                arch,
                &TimeNs::Link(TIME_NS.into()),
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
                "clock-probe segment=\"/dev/null\" marker=\"{marker}\" scale=utc-smeared read-attempts=4 bracket-limit-ns=1000000 max-uncertainty-ns=6 wait-ms=25 arch={arch} time-ns=\"{TIME_NS}\"\n"
            );
            let held = held.into_inner();
            assert!(
                !held.is_empty() && held.iter().all(|report| *report == first.as_bytes()),
                "{arch} {marker}: the first line stands alone from the first reading to the last"
            );
            assert_eq!(
                String::from_utf8(out.into_inner()).unwrap(),
                format!(
                    "{first}read=1 unreadable\nread=2 unreadable\nread=3 trust=untrusted cause=Missing earliest=0 latest=0 width=unjudged {counts}\n"
                )
            );
        }
    }

    /// The first line of a run that is given `time_ns`, over two inputs that give nothing, on a target where the run
    /// takes one reading.
    fn first_line(time_ns: &TimeNs) -> String {
        let settings = "--segment /dev/null --marker /dev/null --scale utc-smeared --read-attempts 1 --bracket-limit-ns 1000000 --max-uncertainty-ns 6 --wait-ms 0";
        let words = words(settings.split(' ').map(OsString::from))
            .unwrap_or_else(|refusal| panic!("{refusal}"));
        let reader = reader(&words).unwrap_or_else(|refusal| panic!("{refusal}"));
        let mut out = Vec::new();
        reported(
            &words,
            reader,
            "aarch64",
            time_ns,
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
                let word = format!(" wait-ms=0 arch=aarch64 time-ns={:?}", text.as_os_str());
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
                line.ends_with(&format!(" wait-ms=0 arch=aarch64 time-ns={printed}")),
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
    /// as wider. On AArch64 the reader withholds trust by the writer's order, and the run ends 1 behind two passing
    /// reads.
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
        for (width, inside) in [(2 * BOUND, true), (2 * BOUND - 1, false)] {
            let settings = format!(
                "--scale utc-smeared --read-attempts 3 --bracket-limit-ns 3600000000000 --max-uncertainty-ns {width} --wait-ms 0"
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
            let reader = reader(&words).unwrap_or_else(|refusal| panic!("{refusal}"));
            std::fs::write(&segment, fresh_segment(monotonic_ns())).unwrap();
            let mut out = Vec::new();
            let status = reported(
                &words,
                reader,
                arch,
                &TimeNs::Link(TIME_NS.into()),
                &mut out,
                || Duration::ZERO,
                |_| panic!("a bound of zero is followed by no pause"),
            )
            .unwrap();
            let out = String::from_utf8(out).unwrap();
            let lines: Vec<&str> = out.lines().collect();
            assert_eq!(lines.len(), 4, "{out}");
            assert_eq!(
                lines[0],
                format!(
                    "clock-probe segment={segment:?} marker={marker:?} scale=utc-smeared read-attempts=3 bracket-limit-ns=3600000000000 max-uncertainty-ns={width} wait-ms=0 arch={arch} time-ns=\"{TIME_NS}\""
                )
            );
            assert_eq!(lines[1..3], ["read=1 readable", "read=2 equal"], "{out}");
            if cfg!(target_arch = "x86_64") {
                let judged = if inside { "inside" } else { "wider" };
                assert!(
                    lines[3].starts_with("read=3 trust=trusted cause=none earliest="),
                    "{out}"
                );
                assert!(
                    lines[3].ends_with(&format!(" width={judged} readings=1 waited-ms=0")),
                    "{out}"
                );
                assert_eq!(status, u8::from(!inside), "{out}");
            } else {
                assert_eq!(
                    lines[3],
                    "read=3 trust=untrusted cause=UnorderedWriter earliest=0 latest=0 width=unjudged readings=1 waited-ms=0"
                );
                assert_eq!(status, 1);
            }
        }
    }
}
