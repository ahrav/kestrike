//! `SysfsKernel` starts, feeds, finishes and reaps the host's tools. These tests
//! spawn processes, so they run in their own test process: a child between
//! its clone and its exec holds copies of every open descriptor, including
//! any lock another test in the same process is about to release.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]
#![allow(
    clippy::disallowed_methods,
    reason = "these integration tests exercise host processes and their deadlines"
)]

use std::cell::{Cell, RefCell};
use std::fs;
use std::io::{self, Read};
use std::net::Ipv4Addr;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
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
/// past the runner's 1 MiB. The tool prints one byte more than 1 MiB.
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

/// Each process of a settled listing run given a standard-output bound of
/// its own captures up to that bound, where a process of a settled
/// listing run given none is stopped at the first byte past the runner's
/// 1 MiB, and so does each process of a settled run of a route dump. The
/// tool prints one byte more than 1 MiB for its one command, each byte a
/// zero: a listing of that length, and no dump, so the dump's run within
/// 2 MiB ends at the read of its first message and the one within 1 MiB
/// at the bound.
#[test]
fn a_settled_listing_run_within_a_bound_of_its_own_returns_output_past_the_runner_s_bound() {
    const PRINTED: usize = (1 << 20) + 1;
    let args = ["-c", "1048577"];
    let length = |started: io::Result<Box<dyn Started + '_>>| {
        started
            .and_then(|started| started.feed("/dev/zero\n").finish())
            .map(|output| output.len())
            .map_err(|error| error.kind())
    };
    let before = children();
    assert_eq!(
        [
            length(SysfsKernel.start_settled_listing("head", &args, None)),
            length(SysfsKernel.start_settled_listing_within("head", &args, 1 << 20)),
            length(SysfsKernel.start_settled_listing_within("head", &args, 2 << 20)),
        ],
        [
            Err(io::ErrorKind::FileTooLarge),
            Err(io::ErrorKind::FileTooLarge),
            Ok(PRINTED),
        ]
    );
    assert_eq!(
        [
            length(SysfsKernel.start_settled_dump("head", &args, 1 << 20)),
            length(SysfsKernel.start_settled_dump("head", &args, 2 << 20)),
        ],
        [
            Err(io::ErrorKind::FileTooLarge),
            Err(io::ErrorKind::InvalidData),
        ],
        "a route dump"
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

/// A caller may read the standard error of a failed listing run as the
/// run's answer to its whole input, as a neighbor read's keyed lookups
/// are read, so that text stands only behind an input written whole. The
/// tool closes its standard input with most of 1 MiB of input unread,
/// prints the two lines `ip` prints for one absent proxy entry and exits
/// with a failure. Each of the four listing forms answers with the
/// write's error, and none with `Other`: a runner that answered a failed
/// listing run with its text ahead of the short input would hand a caller
/// the answer to an input the tool never read. Each form for every other
/// run answers `Other` with the text, as it did. The control reads its
/// whole input and fails the same way: each listing form answers `Other`
/// with the whole text.
#[test]
fn a_failed_listing_run_whose_input_was_left_short_answers_with_the_write_s_error() {
    const SAID: &str = "Error: Proxy neighbour entry not found.\nCommand failed -:1\n";
    let said = "printf '%s\n' 'Error: Proxy neighbour entry not found.' 'Command failed -:1' >&2";
    let short = format!("exec 0<&-; {said}; exit 1");
    let whole = format!("cat > /dev/null; {said}; exit 1");
    let input = "neigh get proxy 10.0.1.9 dev ens6\n".repeat(1 << 15);
    let kernel = SysfsKernel;
    let before = children();
    let answers = |script: &str| {
        let args = ["-c", script];
        let now = Instant::now();
        let end = |run: io::Result<String>| {
            let error = run.expect_err("the tool exits with a failure");
            match error.kind() {
                io::ErrorKind::BrokenPipe | io::ErrorKind::WriteZero => "short".to_owned(),
                io::ErrorKind::Other => error.to_string(),
                other => format!("{other:?}"),
            }
        };
        let listings = [
            kernel.list("sh", &args, &input),
            kernel.list_within("sh", &args, &input, 1 << 20),
            kernel.list_at("sh", &args, &input, now),
            (kernel.start_listing("sh", &args, None)).and_then(|run| run.feed(&input).finish()),
        ];
        let others = [
            kernel.run("sh", &args, &input),
            kernel.run_within("sh", &args, &input, 1 << 20),
            kernel.run_at("sh", &args, &input, now),
            (kernel.start("sh", &args)).and_then(|run| run.feed(&input).finish()),
        ];
        (listings.map(end), others.map(end))
    };
    assert_eq!(
        [answers(&short), answers(&whole)],
        [
            (
                ["short"; 4].map(str::to_owned),
                [SAID; 4].map(str::to_owned)
            ),
            ([SAID; 4].map(str::to_owned), [SAID; 4].map(str::to_owned)),
        ],
        "(the four listing forms, the four forms for every other run) for a tool that leaves its \
         input unread and for one that reads it whole"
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
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    // A directory that this case alone made, so no entry of another process stands in it.
    let scratch = scratch::own_dir(&scratch::temp_base(owner), "settled-runs", 0o700);
    let before = children();
    let read = |failing: &str, run: &str| {
        let noted = scratch.join(format!("{failing}-{run}"));
        let path = noted.to_str().expect("premise: the scratch path is UTF-8");
        let args = ["-c", COUNTED, "ip", path, run, failing, "-batch", "-"];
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

/// A settled listing run starts a program that holds no `-batch -` once
/// for each command of its input, the command's words behind the
/// program's arguments and nothing on its standard input, and a run's
/// output is those processes' outputs in the commands' order. The
/// stand-in notes its start, prints its arguments behind the notes' path
/// and then the count of bytes its standard input held. Fed a capture's
/// three IPv4 commands it is started three times a run, six times for
/// the two runs that settle, none of them at the settled run's own
/// start, and each start reads an empty input. A runner that fed the
/// commands to one process would print one line of arguments and the
/// input's length.
///
/// A process that fails ends the read, and none is started behind it:
/// with the second command failing, the read fails behind two starts.
///
/// The same stand-in under arguments that end in `-batch -` is one
/// process a run, started with the settled run and fed the whole input,
/// as a capture's IPv6 program is.
///
/// A run of a program with no batch that is dropped ahead of its feed, or
/// behind its feed and ahead of its finish, has started no process.
#[test]
fn a_settled_listing_run_of_a_program_with_no_batch_starts_one_process_a_command() {
    const ARGUMENTS: &str = "echo run >> \"$1\"; shift; \
         case \"$*\" in *fail*) exit 3 ;; esac; \
         printf '%s|' \"$@\"; echo; fed=$(cat; echo x); echo \"$(( ${#fed} - 1 ))\"";
    const COMMANDS: &str = "route show table all dev ens6 \nroute show table all \nrule show \n";
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    // A directory that this case alone made, so no entry of another process stands in it.
    let scratch = scratch::own_dir(&scratch::temp_base(owner), "settled-commands", 0o700);
    let before = children();
    let read = |name: &str, options: &[&str], input: &str| {
        let noted = scratch.join(name);
        let path = noted.to_str().expect("premise: the scratch path is UTF-8");
        let args: Vec<&str> = ["-c", ARGUMENTS, "ip", path]
            .into_iter()
            .chain(options.iter().copied())
            .collect();
        let started = (SysfsKernel.start_settled_listing("sh", &args, None))
            .expect("premise: the settled run starts");
        let at_the_start = children().len() - before.len();
        let answer = started.feed(input).finish().map_err(|error| error.kind());
        (at_the_start, answer, noted_runs(&noted))
    };
    let one = "-4|-o|route|show|table|all|dev|ens6|\n0\n\
               -4|-o|route|show|table|all|\n0\n\
               -4|-o|rule|show|\n0\n";
    assert_eq!(
        read("commands", &["-4", "-o"], COMMANDS),
        (0, Ok(one.to_owned()), Some(6)),
        "a program with no batch: (processes behind the start, the answer, the tool's starts)"
    );
    assert_eq!(
        read(
            "failing",
            &["-4", "-o"],
            "route show \nrule fail \nrule show \n"
        ),
        (0, Err(io::ErrorKind::Other), Some(2)),
        "a second command that fails: (processes behind the start, the answer, the tool's starts)"
    );
    let batch = format!("-6|-batch|-|\n{}\n", COMMANDS.len());
    assert_eq!(
        read("batch", &["-6", "-batch", "-"], COMMANDS),
        (1, Ok(batch), Some(2)),
        "a batch: (processes behind the start, the answer, the tool's starts)"
    );
    for fed in [false, true] {
        let noted = scratch.join(format!("dropped-{fed}"));
        let path = noted.to_str().expect("premise: the scratch path is UTF-8");
        let args = ["-c", ARGUMENTS, "ip", path, "-4", "-o"];
        let started = (SysfsKernel.start_settled_listing("sh", &args, None))
            .expect("premise: the settled run starts");
        match fed {
            true => drop(started.feed(COMMANDS)),
            false => drop(started),
        }
        assert_eq!(
            (children() == before, noted_runs(&noted)),
            (true, None),
            "a run dropped unfinished, fed {fed}: (no process is left, the tool's starts)"
        );
    }
    assert_eq!(children(), before, "each tool is reaped");
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

/// The processes of a settled listing run that takes one command a process
/// share one deadline, the runner's 30 seconds for a tool, counted from
/// the settled run's start. The first command's process here sleeps 20
/// seconds and ends well; the second would stay for a minute. The read
/// ends as timed out some 30 seconds behind its start, behind two starts,
/// with no process left. A runner that gave each process a deadline of
/// its own would wait the second one's 30 seconds behind the first one's
/// 20 and end near 50.
#[test]
fn the_processes_of_a_settled_listing_run_share_one_deadline() {
    const SLEEPS: &str = "echo run >> \"$1\"; shift; \
         case \"$*\" in *slow*) sleep 20 ;; *) exec sleep 60 ;; esac";
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    let scratch = scratch::own_dir(&scratch::temp_base(owner), "settled-deadline", 0o700);
    let noted = scratch.join("starts");
    let path = noted.to_str().expect("premise: the scratch path is UTF-8");
    let before = children();
    let from = Instant::now();
    let answer = (SysfsKernel.start_settled_listing("sh", &["-c", SLEEPS, "ip", path], None))
        .and_then(|started| started.feed("slow\nstay\n").finish())
        .map_err(|error| error.kind());
    let took = from.elapsed();
    assert_eq!(
        (answer, noted_runs(&noted)),
        (Err(io::ErrorKind::TimedOut), Some(2)),
        "(the answer, the tool's starts)"
    );
    assert!(
        took >= Duration::from_secs(29) && took < Duration::from_secs(45),
        "the read took {took:?}: its second process has to end by the deadline of the settled run"
    );
    assert_eq!(children(), before, "each tool is reaped");
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

/// The runs a tool noted in the file `noted`, one record `run` and a newline for each, or `None`
/// where no file stands there. The file is opened without blocking and has to be a regular file.
/// Six records, the most runs a settled listing run takes, and one byte more are read of it, so a
/// seventh record fails the case, as a record other than `run` does.
fn noted_runs(noted: &Path) -> Option<usize> {
    let opened = (fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_NONBLOCK)
        .open(noted);
    let notes = match opened {
        Ok(notes) => notes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => panic!("the run notes {}: {error}", noted.display()),
    };
    let status = notes.metadata().expect("the status of the run notes");
    assert!(status.is_file(), "{} is no regular file", noted.display());
    let mut records = String::new();
    (notes.take(6 * 4 + 1).read_to_string(&mut records)).expect("the run notes are read");
    let records: Vec<&str> = records.split_inclusive('\n').collect();
    assert!(
        records.iter().all(|record| *record == "run\n"),
        "{} holds a record other than `run`, or more than six: {records:?}",
        noted.display()
    );
    Some(records.len())
}

/// The bytes that wait unread in the pipe the process `pid` has as its standard input.
fn unread_input(pid: u32) -> usize {
    let pipe = (fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_NONBLOCK)
        .open(format!("/proc/{pid}/fd/0"))
        .expect("the tool's standard input opens");
    let mut waiting: libc::c_int = 0;
    // SAFETY: `FIONREAD` stores one `c_int` through its argument, which points at `waiting` for the
    // whole call, and `pipe` holds the descriptor open across it.
    let answered = unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &raw mut waiting) };
    assert_eq!(answered, 0, "FIONREAD: {}", io::Error::last_os_error());
    usize::try_from(waiting).expect("a count of bytes")
}

/// A settled listing run of the tool runner takes the readings of its
/// census itself: none for an input of zero bytes, one in its feed for any
/// other input, ahead of that input's first byte, and one behind each run,
/// once the run has ended. The tool here, `sh`, notes each
/// of its runs in a file of a directory that this case alone made
/// (`scratch::own_dir`), so no note of another process or of an earlier
/// run stands in its counts, reads its input and prints nothing, so an empty
/// output stands beside an input that is not empty. The census is a
/// closure that counts its calls and answers each by its place.
///
/// An input of zero bytes settles behind two runs with no reading, though
/// each reading would fail. An input of one newline is blank and not
/// empty, and takes its readings as a command does. Under a still census
/// a command settles behind
/// two runs and three readings, the first of them taken by the feed's
/// return: that count tells a reading in the feed from one in the finish.
/// The row `order` tells the order of the readings against the tool's
/// input and its end. Its tool holds its read of the input until a gate
/// file stands. The first reading finds no byte waiting in the held
/// tool's input pipe (`FIONREAD`) and then makes the gate file; a runner
/// that fed the run ahead of that reading would leave the command's bytes
/// waiting there. Each later reading finds none of this thread's children
/// left and as many runs noted as its place among those readings, one and
/// then two. The tool notes a run ahead of its read of the input, so the
/// run a reading follows has started, and with no child left that run has
/// ended and was reaped and the next has not started. A runner that took
/// a run's closing reading ahead of the run's end would find the tool
/// among the children, and one that took it ahead of the run's start
/// would find one run too few noted. A
/// reading that fails, as the first, the second or the third, ends the
/// read with the closure's own error and is the last one taken. Behind
/// the first the fed run is left to its drop, which may come ahead of
/// the tool's note of its run, so a file of no note counts as no run in
/// that row alone. That row's tool stays alive behind its read of the
/// input for longer than a run's 30 s: the feed and the finish return
/// inside 10 s together, counted from behind the tool's start, with the
/// closure's error and no child left, where a runner that waited for
/// its tool in either of the two would return at the tool's deadline.
/// Behind a later reading
/// that fails no further run
/// starts. Where one count alone differs from the second run's reading
/// on, each of the seven in turn, that run does not count and the read
/// settles behind three runs and four readings: the runner compares the
/// whole reading it is given. A runner that left a count out would settle
/// behind two.
#[test]
fn a_settled_listing_run_takes_its_census_in_its_feed_and_behind_each_run() {
    const QUIET: &str = "echo run >> \"$1\"; cat > /dev/null";
    // Holds its read of the input until the file its second argument names stands.
    const GATED: &str =
        "echo run >> \"$1\"; while [ ! -e \"$2\" ]; do sleep 0.01; done; cat > /dev/null";
    // Stays alive behind its read of the input, past a run's deadline.
    const STAYING: &str = "echo run >> \"$1\"; cat > /dev/null; exec sleep 60";
    const STILL: [u32; 7] = [3, 2, 0, 2, 0, 0, 0];
    // What a read showed: the readings taken by the feed's return, the answer, the readings taken
    // in all and the tool's runs, `None` where the tool's file of notes does not stand.
    type Shown = (usize, Result<String, io::ErrorKind>, usize, Option<usize>);
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    let scratch = scratch::own_dir(&scratch::temp_base(owner), "settled-census", 0o700);
    let gate = scratch.join("gate");
    let before = children();
    let failed = || io::Error::from(io::ErrorKind::ConnectionReset);
    // How long the feed and the finish of the last read took together, from behind the tool's
    // start.
    let finished = Cell::new(Duration::ZERO);
    let read =
        |tool: &str, name: &str, input: &str, reading: &dyn Fn(usize) -> io::Result<[u32; 7]>| {
            let noted = scratch.join(name);
            let path = noted.to_str().expect("premise: the scratch path is UTF-8");
            let gate = gate.to_str().expect("premise: the scratch path is UTF-8");
            let taken = Cell::new(0);
            let census: Box<Census<'_>> = Box::new(|| {
                taken.set(taken.get() + 1);
                reading(taken.get() - 1)
            });
            let kernel = SysfsKernel;
            let args = ["-c", tool, "ip", path, gate, "-batch", "-"];
            let started = (kernel.start_settled_listing("sh", &args, Some(census)))
                .expect("premise: the tool starts");
            let from = Instant::now();
            let fed = started.feed(input);
            let by_the_feed = taken.get();
            let answer = fed.finish().map_err(|error| error.kind());
            finished.set(from.elapsed());
            (by_the_feed, answer, taken.get(), noted_runs(&noted))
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
    let (by_the_feed, answer, taken, runs) = read(STAYING, "feed", "route show\n", &fails_at(0));
    assert_eq!(
        (by_the_feed, answer, taken, runs.unwrap_or(0) <= 1),
        (1, reset.clone(), 1, true),
        "a reading that fails in the feed: {runs:?} runs"
    );
    assert!(
        finished.get() < Duration::from_secs(10),
        "a reading that fails in the feed: the feed and the finish took {:?} beside a tool that \
         stays alive",
        finished.get()
    );
    assert_eq!(
        children(),
        before,
        "a reading that fails in the feed: the tool that stays alive is reaped"
    );
    let shown: [Shown; 5] = [
        read(QUIET, "empty", "", &|_| Err(failed())),
        read(QUIET, "blank", "\n", &|_| Ok(STILL)),
        read(QUIET, "still", "route show\n", &|_| Ok(STILL)),
        read(QUIET, "first", "route show\n", &fails_at(1)),
        read(QUIET, "second", "route show\n", &fails_at(2)),
    ];
    assert_eq!(
        shown,
        [
            (0, quiet(), 0, Some(2)),
            (1, quiet(), 3, Some(2)),
            (1, quiet(), 3, Some(2)),
            (1, reset.clone(), 2, Some(1)),
            (1, reset, 3, Some(2)),
        ],
        "(the readings by the feed's return, the answer, the readings in all, the tool's runs) \
         for an input of zero bytes, an input of one newline, a still census, and a reading that \
         fails behind the first and behind the second run"
    );
    // The bytes that waited in the held tool's input at the first reading, and at each later
    // reading this thread's children and the runs the tool has noted.
    let (waiting, left) = (Cell::new(None), RefCell::new(Vec::new()));
    let ordered = |at: usize| {
        if at == 0 {
            let started: Vec<u32> = (children().into_iter())
                .filter(|pid| !before.contains(pid))
                .collect();
            let [tool] = started[..] else {
                panic!("premise: one tool stands started at the first reading: {started:?}");
            };
            waiting.set(Some(unread_input(tool)));
            fs::write(&gate, "").expect("premise: the gate file is made");
        } else {
            let noted = noted_runs(&scratch.join("order"));
            left.borrow_mut().push((children(), noted));
        }
        Ok(STILL)
    };
    assert_eq!(
        (
            read(GATED, "order", "route show\n", &ordered),
            waiting.get(),
            left.take()
        ),
        (
            (1, quiet(), 3, Some(2)),
            Some(0),
            vec![(before.clone(), Some(1)), (before.clone(), Some(2))]
        ),
        "(what the read showed, the bytes that waited in the held tool's input at the first \
         reading, this thread's children and the tool's noted runs at the reading behind each \
         run)"
    );
    for place in 0..STILL.len() {
        let moved = |at: usize| {
            let mut reading = STILL;
            reading[place] += u32::from(at >= 2);
            Ok(reading)
        };
        assert_eq!(
            read(QUIET, &format!("moved-{place}"), "route show\n", &moved),
            (1, quiet(), 4, Some(3)),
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
