use std::ffi::OsString;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;

use super::host::{Host, Start, started};
use super::{USAGE, answer};
use crate::environ::Environ;
use crate::fixtures::tests::script;
#[cfg(target_os = "linux")]
use crate::hardware_host::within::{BESIDE, BOUND, fifo, partner, released, returned_during};
#[cfg(target_os = "linux")]
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::text::Text;
use crate::tools::json_field::document::Stop;
#[cfg(target_os = "linux")]
use crate::tools::json_field::replay_support::with_row;
use crate::tools::json_field::replay_support::{Row, replay};

/// The tool's ending on a row's words, with the row's directory as the lane's working
/// directory, the row's `env` as its environment, the stand-ins of the row's `bin/` as the
/// commands it starts, and `{node}` and `{machine}` as the host's names, which the recorded
/// summary holds in the place of the recorder's own.
fn ended(row: &Row<'_>) -> Result<String, Stop> {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let start = |start: &Start<'_>| {
        let mut words = start.words.to_vec();
        words[0] = row.dir.join("bin").join(&words[0]).into_os_string();
        let mut environment = vec![(OsString::from("PATH"), path.clone())];
        for name in ["STABLE", "GITHUB_RUN_ID"] {
            if let Some(value) = row.env(name) {
                environment.push((OsString::from(name), OsString::from(value)));
            }
        }
        let stood_in = Start {
            words: &words,
            pinned: start.pinned,
            defaults: start.defaults,
        };
        started(row.dir, &environment, &stood_in)
    };
    let host = Host {
        top: row.dir,
        env: &|name| row.env(name).map(OsString::from),
        start: &start,
        names: &|| Ok((Text::from("{node}"), Text::from("{machine}"))),
    };
    answer(&row.words(), &host)
}

/// Each recorded row holds how the quarantine lane's inline program ended under Python 3.9.25
/// over a registry, key queries and runs that a stand-in launcher serves, with the summary, the
/// reproducer's log and the stand-in's record of its starts, and the tool ends alike and leaves
/// the same bytes in each file.
#[test]
fn each_recorded_lane_ends_as_the_program_did_and_leaves_its_files() {
    replay(include_str!("recorded.json"), ended);
}

#[test]
fn another_count_of_operands_is_refused_with_the_usage() {
    let host = Host {
        top: Path::new("."),
        env: &|_| None,
        start: &|_: &Start<'_>| panic!("a refused command line starts no command"),
        names: &|| Ok((Text::from("node"), Text::from("machine"))),
    };
    for words in [&[][..], &["evidence"], &["evidence", "summary.md", "more"]] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        assert_eq!(answer(&args, &host), Err(Stop::exit(2, USAGE)), "{words:?}");
    }
}

/// A command the lane starts reads the end of input at once, as under the inline program,
/// whose commands inherited its exhausted here-document: the lane's own standard input, an
/// open pipe here, does not reach the command.
#[test]
fn a_started_command_reads_the_end_of_input() {
    use crate::tools::json_field::replay_support::rerun_with_open_input;

    let name = "a_started_command_reads_the_end_of_input";
    if let Some(second) = rerun_with_open_input(module_path!(), name) {
        if let Err(report) = second {
            panic!("{report}");
        }
        return;
    }
    let words = ["/bin/sh", "-c", "read -r line; echo $?"].map(OsString::from);
    let environ: Environ = std::env::vars_os().collect();
    for defaults in [false, true] {
        let start = Start {
            words: &words,
            pinned: &[],
            defaults,
        };
        let ended = started(Path::new("."), &environ, &start).expect("the shell starts");
        assert_eq!((ended.code, ended.stdout.as_slice()), (0, &b"1\n"[..]));
    }
}

/// With this process's signal actions and with the default ones, `started` finds a program
/// named without a `/` along the handed `PATH`, and the program reads the handed variables with
/// the start's pinned variable set over them. Under this process's own environment, whose
/// `PATH` holds no such program, the same words start nothing.
#[test]
fn each_start_searches_the_handed_path_and_hands_its_variables_with_the_pinned_set_over_them() {
    let scratch = Scratch::new("quarantine-handed");
    script(
        &scratch.0.join("handed-probe"),
        "#!/bin/sh\nprintf '%s %s' \"$HANDED_MARK\" \"$PINNED_MARK\"\n",
    );
    assert_eq!(std::env::var_os("HANDED_MARK"), None);
    let environ: Environ = vec![
        ("PATH".into(), scratch.0.clone().into_os_string()),
        ("HANDED_MARK".into(), "handed".into()),
        ("PINNED_MARK".into(), "handed".into()),
    ];
    let own: Environ = std::env::vars_os().collect();
    let words = [OsString::from("handed-probe")];
    let pinned = [("PINNED_MARK".to_owned(), OsString::from("pinned"))];
    for defaults in [false, true] {
        let start = Start {
            words: &words,
            pinned: &pinned,
            defaults,
        };
        let ended = started(Path::new("."), &environ, &start).expect("the stand-in starts");
        assert_eq!(
            (ended.code, ended.stdout.as_slice()),
            (0, &b"handed pinned"[..]),
            "defaults {defaults}"
        );
        let missed = started(Path::new("."), &own, &start).map(|ended| ended.code);
        assert_eq!(
            missed.map_err(|error| error.kind()),
            Err(std::io::ErrorKind::NotFound),
            "defaults {defaults}"
        );
    }
}

/// A file the kernel refuses with `ENOEXEC`, an executable text without a `#!` line, fails
/// each start with that error, and its text never runs: the file's one command would make the
/// entry `ran` in the working directory.
#[cfg(target_os = "linux")]
#[test]
fn a_file_the_kernel_refuses_fails_each_start_and_its_text_never_runs() {
    let scratch = Scratch::new("quarantine-refused");
    script(&scratch.0.join("refused"), "echo ran > ran\n");
    let environ: Environ = vec![("PATH".into(), scratch.0.clone().into_os_string())];
    let words = [OsString::from("refused")];
    for defaults in [false, true] {
        let start = Start {
            words: &words,
            pinned: &[],
            defaults,
        };
        let refused = started(&scratch.0, &environ, &start).map(|ended| ended.code);
        assert_eq!(
            refused.map_err(|error| error.raw_os_error()),
            Err(Some(libc::ENOEXEC)),
            "defaults {defaults}"
        );
        let ran = scratch.0.join("ran").try_exists().expect("the entry reads");
        assert!(!ran, "defaults {defaults}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_node_named_unknown_gives_the_heading_an_empty_word() {
    use std::os::unix::process::CommandExt;

    const START: &str = "KESTRIKE_TOOLS_QUARANTINE_NAMES";
    const NAME: &str = "a_node_named_unknown_gives_the_heading_an_empty_word";
    if crate::restart::started_again(START).is_some() {
        let held = std::fs::read_to_string("/proc/sys/kernel/hostname");
        assert_eq!(held.expect("the node name reads"), "unknown\n");
        let (node, machine) = super::host::names().expect("uname answers");
        let kernel = crate::hardware_host::Kernel::read().expect("the kernel's values read");
        assert_eq!(node, "");
        assert_eq!(&machine, kernel.machine());
        assert_ne!(machine, "");
        return;
    }
    let executable = std::env::current_exe().expect("the test executable");
    let mut role = std::process::Command::new(executable);
    // SAFETY: `pre_exec` runs the hook in the forked child before `exec`; the hook must use only
    // async-signal-safe operations.
    unsafe {
        role.pre_exec(|| {
            const NODE: &[u8] = b"unknown";
            if libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWUTS) != 0
                || libc::sethostname(NODE.as_ptr().cast(), NODE.len()) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    crate::restart::rerun(role, module_path!(), NAME, START);
}

/// The recorded row whose run names an artifact record that its stand-in does not write, so a
/// case puts a record of its own at that name. The cases of the record's read build on Linux
/// alone, as the helpers they take from the host module's cases do.
#[cfg(target_os = "linux")]
const UNWRITTEN: &str = "an artifact line that names an absent file";

/// The summary's line for [`RECORD`], in the place the row's run names.
#[cfg(target_os = "linux")]
const LINE: &str = "- `storage::churn_tests::churn_replay`: executable `kestrike-0a1b` sha256 \
                    `0123456789abcdef`, 0 of 20 attempts, last `no attempt`\n";

/// A record that names an executable and no attempt.
#[cfg(target_os = "linux")]
const RECORD: &str = r#"{"executable": {"path": "/t/debug/deps/kestrike-0a1b", "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}, "attempts_requested": 20, "attempts": []}"#;

/// The summary that the row's program left, which names no executable.
#[cfg(target_os = "linux")]
fn recorded_summary(row: &Row<'_>) -> String {
    match row.row.get("written") {
        Some(Value::Object(written)) => match written.get("summary.md") {
            Some(Value::String(summary)) => summary.to_str().expect("a recorded file").to_owned(),
            other => panic!("{}: the summary is {other:?}", row.name),
        },
        other => panic!("{}: the written files are {other:?}", row.name),
    }
}

/// The path of the artifact record that the run of [`UNWRITTEN`] names, with its directory made.
#[cfg(target_os = "linux")]
fn named_record(row: &Row<'_>) -> PathBuf {
    let record = row.dir.join("evidence/reproduce/gone/artifact.json");
    std::fs::create_dir_all(record.parent().expect("a record stands in a directory"))
        .expect("the record's directory is made");
    record
}

/// An artifact record that is a FIFO gives no line of the executable, and the lane waits for no
/// writer of it: the lane ends as the row's program did over an absent record, with the same
/// summary. A read whose open waits for a writer is released by a writer the case opens, and
/// fails the case. The release waits for the pipe's path no longer than the bound of a probe: a
/// lane that has not reached its record by then leaves no reader to release.
#[cfg(target_os = "linux")]
#[test]
fn an_artifact_record_that_is_a_fifo_gives_no_line_and_its_read_waits_for_no_writer() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (ended, summary, recorded) = released(
        "the lane beside an artifact record that is a FIFO with no writer",
        move || {
            with_row(include_str!("recorded.json"), UNWRITTEN, |row| {
                let record = named_record(row);
                fifo(&record);
                sender.send(record).expect("the case takes the FIFO's path");
                let ended = ended(row).map_err(|stop| stop.stderr);
                let summary = std::fs::read_to_string(row.dir.join("summary.md"));
                (ended, summary.ok(), recorded_summary(row))
            })
        },
        move || {
            if let Ok(pipe) = receiver.recv_timeout(BOUND) {
                partner(&pipe);
            }
        },
    );
    assert_eq!(ended, Ok(String::new()));
    assert_eq!(summary, Some(recorded));
}

/// The lane reads an artifact record within the bound that the plant runner holds for the same
/// record, 16 MiB. Each record of the case is a whole record that names an executable, with
/// white space behind it, written as bytes. A record of exactly the bound gives the executable's
/// line. A record of one byte more gives none, as one that cannot be read: a read to
/// the file's end takes it for its record and writes the line.
///
/// A record of twice the bound holds the read to its length, which the summary does not show:
/// the lane's reads return the bound and one byte of the record to the thread, with [`BESIDE`]
/// for what the lane reads of the commands it starts. A read to the file's end that turns the
/// record down by its length afterwards leaves the same summary and fails there.
#[cfg(target_os = "linux")]
#[test]
fn an_artifact_record_is_read_within_its_bound_and_one_byte_past_it_gives_no_line() {
    let bound: u64 = 16 << 20;
    let lane = |length: u64| {
        with_row(include_str!("recorded.json"), UNWRITTEN, |row| {
            let record = named_record(row);
            let length = usize::try_from(length).expect("a length fits usize");
            let mut bytes = RECORD.as_bytes().to_vec();
            bytes.resize(length, b' ');
            crate::hit_gate::test_support::fitting(&record, length);
            std::fs::write(&record, bytes).expect("the record is written");
            let (ended, returned) = returned_during(|| ended(row).map_err(|stop| stop.stderr));
            assert_eq!(ended, Ok(String::new()), "{length}: the lane's ending");
            let summary = std::fs::read_to_string(row.dir.join("summary.md"));
            let recorded = recorded_summary(row);
            let added = summary
                .expect("the summary reads")
                .strip_prefix(recorded.as_str())
                .map(str::to_owned);
            (added, returned)
        })
    };
    assert_eq!(
        lane(bound).0.as_deref(),
        Some(LINE),
        "a record of the bound"
    );
    assert_eq!(
        lane(bound + 1).0.as_deref(),
        Some(""),
        "a record one byte past the bound"
    );
    let (added, returned) = lane(2 * bound);
    assert_eq!(added.as_deref(), Some(""), "a record of twice the bound");
    if let Some(returned) = returned {
        assert!(
            bound < returned && returned <= bound + 1 + BESIDE,
            "the lane's reads returned {returned} bytes beside a record of twice the bound"
        );
    }
}

/// A record that is read can end the lane: one that is JSON and no object is refused, exit 1. A
/// list of exactly the bound ends the lane so, as a list of any length did under the plain read.
/// A list of one byte more is not read: it gives no line, and the lane ends as its rows do, with
/// the summary that the row's program left. A read to the file's end takes that list for the
/// record and ends the lane at exit 1.
#[cfg(target_os = "linux")]
#[test]
fn a_record_that_is_no_object_ends_the_lane_at_its_bound_and_gives_no_line_one_byte_past_it() {
    let bound: u64 = 16 << 20;
    let lane = |length: u64| {
        with_row(include_str!("recorded.json"), UNWRITTEN, |row| {
            let record = named_record(row);
            let length = usize::try_from(length).expect("a length fits usize");
            let mut bytes = b"[]".to_vec();
            bytes.resize(length, b' ');
            crate::hit_gate::test_support::fitting(&record, length);
            std::fs::write(&record, bytes).expect("the record is written");
            let ended = ended(row).map_err(|stop| (stop.code, stop.stderr));
            let summary = std::fs::read_to_string(row.dir.join("summary.md")).ok();
            (ended, summary, recorded_summary(row))
        })
    };
    let (ended, _, _) = lane(bound);
    assert_eq!(
        ended,
        Err((1, r#"the member "executable" of a list"#.to_owned())),
        "a list of the bound"
    );
    let (ended, summary, recorded) = lane(bound + 1);
    assert_eq!(ended, Ok(String::new()), "a list one byte past the bound");
    assert_eq!(summary, Some(recorded), "a list one byte past the bound");
}
