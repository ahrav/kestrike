//! `SysfsKernel` starts, feeds, finishes and reaps the host's tools. These tests
//! spawn processes, so they run in their own test process: a child between
//! its clone and its exec holds copies of every open descriptor, including
//! any lock another test in the same process is about to release.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]
#![allow(
    clippy::disallowed_methods,
    reason = "these integration tests exercise host processes and their deadlines"
)]

use std::cell::Cell;
use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kestrike::bind::{Census, Kernel, Started, SysfsKernel};

#[path = "../src/scratch.rs"]
mod scratch;

#[path = "../src/bind/local_fs.rs"]
mod local_fs;

/// The PIDs of this thread's children the kernel still lists, running or unreaped.
fn children() -> Vec<u32> {
    fs::read_to_string("/proc/thread-self/children")
        .unwrap()
        .split_whitespace()
        .map(|pid| pid.parse().unwrap())
        .collect()
}

#[test]
fn a_started_tool_runs_on_the_input_it_is_fed() {
    let started = SysfsKernel.start("cat", &[]).unwrap();
    assert_eq!(started.feed("addr show\n").finish().unwrap(), "addr show\n");
    assert_eq!(
        SysfsKernel.run("cat", &[], "route show\n").unwrap(),
        "route show\n"
    );
}

#[test]
fn a_tool_reads_an_input_larger_than_its_pipe_holds() {
    let input = "x".repeat(4 << 20);
    let started = SysfsKernel.start("wc", &["-c"]).unwrap();
    assert_eq!(started.feed(&input).finish().unwrap(), "4194304\n");
}

/// `cat` exits at its input's end, so its exit before `finish` shows the
/// feed delivered the input and its end.
#[test]
fn a_fed_tool_reads_its_whole_input_before_its_finish() {
    let before = children();
    let started = SysfsKernel.start("cat", &[]).unwrap();
    let pid = children()
        .into_iter()
        .find(|pid| !before.contains(pid))
        .unwrap();
    let fed = started.feed("link show\n");
    let exited = || {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        stat.rsplit_once(") ").unwrap().1.starts_with('Z')
    };
    let until = Instant::now() + Duration::from_secs(10);
    while !exited() {
        assert!(Instant::now() < until, "{pid} is still running");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(fed.finish().unwrap(), "link show\n");
    assert_eq!(children(), before);
}

#[test]
fn a_tool_s_failure_reports_its_standard_error() {
    let error = SysfsKernel
        .run("cat", &["/a-file-this-host-lacks"], "")
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    // The tool names itself by the path it was started through.
    assert!(
        error
            .to_string()
            .ends_with("cat: /a-file-this-host-lacks: No such file or directory\n"),
        "{error}"
    );
}

#[test]
fn a_missing_tool_is_not_found() {
    let missing = SysfsKernel
        .start("a-tool-this-host-lacks", &[])
        .map(|_| ())
        .unwrap_err();
    assert_eq!(missing.kind(), io::ErrorKind::NotFound);
}

/// A run given a standard-output bound of its own captures up to that
/// bound, where a plain run of the same tool is stopped at the first byte
/// past the runner's 1 MiB. The tool prints one byte more than 1 MiB; a
/// restore's route read runs within 2 MiB this way.
#[test]
fn a_run_within_a_bound_of_its_own_returns_output_past_the_runner_s_bound() {
    const PRINTED: usize = (1 << 20) + 1;
    let args = ["-c", "1048577", "/dev/zero"];
    let length = |run: io::Result<String>| run.map(|output| output.len()).map_err(|e| e.kind());
    let before = children();
    assert_eq!(
        [
            length(SysfsKernel.run("head", &args, "")),
            length(SysfsKernel.run_within("head", &args, "", 1 << 20)),
            length(SysfsKernel.run_within("head", &args, "", 2 << 20)),
        ],
        [
            Err(io::ErrorKind::FileTooLarge),
            Err(io::ErrorKind::FileTooLarge),
            Ok(PRINTED),
        ]
    );
    assert_eq!(children(), before, "each tool is reaped");
}

#[test]
fn a_started_tool_dropped_unfinished_is_killed_and_reaped() {
    let before = children();
    let started = SysfsKernel.start("cat", &[]).unwrap();
    assert_eq!(children().len(), before.len() + 1);
    drop(started);
    assert_eq!(children(), before);
}

#[test]
fn a_deferred_run_delivers_its_input_at_the_instant() {
    let kernel = SysfsKernel;
    let stamp_input = [
        "-c",
        "IFS= read -r line; date +%s%N; printf '%s\\n' \"$line\"",
    ];
    let wait = Duration::from_millis(30);
    // The wall-clock sample precedes the monotonic baseline even if the
    // thread pauses between the readings.
    let system = SystemTime::now();
    let instant = Instant::now();
    let output = kernel
        .run_at("sh", &stamp_input, "neigh show\n", instant + wait)
        .unwrap();
    let (received, line) = output.split_once('\n').unwrap();
    let received = Duration::from_nanos(received.trim().parse().unwrap());
    let earliest = (system + wait).duration_since(UNIX_EPOCH).unwrap();
    assert!(received >= earliest, "{received:?} < {earliest:?}");
    assert_eq!(line, "neigh show\n");

    let echoed = kernel.run_at("cat", &[], "now\n", Instant::now() - wait);
    assert_eq!(echoed.unwrap(), "now\n");

    let failed = kernel.run_at("cat", &["--no-such-option"], "", Instant::now());
    assert!(failed.unwrap_err().to_string().contains("no-such-option"));
}

/// A listing run is a run of `ip` whose output its caller judges as a
/// listing. Where the tool, here `sh`, ends with status 0 with any text on
/// its standard error, the sentence `ip` prints for a listing the kernel
/// flagged as interrupted or another line, each of the kernel's four
/// listing forms fails as `InvalidData` with an error that shows the
/// text, and returns the tool's output beside an empty standard error.
/// Each of the four
/// forms for every other run returns the same tool's output beside either
/// text, as a run of `ip` that writes is not judged by its standard error.
#[test]
fn a_listing_run_that_prints_ip_s_interrupted_dump_sentence_fails_in_each_listing_form() {
    const SENTENCE: &str = "Dump was interrupted and may be inconsistent.";
    let flagged = format!("cat; echo '{SENTENCE}' >&2");
    let noted = "cat; echo 'a line that flags no listing' >&2";
    let quiet = "cat";
    let kernel = SysfsKernel;
    let before = children();
    let answers = |script: &str| {
        let args = ["-c", script];
        let now = Instant::now();
        let kind = |run: io::Result<String>| run.map_err(|error| error.kind());
        let listings = [
            kernel.list("sh", &args, "show\n"),
            kernel.list_within("sh", &args, "show\n", 1 << 20),
            kernel.list_at("sh", &args, "show\n", now),
            (kernel.start_listing("sh", &args, None)).and_then(|run| run.feed("show\n").finish()),
        ];
        let others = [
            kernel.run("sh", &args, "set\n"),
            kernel.run_within("sh", &args, "set\n", 1 << 20),
            kernel.run_at("sh", &args, "set\n", now),
            (kernel.start("sh", &args)).and_then(|run| run.feed("set\n").finish()),
        ];
        (listings.map(kind), others.map(kind))
    };
    let refused = || Err(io::ErrorKind::InvalidData);
    let listed = || Ok("show\n".to_owned());
    let set = || Ok("set\n".to_owned());
    assert_eq!(
        [answers(&flagged), answers(noted), answers(quiet)],
        [
            (
                [refused(), refused(), refused(), refused()],
                [set(), set(), set(), set()]
            ),
            (
                [refused(), refused(), refused(), refused()],
                [set(), set(), set(), set()]
            ),
            (
                [listed(), listed(), listed(), listed()],
                [set(), set(), set(), set()]
            ),
        ],
        "(the four listing forms, the four forms for every other run) beside the sentence, beside \
         another line and beside an empty standard error"
    );
    let named = kernel.list("sh", &["-c", &flagged], "").unwrap_err();
    assert!(named.to_string().contains(SENTENCE), "{named}");
    let other = kernel.list("sh", &["-c", noted], "").unwrap_err();
    assert!(
        other.to_string().contains("a line that flags no listing"),
        "{other}"
    );
    assert_eq!(children(), before, "each tool is reaped");
}

/// The listing form with a bound of its own and the listing form with an
/// instant each keep what the form adds, through the real runner, and
/// each is a listing run still. The form with a bound returns a listing
/// of one byte more than the runner's 1 MiB under a bound of 2 MiB, where
/// the plain form and the same form under 1 MiB are stopped, and under
/// 2 MiB it fails on the sentence `ip` prints for a flagged listing behind
/// that output. The form with an instant gives the tool its input no
/// earlier than the instant, and fails on the sentence no earlier either.
#[test]
fn the_listing_form_with_a_bound_keeps_its_bound_and_the_form_with_an_instant_its_instant() {
    const SENTENCE: &str = "Dump was interrupted and may be inconsistent.";
    const PRINTED: usize = (1 << 20) + 1;
    let kernel = SysfsKernel;
    let before = children();
    let length =
        |run: io::Result<String>| run.map(|output| output.len()).map_err(|error| error.kind());
    let args = ["-c", "1048577", "/dev/zero"];
    let flagged = format!("head -c 1048577 /dev/zero; echo '{SENTENCE}' >&2");
    assert_eq!(
        [
            length(kernel.list("head", &args, "")),
            length(kernel.list_within("head", &args, "", 1 << 20)),
            length(kernel.list_within("head", &args, "", 2 << 20)),
            length(kernel.list_within("sh", &["-c", &flagged], "", 2 << 20)),
        ],
        [
            Err(io::ErrorKind::FileTooLarge),
            Err(io::ErrorKind::FileTooLarge),
            Ok(PRINTED),
            Err(io::ErrorKind::InvalidData),
        ],
        "a listing of one byte past the runner's bound in the plain form, under 1 MiB and under \
         2 MiB, and the same listing flagged under 2 MiB"
    );

    let stamp_input = [
        "-c",
        "IFS= read -r line; date +%s%N; printf '%s\\n' \"$line\"",
    ];
    let wait = Duration::from_millis(200);
    // The wall-clock sample precedes the monotonic baseline even if the
    // thread pauses between the readings.
    let system = SystemTime::now();
    let instant = Instant::now();
    let output = kernel
        .list_at("sh", &stamp_input, "neigh show\n", instant + wait)
        .unwrap();
    let (received, line) = output.split_once('\n').unwrap();
    let received = Duration::from_nanos(received.trim().parse().unwrap());
    let earliest = (system + wait).duration_since(UNIX_EPOCH).unwrap();
    assert!(received >= earliest, "{received:?} < {earliest:?}");
    assert_eq!(line, "neigh show\n");

    let flagged = format!("cat; echo '{SENTENCE}' >&2");
    let started = Instant::now();
    let refused = kernel.list_at("sh", &["-c", &flagged], "show\n", started + wait);
    let took = started.elapsed();
    assert_eq!(
        refused.map_err(|error| error.kind()),
        Err(io::ErrorKind::InvalidData)
    );
    assert!(took >= wait, "the flagged listing ended in {took:?}");
    assert_eq!(children(), before, "each tool is reaped");
}

/// A listing's caller compares the words of its output, so a listing run
/// whose standard output is no valid UTF-8 fails as `InvalidData`: a
/// decode that put one character in the place of such bytes would make one
/// word of two names the tool printed apart. The tool here prints two
/// names that differ in one byte, each no UTF-8, through the real runner:
/// each of the four listing forms fails, and each of the four forms for
/// every other run returns the output with the replacement character in
/// the place of each such byte, the two names alike. A listing of valid
/// UTF-8, an accented name among it, is returned as printed.
#[test]
fn a_listing_run_whose_output_is_no_valid_utf8_fails_and_every_other_run_decodes_it() {
    let raw = "cat >/dev/null; printf 'proto na\\377me\\nproto na\\376me\\n'";
    let valid = "cat >/dev/null; printf 'proto n\\303\\244me\\n'";
    let kernel = SysfsKernel;
    let before = children();
    let answers = |script: &str| {
        let args = ["-c", script];
        let now = Instant::now();
        let kind = |run: io::Result<String>| run.map_err(|error| error.kind());
        let listings = [
            kernel.list("sh", &args, "show\n"),
            kernel.list_within("sh", &args, "show\n", 2 << 20),
            kernel.list_at("sh", &args, "show\n", now),
            (kernel.start_listing("sh", &args, None)).and_then(|run| run.feed("show\n").finish()),
        ];
        let others = [
            kernel.run("sh", &args, "set\n"),
            kernel.run_within("sh", &args, "set\n", 2 << 20),
            kernel.run_at("sh", &args, "set\n", now),
            (kernel.start("sh", &args)).and_then(|run| run.feed("set\n").finish()),
        ];
        (listings.map(kind), others.map(kind))
    };
    let refused = || Err(io::ErrorKind::InvalidData);
    let replaced = || Ok("proto na\u{fffd}me\nproto na\u{fffd}me\n".to_owned());
    let printed = || Ok("proto n\u{e4}me\n".to_owned());
    assert_eq!(
        [answers(raw), answers(valid)],
        [
            (
                [refused(), refused(), refused(), refused()],
                [replaced(), replaced(), replaced(), replaced()]
            ),
            (
                [printed(), printed(), printed(), printed()],
                [printed(), printed(), printed(), printed()]
            ),
        ],
        "(the four listing forms, the four forms for every other run) for an output with two bytes \
         that are no UTF-8 and for an output of valid UTF-8"
    );
    assert_eq!(children(), before, "each tool is reaped");
}

/// A settled listing run judges each of its runs as a listing run and
/// tries no run again. The tool here, `sh`, notes each of its runs in a
/// file and prints the same listing on every run. On the one run a case
/// numbers it also writes the sentence `ip` prints for a listing the
/// kernel flagged, or ends with a status that is not 0, or prints a byte
/// that is no UTF-8. With the first run numbered the read fails behind one
/// run, and with the second behind two: as `InvalidData` for the sentence
/// and for the byte, and as `Other` for the status. A tool that fails on
/// no run settles behind two. A read whose further run were no listing run
/// would take the flagged second run, whose output equals the first's, as
/// the listing, and one that tried a failed run again would start a third.
#[test]
fn a_settled_listing_run_ends_at_its_first_run_that_fails_and_starts_no_further_run() {
    const COUNTED: &str = "runs=0; [ -f \"$1\" ] && runs=$(wc -l < \"$1\"); echo run >> \"$1\"; \
         cat; [ \"$runs\" = \"$2\" ] || exit 0; \
         case \"$3\" in \
         flagged) echo 'Dump was interrupted and may be inconsistent.' >&2 ;; \
         status) exit 3 ;; \
         bytes) printf '\\377\\n' ;; \
         esac";
    let scratch = std::env::temp_dir().join(format!("settled-runs-{}", std::process::id()));
    fs::create_dir_all(&scratch).expect("premise: the scratch directory is made");
    let before = children();
    let read = |failing: &str, run: &str| {
        let noted = scratch.join(format!("{failing}-{run}"));
        let path = noted.to_str().expect("premise: the scratch path is UTF-8");
        let args = ["-c", COUNTED, "ip", path, run, failing];
        let answer = (SysfsKernel.start_settled_listing("sh", &args, None))
            .and_then(|started| started.feed("route show\n").finish())
            .map_err(|error| error.kind());
        let runs = fs::read_to_string(&noted).map_or(0, |noted| noted.lines().count());
        (answer, runs)
    };
    let seen = [
        read("flagged", "0"),
        read("flagged", "1"),
        read("status", "0"),
        read("status", "1"),
        read("bytes", "0"),
        read("bytes", "1"),
        read("never", "0"),
    ];
    let invalid = |runs| (Err(io::ErrorKind::InvalidData), runs);
    let other = |runs| (Err(io::ErrorKind::Other), runs);
    assert_eq!(
        seen,
        [
            invalid(1),
            invalid(2),
            other(1),
            other(2),
            invalid(1),
            invalid(2),
            (Ok("route show\n".to_owned()), 2)
        ],
        "(the answer, the tool's runs) for the sentence, the status and the byte on the first and \
         on the second run, and for a tool that fails on none"
    );
    assert_eq!(children(), before, "each tool is reaped");
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

/// A settled listing run of the tool runner takes the readings of its
/// census itself: none for an input of zero bytes, one in its feed for any
/// other input, and one behind each run. The tool here, `sh`, notes each
/// of its runs in a file of a directory that this case alone made
/// (`scratch::own_dir`), so no note of another process or of an earlier
/// run stands in its counts, reads its input and prints nothing, so an empty
/// output stands beside an input that is not empty. The census is a
/// closure that counts its calls and answers each by its place.
///
/// An input of zero bytes settles behind two runs with no reading, though
/// each reading would fail. Under a still census a command settles behind
/// two runs and three readings, the first of them taken by the feed's
/// return: that count tells a reading in the feed from one in the finish,
/// and not a reading ahead of the input from one right behind it. A
/// reading that fails, as the first, the second or the third, ends the
/// read with the closure's own error and is the last one taken: behind
/// the first the fed run is left to its drop, which may come ahead of
/// the tool's note of its run, and behind a later one no further run
/// starts. Where one count alone differs from the second run's reading
/// on, each of the seven in turn, that run does not count and the read
/// settles behind three runs and four readings: the runner compares the
/// whole reading it is given. A runner that left a count out would settle
/// behind two.
#[test]
fn a_settled_listing_run_takes_its_census_in_its_feed_and_behind_each_run() {
    const QUIET: &str = "echo run >> \"$1\"; cat > /dev/null";
    const STILL: [u32; 7] = [3, 2, 0, 2, 0, 0, 0];
    // What a read showed: the readings taken by the feed's return, the answer, the readings taken
    // in all and the tool's runs.
    type Shown = (usize, Result<String, io::ErrorKind>, usize, usize);
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    let scratch = scratch::own_dir(&scratch::temp_base(owner), "settled-census", 0o700);
    let before = children();
    let failed = || io::Error::from(io::ErrorKind::ConnectionReset);
    let read = |name: &str, input: &str, reading: &dyn Fn(usize) -> io::Result<[u32; 7]>| {
        let noted = scratch.join(name);
        let path = noted.to_str().expect("premise: the scratch path is UTF-8");
        let taken = Cell::new(0);
        let census: Box<Census<'_>> = Box::new(|| {
            taken.set(taken.get() + 1);
            reading(taken.get() - 1)
        });
        let kernel = SysfsKernel;
        let fed = (kernel.start_settled_listing("sh", &["-c", QUIET, "ip", path], Some(census)))
            .expect("premise: the tool starts")
            .feed(input);
        let by_the_feed = taken.get();
        let answer = fed.finish().map_err(|error| error.kind());
        let runs = fs::read_to_string(&noted).map_or(0, |noted| noted.lines().count());
        (by_the_feed, answer, taken.get(), runs)
    };
    let reset = Err(io::ErrorKind::ConnectionReset);
    let quiet = || Ok(String::new());
    let fails_at = |place: usize| {
        move |at: usize| {
            if at == place {
                Err(failed())
            } else {
                Ok(STILL)
            }
        }
    };
    let (by_the_feed, answer, taken, runs) = read("feed", "route show\n", &fails_at(0));
    assert_eq!(
        (by_the_feed, answer, taken, runs <= 1),
        (1, reset.clone(), 1, true),
        "a reading that fails in the feed: {runs} runs"
    );
    let shown: [Shown; 4] = [
        read("empty", "", &|_| Err(failed())),
        read("still", "route show\n", &|_| Ok(STILL)),
        read("first", "route show\n", &fails_at(1)),
        read("second", "route show\n", &fails_at(2)),
    ];
    assert_eq!(
        shown,
        [
            (0, quiet(), 0, 2),
            (1, quiet(), 3, 2),
            (1, reset.clone(), 2, 1),
            (1, reset, 3, 2),
        ],
        "(the readings by the feed's return, the answer, the readings in all, the tool's runs) \
         for an input of zero bytes, a still census, and a reading that fails behind the first \
         and behind the second run"
    );
    for place in 0..STILL.len() {
        let moved = |at: usize| {
            let mut reading = STILL;
            reading[place] += u32::from(at >= 2);
            Ok(reading)
        };
        assert_eq!(
            read(&format!("moved-{place}"), "route show\n", &moved),
            (1, quiet(), 4, 3),
            "count {place} alone differs from the second run's reading on"
        );
    }
    assert_eq!(children(), before, "each tool is reaped");
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

/// A kernel that forwards its three starts to the real runner, with every
/// listing form the trait's own: what an implementation holds that wraps
/// a kernel and hands on the two listing starts alone.
struct Forwarding;

impl Kernel for Forwarding {
    fn write(&self, _: &Path, _: &str) -> io::Result<()> {
        unreachable!("the cases write no control file")
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        SysfsKernel.start(program, args)
    }

    fn start_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        stdout: Option<usize>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        SysfsKernel.start_listing(program, args, stdout)
    }

    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        SysfsKernel.start_settled_listing(program, args, census)
    }

    fn solicit(&self, _: &str, _: Ipv4Addr) -> io::Result<()> {
        unreachable!("the cases solicit no neighbor")
    }

    fn settle(&self, interval: Duration) {
        SysfsKernel.settle(interval);
    }

    fn now(&self) -> Instant {
        SysfsKernel.now()
    }

    fn open_group(&self, _: &Path) -> io::Result<fs::File> {
        unreachable!("the cases open no group")
    }

    fn group_status(&self, _: &fs::File) -> io::Result<u32> {
        unreachable!("the cases open no group")
    }

    fn open_device(&self, _: &Path, _: bool) -> io::Result<fs::File> {
        unreachable!("the cases open no device")
    }

    fn device_geometry(&self, _: &fs::File) -> io::Result<(u32, u64)> {
        unreachable!("the cases open no device")
    }

    fn block_size(&self, _: &fs::File) -> io::Result<u32> {
        unreachable!("the cases open no device")
    }

    fn set_block_size(&self, _: &fs::File, _: u32) -> io::Result<()> {
        unreachable!("the cases open no device")
    }

    fn sync_device(&self, _: &fs::File) -> io::Result<()> {
        unreachable!("the cases open no device")
    }
}

/// The three listing forms of a kernel are built on its plain listing
/// primitive, so a kernel that forwards that primitive to the real
/// runner has each form judged as a listing run, with the form's bound and
/// its instant. Through such a kernel each form fails as `InvalidData` on
/// the sentence `ip` prints for a listing the kernel flagged and on
/// another line on standard error, and returns the listing beside an
/// empty standard error. The form with a
/// bound of its own returns a listing of one byte more than the runner's
/// 1 MiB under a bound of 2 MiB, where the plain form and the same form
/// under 1 MiB are stopped. The form with an instant gives the tool its
/// input no earlier than that instant.
#[test]
fn a_kernel_that_forwards_the_listing_primitive_has_each_listing_form_judged_with_its_bound_and_instant()
 {
    const SENTENCE: &str = "Dump was interrupted and may be inconsistent.";
    let flagged = format!("cat; echo '{SENTENCE}' >&2");
    let noted = "cat; echo 'a line that flags no listing' >&2";
    let quiet = "cat";
    let kernel = Forwarding;
    let before = children();
    let kind = |run: io::Result<String>| run.map_err(|error| error.kind());
    let forms = |script: &str| {
        let args = ["-c", script];
        [
            kind(kernel.list("sh", &args, "show\n")),
            kind(kernel.list_within("sh", &args, "show\n", 2 << 20)),
            kind(kernel.list_at("sh", &args, "show\n", Instant::now())),
        ]
    };
    let refused = || Err(io::ErrorKind::InvalidData);
    let listed = || Ok("show\n".to_owned());
    assert_eq!(
        [forms(&flagged), forms(noted), forms(quiet)],
        [
            [refused(), refused(), refused()],
            [refused(), refused(), refused()],
            [listed(), listed(), listed()]
        ],
        "(the plain form, the form with a bound, the form with an instant) beside the sentence, \
         beside another line and beside an empty standard error"
    );

    const PRINTED: usize = (1 << 20) + 1;
    let args = ["-c", "1048577", "/dev/zero"];
    let length =
        |run: io::Result<String>| run.map(|output| output.len()).map_err(|error| error.kind());
    assert_eq!(
        [
            length(kernel.list("head", &args, "")),
            length(kernel.list_within("head", &args, "", 1 << 20)),
            length(kernel.list_within("head", &args, "", 2 << 20)),
        ],
        [
            Err(io::ErrorKind::FileTooLarge),
            Err(io::ErrorKind::FileTooLarge),
            Ok(PRINTED),
        ],
        "a listing of one byte past the runner's bound, in the plain form and under 1 MiB and 2 MiB"
    );

    let stamp_input = [
        "-c",
        "IFS= read -r line; date +%s%N; printf '%s\\n' \"$line\"",
    ];
    let wait = Duration::from_millis(200);
    // The wall-clock sample precedes the monotonic baseline even if the
    // thread pauses between the readings.
    let system = SystemTime::now();
    let instant = Instant::now();
    let output = kernel
        .list_at("sh", &stamp_input, "neigh show\n", instant + wait)
        .unwrap();
    let (received, line) = output.split_once('\n').unwrap();
    let received = Duration::from_nanos(received.trim().parse().unwrap());
    let earliest = (system + wait).duration_since(UNIX_EPOCH).unwrap();
    assert!(received >= earliest, "{received:?} < {earliest:?}");
    assert_eq!(line, "neigh show\n");
    assert_eq!(children(), before, "each tool is reaped");
}
/// each inside the production envelope: 1 MiB of each stream, 30 seconds
/// from spawn and 5 seconds of reaping after a kill.
mod envelope {
    use std::io;
    use std::time::{Duration, Instant};

    use kestrike::bind::{Kernel, SysfsKernel};

    use super::children;

    /// Runs `script` under `sh -c` with `input` inside the production tool
    /// envelope, and returns its result and its duration from before the
    /// spawn.
    fn sh(script: &str, input: &str) -> (io::Result<String>, Duration) {
        let started = Instant::now();
        (
            SysfsKernel.run("sh", &["-c", script], input),
            started.elapsed(),
        )
    }

    /// The PID a stop refusal names, after checking that it records a
    /// completed reap, that the PID is no longer this thread's child and that
    /// the refusal leaves the tool's host effect unknown.
    fn reaped(error: &io::Error, bound: &str) -> u32 {
        let text = error.to_string();
        let pid: u32 = text
            .strip_prefix("tool ")
            .and_then(|rest| rest.split(' ').next())
            .and_then(|pid| pid.parse().ok())
            .unwrap_or_else(|| panic!("no PID in {text:?}"));
        assert!(text.contains(bound), "{text}");
        assert!(text.contains("killed and reaped"), "{text}");
        assert!(text.ends_with("its host effect is unknown"), "{text}");
        assert!(!children().contains(&pid), "{pid} is still a child");
        pid
    }

    /// A tool that prints exactly 1 MiB of standard output, or of standard
    /// error under a zero exit, returns its output.
    #[test]
    fn ib_tool_envelope_bounded_successful_child() {
        let (exact, _) = sh("head -c 1048576 /dev/zero", "");
        assert_eq!(exact.unwrap().len(), 1 << 20);
        let (quiet, _) = sh("head -c 1048576 /dev/zero >&2; echo done", "");
        assert_eq!(quiet.unwrap(), "done\n");
    }

    /// A tool that prints one byte past 1 MiB of standard output is killed at
    /// that byte and reaped, and the refusal is `FileTooLarge`, whatever the
    /// tool would do after.
    #[test]
    fn ib_tool_envelope_stdout_flood() {
        let (result, elapsed) = sh("head -c 1048577 /dev/zero; sleep 60", "");
        let error = result.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        reaped(&error, "standard-output bound");
        assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
    }

    /// A tool that floods standard error past 1 MiB is stopped the same way.
    #[test]
    fn ib_tool_envelope_stderr_flood() {
        let (result, elapsed) = sh("cat /dev/zero >&2", "");
        let error = result.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        reaped(&error, "standard-error bound");
        assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
    }

    /// A nonzero exit keeps its `Other` refusal carrying the tool's standard
    /// error, ahead of the short write a tool that exits without reading its
    /// input leaves, and a zero exit with its input unread refuses the short
    /// write.
    #[test]
    fn ib_tool_envelope_nonzero_exit() {
        let input = "x".repeat(1 << 20);
        let (failed, _) = sh("echo boom >&2; exit 3", &input);
        let error = failed.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert_eq!(error.to_string(), "boom\n");
        let (short, _) = sh("exec 0<&-; exit 0", &input);
        let error = short.unwrap_err();
        assert!(
            matches!(
                error.kind(),
                io::ErrorKind::BrokenPipe | io::ErrorKind::WriteZero
            ),
            "{error:?}"
        );
    }

    /// A tool that exits 5 seconds inside the 30-second deadline returns
    /// its output.
    #[test]
    fn a_tool_that_exits_inside_its_deadline_succeeds() {
        let (result, elapsed) = sh("sleep 25; echo ok", "");
        assert_eq!(result.unwrap(), "ok\n");
        assert!(elapsed >= Duration::from_secs(25), "{elapsed:?}");
    }

    /// How often this thread has blocked, its voluntary context switches,
    /// and the CPU time it has used.
    fn waits() -> (i64, Duration) {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
        // SAFETY: `usage` is writable, aligned storage for one `rusage`,
        // and a zero return means `getrusage` filled it.
        let usage = unsafe {
            assert_eq!(libc::getrusage(libc::RUSAGE_THREAD, usage.as_mut_ptr()), 0);
            usage.assume_init()
        };
        let time = |value: libc::timeval| {
            Duration::from_secs(value.tv_sec as u64) + Duration::from_micros(value.tv_usec as u64)
        };
        (usage.ru_nvcsw, time(usage.ru_utime) + time(usage.ru_stime))
    }

    #[test]
    fn a_tool_that_outlives_its_outputs_is_awaited_asleep() {
        let (blocks, cpu) = waits();
        let (result, elapsed) = sh("exec >&- 2>&-; sleep 1", "");
        let (blocked, used) = waits();
        let (blocked, used) = (blocked - blocks, used - cpu);
        assert_eq!(result.unwrap(), "");
        assert!(elapsed >= Duration::from_secs(1), "{elapsed:?}");
        assert!(blocked < 20, "the run blocked {blocked} times");
        assert!(used < Duration::from_millis(500), "the run used {used:?}");
    }

    /// A tool that exits 0 while a background child it started holds its
    /// output pipes open runs to the deadline: the run waits for its pipes
    /// to close, and the refusal comes at the deadline with the tool
    /// reaped.
    #[test]
    fn a_tool_whose_background_child_holds_its_output_runs_to_the_deadline() {
        let (result, elapsed) = sh("sleep 40 & exit 0", "");
        let error = result.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        reaped(&error, "passed its deadline");
        assert!(
            elapsed >= Duration::from_secs(30) && elapsed < Duration::from_secs(35),
            "{elapsed:?}"
        );
    }

    /// A tool that never exits is killed at the 30-second deadline and
    /// reaped, and the refusal is `TimedOut`, within the deadline and the
    /// 5-second cleanup bound.
    #[test]
    fn ib_tool_envelope_stalled_child() {
        let (result, elapsed) = sh("sleep 60", "");
        let error = result.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        reaped(&error, "passed its deadline");
        assert!(
            elapsed >= Duration::from_secs(30) && elapsed < Duration::from_secs(35),
            "{elapsed:?}"
        );
    }

    /// A tool that leaves 4 MiB of input unread and never exits fills its
    /// input pipe; the run ends at the deadline with the write pending.
    #[test]
    fn ib_tool_envelope_stdin_blockage() {
        let (result, elapsed) = sh("sleep 60", &"x".repeat(4 << 20));
        let error = result.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        reaped(&error, "passed its deadline");
        assert!(elapsed < Duration::from_secs(35), "{elapsed:?}");
    }

    /// A tool whose background child keeps the output pipes open after the
    /// tool is killed: the refusal comes at the deadline with the tool
    /// reaped while the grandchild still runs and holds the pipes.
    #[test]
    fn a_grandchild_holding_the_pipes_delays_no_refusal() {
        let (result, elapsed) = sh("sleep 40 & sleep 60", "");
        let error = result.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        reaped(&error, "passed its deadline");
        assert!(elapsed < Duration::from_secs(35), "{elapsed:?}");
    }
}
