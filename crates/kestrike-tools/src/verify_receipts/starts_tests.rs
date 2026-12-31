//! Each case runs its script with `/bin/sh`, so the script stands in for the supervisor and
//! receives the words a start hands it.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::num::NonZeroU32;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use super::starts::{AT_CLOSE, Limit, SLACK, Starts, settled, settled_under};
use crate::paths::tests::Scratch;

const BRIEF: Limit = Limit::new(NonZeroU32::new(5).unwrap(), 1 << 10);

pub(super) fn stand_in(scratch: &Scratch, body: &str) -> Starts {
    let script = scratch.0.join("supervisor");
    fs::write(&script, body).expect("the script is written");
    Starts::of(Path::new("/bin/sh"), &script)
}

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

fn refusal(starts: &Starts, limit: Limit) -> String {
    starts
        .run("judge-x", &words(&["derive"]), limit, &[])
        .expect_err("the start is refused")
        .to_string()
}

/// The supervisor receives its own name, the two limits, `--`, the tool and the tool's words, a
/// word with a space whole, and the start returns the exit code and both streams it wrote.
#[test]
fn a_start_hands_the_supervisor_the_limits_and_the_tool_s_words() {
    let scratch = Scratch::new("starts-words");
    let starts = stand_in(&scratch, "printf '[%s]' \"$@\"; echo line >&2; exit 3\n");
    let ended = starts
        .run("judge-x", &words(&["derive", "--evidence=a b"]), BRIEF, &[])
        .expect("the stand-in ends by itself");
    assert_eq!(
        String::from_utf8_lossy(ended.stdout()),
        "[bounded-start][--seconds][5][--bytes][1024][--][judge-x][derive][--evidence=a b]"
    );
    assert_eq!((ended.code(), ended.stderr()), (3, &b"line\n"[..]));
}

/// While the supervisor runs, its standard input is a pipe with a writer and no byte: `cat` on
/// it remains blocked until `timeout` terminates `cat` and returns 124. A closed pipe would end
/// `cat` with exit 0, and the supervisor would stop its tool.
#[test]
fn the_supervisor_s_standard_input_is_a_held_and_empty_pipe() {
    let scratch = Scratch::new("starts-pipe");
    let body = "test -p /dev/stdin && echo pipe; timeout 0.3 cat; echo \"cat $?\"\n";
    let ended = stand_in(&scratch, body)
        .run("judge-x", &[], BRIEF, &[])
        .expect("the stand-in ends by itself");
    assert_eq!(String::from_utf8_lossy(ended.stdout()), "pipe\ncat 124\n");
}

/// Cargo gives a test process `CARGO` and `CARGO_MANIFEST_DIR`, so the script shows one
/// inherited variable and one removed variable beside the one the start sets.
#[test]
fn a_start_sets_and_removes_the_named_variables_alone() {
    let scratch = Scratch::new("starts-environment");
    let body =
        "printf '%s|%s|%s' \"$SET\" \"${CARGO_MANIFEST_DIR-removed}\" \"${CARGO-removed}\"\n";
    let kept = std::env::var("CARGO").expect("Cargo names itself to a test process");
    let environment = [
        ("SET", Some(OsStr::new("value"))),
        ("CARGO_MANIFEST_DIR", None),
    ];
    let ended = stand_in(&scratch, body)
        .run("judge-x", &[], BRIEF, &environment)
        .expect("the stand-in ends by itself");
    assert_eq!(
        String::from_utf8_lossy(ended.stdout()),
        format!("value|removed|{kept}")
    );
}

/// When the supervisor exits with 125 and writes a `bounded-start: ` line to stderr, the crash
/// carries the reason behind that prefix. Exit 125 with any other line is the tool's own end.
#[test]
fn a_stop_the_supervisor_reports_is_a_crash_with_its_reason() {
    let scratch = Scratch::new("starts-stopped");
    let stopped = "echo 'bounded-start: the limit of 5 seconds passed' >&2; exit 125\n";
    assert_eq!(
        refusal(&stand_in(&scratch, stopped), BRIEF),
        "judge-x derive was stopped: the limit of 5 seconds passed"
    );
    let own = stand_in(&scratch, "echo 'judge-x: refused' >&2; exit 125\n");
    let ended = own.run("judge-x", &[], BRIEF, &[]).expect("the tool's end");
    assert_eq!(ended.code(), 125);
}

#[test]
fn a_signal_that_ends_the_supervisor_is_a_crash() {
    let scratch = Scratch::new("starts-signal");
    assert_eq!(
        refusal(&stand_in(&scratch, "kill -KILL $$\n"), BRIEF),
        "judge-x derive has no end: signal 9 ended its supervisor"
    );
}

#[test]
fn more_standard_output_than_the_limit_s_bytes_is_a_crash() {
    let scratch = Scratch::new("starts-bytes");
    assert_eq!(
        refusal(&stand_in(&scratch, "head -c 1025 /dev/zero\n"), BRIEF),
        "judge-x derive has no end: its supervisor passed on more than 1024 bytes"
    );
    let within = stand_in(&scratch, "head -c 1024 /dev/zero\n");
    let ended = within.run("judge-x", &[], BRIEF, &[]).expect("the bound");
    assert_eq!(ended.stdout().len(), 1024);
}

/// An unreaped child retains its `/proc/<pid>` entry, so the entry's disappearance confirms
/// reaping.
#[test]
fn a_supervisor_that_outlives_the_limit_and_the_slack_is_killed_and_reaped() {
    let scratch = Scratch::new("starts-outlives");
    let starts = stand_in(&scratch, "echo $$ > \"$0.pid\"; exec sleep 600\n");
    let second = Limit::new(NonZeroU32::new(1).unwrap(), 1 << 10);
    assert_eq!(
        refusal(&starts, second),
        format!(
            "judge-x derive ran past its 1 s and its supervisor past {slack} s more; its \
             supervisor ended at a SIGKILL {slack} s behind that close",
            slack = SLACK.as_secs()
        )
    );
    let recorded = fs::read_to_string(scratch.0.join("supervisor.pid")).expect("the id");
    let process = Path::new("/proc").join(recorded.trim());
    assert!(recorded.trim().parse::<u32>().is_ok() && !process.exists());
}

/// This supervisor starts a tool as the leader of a session of its own and then stops itself, so
/// it reads no close of its standard input. The start kills the tool's group ahead of the
/// supervisor, so within [`SLACK`] of the start's end the tool's `/proc/<pid>/stat` is gone or
/// names a zombie, and the crash says that the supervisor ended at the SIGKILL.
#[test]
fn a_supervisor_killed_past_the_slack_leaves_no_tool_running() {
    let scratch = Scratch::new("starts-tool");
    let script = "setsid sleep 600 &\necho $! > \"$0.tool\"\nkill -STOP $$\n";
    let starts = stand_in(&scratch, script);
    let second = Limit::new(NonZeroU32::new(1).unwrap(), 1 << 10);
    assert_eq!(
        refusal(&starts, second),
        format!(
            "judge-x derive ran past its 1 s and its supervisor past {slack} s more; its \
             supervisor ended at a SIGKILL {slack} s behind that close",
            slack = SLACK.as_secs()
        )
    );
    let tool = fs::read_to_string(scratch.0.join("supervisor.tool")).expect("the tool's id");
    let stat = Path::new("/proc").join(tool.trim()).join("stat");
    let runs = || {
        fs::read_to_string(&stat).is_ok_and(|stat| {
            let state = stat.rsplit_once(") ").map(|(_, rest)| &rest[..1]);
            state != Some("Z")
        })
    };
    let began = Instant::now();
    while runs() && began.elapsed() < SLACK {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(tool.trim().parse::<u32>().is_ok() && !runs(), "{tool}");
}

/// A process that runs does not read as stopped inside the bound, so a start sends its children
/// no signal: this test process reads as running for the whole bound, and a bound of zero
/// seconds takes one reading.
#[test]
fn a_running_process_does_not_read_as_stopped_inside_the_bound() {
    let began = Instant::now();
    let bound = Duration::from_millis(200);
    assert_eq!(settled(std::process::id(), bound).ok(), Some(false));
    assert!(began.elapsed() >= bound, "{:?}", began.elapsed());
    assert_eq!(
        settled(std::process::id(), Duration::ZERO).ok(),
        Some(false)
    );
}

/// A thread reads as stopped by the state `T`, `Z` or `X` behind its command's closing
/// parenthesis, a parenthesis inside the command included, and by an absent record. A record
/// with another state, with no closing parenthesis, or that is a directory and so cannot be
/// read, reads as a thread that runs.
#[test]
fn a_thread_reads_as_stopped_by_its_state_or_an_absent_record_alone() {
    let scratch = Scratch::new("starts-settled");
    let reads = |records: &[Option<&str>]| {
        let tasks = scratch.0.join("task");
        let _ = fs::remove_dir_all(&tasks);
        for (thread, record) in records.iter().enumerate() {
            let thread = tasks.join(thread.to_string());
            fs::create_dir_all(&thread).expect("the thread's directory");
            match record {
                Some("") => fs::create_dir(thread.join("stat")).expect("a directory"),
                Some(record) => fs::write(thread.join("stat"), record).expect("the record"),
                None => {}
            }
        }
        settled_under(&tasks, Duration::ZERO).ok()
    };
    assert_eq!(
        reads(&[Some("7 (sh) T 1 7"), Some("8 (a) b) Z 1"), None]),
        Some(true)
    );
    assert_eq!(reads(&[Some("7 (sh) X 1 7")]), Some(true));
    for record in ["7 (sh) S 1 7", "7 (sh) R 1 7", "7 sh T 1 7", "T", ""] {
        let mixed = [Some("7 (sh) T 1 7"), Some(record)];
        assert_eq!(reads(&mixed), Some(false), "{record:?}");
    }
    assert_eq!(
        settled_under(&scratch.0.join("absent"), Duration::ZERO).ok(),
        None
    );
}

/// At the end of the wait the start closes the supervisor's standard input and waits for the
/// supervisor's exit. This supervisor writes `closed` once `cat` reads that end, so the file
/// shows that the close reached a running supervisor, and the start returns at the supervisor's
/// exit, inside the [`SLACK`] it would wait before a SIGKILL.
#[test]
fn a_supervisor_past_the_slack_gets_the_close_of_its_standard_input_before_any_kill() {
    let scratch = Scratch::new("starts-close");
    let starts = stand_in(&scratch, "cat > /dev/null; echo closed > \"$0.closed\"\n");
    let second = Limit::new(NonZeroU32::new(1).unwrap(), 1 << 10);
    let began = Instant::now();
    assert_eq!(
        refusal(&starts, second),
        format!(
            "judge-x derive ran past its 1 s and its supervisor past {} s more{AT_CLOSE}",
            SLACK.as_secs()
        )
    );
    let took = began.elapsed();
    assert!(
        took < Duration::from_secs(1) + SLACK + SLACK / 2,
        "{took:?}"
    );
    let closed = fs::read_to_string(scratch.0.join("supervisor.closed")).expect("the file");
    assert_eq!(closed, "closed\n");
}

#[test]
fn an_image_that_cannot_be_started_is_a_crash() {
    let scratch = Scratch::new("starts-image");
    let starts = Starts::of(&scratch.0.join("absent"), &scratch.0);
    let crash = refusal(&starts, BRIEF);
    assert!(
        crash.starts_with("judge-x derive cannot start: "),
        "{crash}"
    );
}

#[test]
fn output_takes_exit_0_with_an_empty_standard_error_alone() {
    let scratch = Scratch::new("starts-output");
    let output = |body: &str| {
        stand_in(&scratch, body)
            .output("judge-x", &words(&["cases"]), BRIEF, &[])
            .map_err(|crash| crash.to_string())
    };
    assert_eq!(output("echo one\n"), Ok(b"one\n".to_vec()));
    assert_eq!(
        output("echo one; echo \"it's late\" >&2\n"),
        Err("judge-x cases ended with exit 0 and standard error \"it's late\\n\"".to_owned())
    );
    assert_eq!(
        output("echo one; exit 2\n"),
        Err("judge-x cases ended with exit 2 and standard error ''".to_owned())
    );
}

/// The variable under which the case below runs its start, in a process of its own.
const HANDED: &str = "KESTRIKE_STARTS_HANDED";

/// A start hands the supervisor, and so the tool, no variable that points Git at another
/// repository, work tree, index or object store and no name of a shell's start-up file, and
/// sets off each target of Git's second tracing that the process leaves unset or empty; a
/// target that the process names stays the caller's. A start reads its own process's
/// environment, so the case runs itself in a process that holds the five repository
/// variables and the two start-up files with a caller's place, one target of the tracing as
/// a file, one empty and one unset, and the stand-in supervisor prints what it was handed. A
/// start that hands the process's environment on as it stands prints the caller's place
/// seven times and leaves two targets as they stood.
#[test]
fn a_start_hands_on_no_repository_variable_no_start_up_file_and_no_open_trace_target() {
    let places = [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "BASH_ENV",
        "ENV",
    ];
    if std::env::var_os(HANDED).is_none() {
        let mut again = Command::new(std::env::current_exe().expect("the test executable"));
        again.args([
            "--exact",
            "verify_receipts::starts_tests::a_start_hands_on_no_repository_variable_no_start_up_file_and_no_open_trace_target",
            "--test-threads=1",
        ]);
        again.env(HANDED, "1");
        again.envs(places.map(|name| (name, "/a/caller/place")));
        again.env("GIT_TRACE2_EVENT", "/a/caller/trace");
        again.env("GIT_TRACE2_PERF", "").env_remove("GIT_TRACE2");
        let ended = again.output().expect("the case starts itself");
        let shown = String::from_utf8_lossy(&ended.stdout);
        assert!(ended.status.success(), "{shown}");
        assert!(shown.contains("test result: ok. 1 passed;"), "{shown}");
        return;
    }
    let scratch = Scratch::new("starts-handed");
    let shown = places.map(|name| format!("\"${{{name}-removed}}\""));
    let body = format!(
        "printf '%s|' {} \"${{GIT_TRACE2-unset}}\" \"${{GIT_TRACE2_EVENT-unset}}\" \"${{GIT_TRACE2_PERF-unset}}\"\n",
        shown.join(" ")
    );
    let ended = stand_in(&scratch, &body)
        .run("judge-x", &[], BRIEF, &[])
        .expect("the stand-in ends by itself");
    assert_eq!(
        String::from_utf8_lossy(ended.stdout()),
        format!("{}0|/a/caller/trace|0|", "removed|".repeat(7))
    );
}
