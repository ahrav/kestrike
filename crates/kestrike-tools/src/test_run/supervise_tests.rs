//! The cases start their children through `supervised`; those that check a child's state pin it
//! through the `held` hook first. The standing cases run host commands from `/usr/bin` and `/bin`
//! with `out` and `err` in each case's scratch directory. The cases of a program with no interpreter
//! line, of the `PATH` search and of the script operand write or link their own program under the
//! scratch directory and start it there, so they need a temporary directory that permits execution;
//! the run case's output files stand in its run directory.
//!
//! The role cases start the test executable again through `in_role`, and one role starts a plain
//! `cat` beside its supervised one. The `concluded` rows supply the wait's and the stop's results
//! directly.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::fs::File;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::{GRACE, Supervised, concluded, supervised};
use crate::environ::Environ;
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::process::{GroupStopped, Interrupt, Leader};
use crate::process_support::{Pinned, marker};
use crate::restart::{Start, started_again};
use crate::test_run::run::made;
use crate::test_run::{Host, REJECTED, Request, Run, Stop, build};
use crate::text::{Text, text};

const TOKEN: &str = "TEST_RUN_SUPERVISE_TOKEN";
const LIMIT: Duration = Duration::from_secs(60);

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

fn environ(scratch: &Scratch) -> Environ {
    vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        (TOKEN.into(), scratch.0.clone().into_os_string()),
    ]
}

fn supervise_in(
    scratch: &Scratch,
    interrupt: &Interrupt,
    argv: &[OsString],
    held: &mut dyn FnMut(&Child),
) -> Result<Supervised, Stop> {
    supervised(
        interrupt,
        argv,
        &scratch.0.join("out"),
        &scratch.0.join("err"),
        Some(&scratch.0),
        &environ(scratch),
        held,
    )
}

fn exited(outcome: Result<Supervised, Stop>) -> i32 {
    match outcome {
        Ok(Supervised::Exited(status)) => status,
        other => panic!("the child exits, not {other:?}"),
    }
}

/// `ends` polls `pinned` until it has ended or [`LIMIT`] passes, since the group's SIGKILL returns
/// before its target exits.
fn ends(pinned: &Pinned) -> bool {
    let begun = Instant::now();
    while !pinned.ended() {
        if begun.elapsed() >= LIMIT {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
    true
}

fn published(path: &Path) -> libc::pid_t {
    let begun = Instant::now();
    loop {
        if let Ok(bytes) = marker(path) {
            return String::from_utf8(bytes)
                .expect("an id is UTF-8")
                .trim()
                .parse()
                .expect("an id is a number");
        }
        assert!(begun.elapsed() < LIMIT, "{} is published", path.display());
        thread::sleep(Duration::from_millis(10));
    }
}

/// The leader publishes the grandchild's PID so the hook can pin the running grandchild before writing
/// `go` to release the leader. After the leader exits, `supervised` stops the grandchild and reaps the
/// leader before returning.
#[test]
fn supervise_sweeps_the_group_while_the_child_is_still_registered() {
    let scratch = Scratch::new("test-run-sweep");
    let script = "/usr/bin/sleep 120 </dev/null >/dev/null 2>&1 & echo $! > grandchild.staged && \
                  /usr/bin/mv grandchild.staged grandchild.pid; n=0; while [ ! -e go ] && [ $n -lt 6000 ]; \
                  do /usr/bin/sleep 0.01; n=$((n + 1)); done";
    let mut pinned = None;
    let outcome = supervise_in(
        &scratch,
        &Interrupt::new(),
        &words(&["/bin/sh", "-c", script]),
        &mut |child| {
            let leader = Pinned::child(child);
            let pid = published(&scratch.0.join("grandchild.pid"));
            let grandchild = Pinned::carrying(pid, TOKEN, scratch.0.as_os_str())
                .expect("the grandchild is pinned");
            assert!(!grandchild.ended(), "the grandchild runs before the stop");
            fs::write(scratch.0.join("go"), "").expect("the leader is let go");
            pinned = Some((leader, grandchild));
        },
    );
    assert_eq!(exited(outcome), 0);
    let (leader, grandchild) = pinned.expect("the hook ran");
    assert!(ends(&grandchild), "the stop ended the grandchild");
    assert!(leader.reaped(), "supervise reaped the leader");
}

/// The hook records SIGTERM once it holds the running child. The refusal returns within [`LIMIT`] of the
/// record, a tenth of the child's sleep, so the stop ends the child ahead of its own exit.
#[test]
fn an_interruption_during_the_spawn_still_stops_the_command() {
    let scratch = Scratch::new("test-run-spawn");
    let interrupt = Interrupt::new();
    let mut pinned = None;
    let outcome = supervise_in(
        &scratch,
        &interrupt,
        &words(&["/usr/bin/sleep", "600"]),
        &mut |child| {
            let held = Pinned::child(child);
            assert!(!held.ended(), "the child runs once it is held");
            assert_eq!(interrupt.recorded(), None, "no signal stands at the spawn");
            interrupt.record(libc::SIGTERM);
            pinned = Some((held, Instant::now()));
        },
    );
    assert_eq!(
        outcome.map(drop),
        Err(Stop::Refused {
            code: 5,
            reason: Text::from("interrupted by signal 15")
        })
    );
    let (held, recorded) = pinned.expect("the hook ran");
    assert!(
        recorded.elapsed() < LIMIT,
        "the refusal returns within {LIMIT:?} of the record"
    );
    assert!(held.reaped(), "the stop ended and reaped the child");
}

/// The record holds SIGTERM when the call begins. The child starts, the hook holds it running, and the
/// refusal returns within [`LIMIT`] of the record, a tenth of the child's sleep, with the child reaped.
#[test]
fn a_signal_recorded_ahead_of_the_call_starts_the_child_and_stops_it() {
    let scratch = Scratch::new("test-run-ahead");
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let recorded = Instant::now();
    let mut pinned = None;
    let outcome = supervise_in(
        &scratch,
        &interrupt,
        &words(&["/usr/bin/sleep", "600"]),
        &mut |child| {
            let held = Pinned::child(child);
            assert!(!held.ended(), "the child runs once it is held");
            pinned = Some(held);
        },
    );
    assert_eq!(
        outcome.map(drop),
        Err(Stop::Refused {
            code: 5,
            reason: Text::from("interrupted by signal 15")
        })
    );
    assert!(
        recorded.elapsed() < LIMIT,
        "the refusal returns within {LIMIT:?} of the record"
    );
    let held = pinned.expect("the hook ran");
    assert!(held.reaped(), "the stop ended and reaped the child");
}

#[test]
fn a_leader_ended_by_a_signal_gives_the_negated_number() {
    let scratch = Scratch::new("test-run-killed");
    let outcome = supervise_in(
        &scratch,
        &Interrupt::new(),
        &words(&["/bin/sh", "-c", "kill -KILL $$"]),
        &mut |_| (),
    );
    assert_eq!(exited(outcome), -libc::SIGKILL);
}

#[test]
fn an_environment_name_that_holds_an_equals_sign_starts_nothing() {
    let scratch = Scratch::new("test-run-equals");
    for (name, starts) in [("A=B", false), ("A", true)] {
        let mut started = false;
        let outcome = supervised(
            &Interrupt::new(),
            &words(&["/usr/bin/env"]),
            &scratch.0.join("out"),
            &scratch.0.join("err"),
            None,
            &vec![(name.into(), "x=y".into())],
            &mut |_| started = true,
        );
        assert_eq!(started, starts, "{name}");
        if starts {
            assert_eq!(exited(outcome), 0);
            let out = fs::read_to_string(scratch.0.join("out")).expect("out is read");
            assert_eq!(out, "A=x=y\n");
        } else {
            assert!(
                matches!(outcome, Ok(Supervised::Unstarted(ref error)) if error.kind() == std::io::ErrorKind::InvalidInput),
                "{outcome:?}"
            );
        }
    }
}

/// Blocking SIGINT, SIGTERM and SIGHUP in the spawning thread lets the case tell a child mask cleared at
/// the spawn from an inherited mask.
#[test]
fn the_child_leads_a_session_with_the_three_signals_unblocked() {
    let scratch = Scratch::new("test-run-session");
    let outcome = crate::process::blocked(|| {
        supervise_in(
            &scratch,
            &Interrupt::new(),
            &words(&["/usr/bin/cat", "/proc/self/stat", "/proc/self/status"]),
            &mut |_| (),
        )
    })
    .expect("the spawning thread's mask changes and is set back");
    assert_eq!(exited(outcome), 0);
    let out = fs::read_to_string(scratch.0.join("out")).expect("out is read");
    let stat = out.lines().next().expect("the stat record stands first");
    let [pid, group, session] = ids(stat);
    assert_eq!(
        (group, session),
        (pid, pid),
        "the child leads its group and session"
    );
    let blocked = out
        .lines()
        .find_map(|line| line.strip_prefix("SigBlk:"))
        .map(|mask| u64::from_str_radix(mask.trim(), 16).expect("a mask is hexadecimal"))
        .expect("the status names the blocked signals");
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        assert_eq!(
            blocked & (1 << (signal - 1)),
            0,
            "signal {signal} is unblocked"
        );
    }
}

/// The first row runs `/bin/true` through `supervised`, whose stop reaps the leader, and the
/// command exits 0. The other rows hand `concluded` a stop's [`GroupStopped::ReapedElsewhere`]
/// beside a wait that read the leader as exited and as reaped: each gives the fault that names
/// the program.
#[test]
fn a_leader_that_another_waiter_reaped_is_a_fault() {
    let scratch = Scratch::new("test-run-reaped");
    let outcome = supervise_in(
        &scratch,
        &Interrupt::new(),
        &words(&["/bin/true"]),
        &mut |_| (),
    );
    assert_eq!(exited(outcome), 0);
    for waited in [Leader::Exited, Leader::Reaped] {
        let outcome = concluded(
            &Interrupt::new(),
            OsStr::new("/bin/true"),
            Ok(waited),
            Ok(GroupStopped::ReapedElsewhere),
            false,
        );
        assert_eq!(
            outcome.map(drop),
            Err(Stop::Fault(Text::from(
                "supervise: the group of /bin/true cannot be stopped: another waiter reaped its \
                 leader"
            ))),
            "{waited:?}"
        );
    }
}

#[test]
fn a_conclusion_gives_the_stop_s_fault_then_the_failed_read_then_the_signal_then_the_code() {
    let (quiet, signalled) = (Interrupt::new(), Interrupt::new());
    signalled.record(libc::SIGTERM);
    let unread = || Err(io::Error::other("no record"));
    let reaped = |raw: i32| Ok(GroupStopped::Reaped(ExitStatus::from_raw(raw)));
    let fault = |reason: &str| Err(Stop::Fault(Text::from(format!("supervise: {reason}"))));
    let unstopped = |reason: &str| {
        fault(&format!(
            "the group of /bin/true cannot be stopped: {reason}"
        ))
    };
    let interrupted = Err(Stop::Refused {
        code: 5,
        reason: Text::from("interrupted by signal 15"),
    });
    let rows = [
        ("an exit", &quiet, Ok(Leader::Exited), reaped(3 << 8), Ok(3)),
        (
            "a signal's end",
            &quiet,
            Ok(Leader::Exited),
            reaped(libc::SIGKILL),
            Ok(-libc::SIGKILL),
        ),
        (
            "a recorded signal",
            &signalled,
            Ok(Leader::Running),
            reaped(0),
            interrupted.clone(),
        ),
        (
            "a failed read",
            &signalled,
            unread(),
            reaped(0),
            fault("the state of the leader /bin/true cannot be read: no record"),
        ),
        (
            "a leader that outlived the stop",
            &quiet,
            unread(),
            Ok(GroupStopped::Running),
            unstopped("its leader outlived the stop"),
        ),
        (
            "a leader that outlived the stop behind a recorded signal",
            &signalled,
            unread(),
            Ok(GroupStopped::Running),
            interrupted,
        ),
        (
            "a failed stop",
            &signalled,
            unread(),
            Err(io::Error::other("no stop")),
            unstopped("no stop"),
        ),
        (
            "a leader reaped elsewhere",
            &signalled,
            unread(),
            Ok(GroupStopped::ReapedElsewhere),
            unstopped("another waiter reaped its leader"),
        ),
    ];
    for (row, interrupt, waited, stopped, expected) in rows {
        let outcome = concluded(interrupt, OsStr::new("/bin/true"), waited, stopped, false);
        let outcome = outcome.map(|timed| match timed {
            super::Timed::Within(done) => exited(Ok(done)),
            super::Timed::Expired => panic!("{row}: no expiry under a wait that reached no limit"),
        });
        assert_eq!(outcome, expected, "{row}");
    }
    for (row, stopped) in [
        ("an expired wait behind a reap", reaped(0)),
        (
            "an expired wait behind a leader that outlived the stop",
            Ok(GroupStopped::Running),
        ),
    ] {
        let outcome = concluded(
            &quiet,
            OsStr::new("/bin/true"),
            Ok(Leader::Running),
            stopped,
            true,
        );
        assert!(
            matches!(outcome, Ok(super::Timed::Expired)),
            "{row}: {outcome:?}"
        );
    }
}

#[test]
fn a_file_that_cannot_be_opened_refuses_the_step_and_starts_nothing() {
    let scratch = Scratch::new("test-run-refused");
    for (stdout, stderr, refused, truncated) in [
        ("missing/out", "missing/err", Some("missing/out"), false),
        ("missing/out", "err", Some("missing/out"), false),
        ("out", "missing/err", Some("missing/err"), true),
        ("out", "err", None, true),
    ] {
        fs::write(scratch.0.join("out"), "old").expect("the old output is written");
        let mut started = false;
        let outcome = supervised(
            &Interrupt::new(),
            &words(&["/bin/true"]),
            &scratch.0.join(stdout),
            &scratch.0.join(stderr),
            None,
            &environ(&scratch),
            &mut |_| started = true,
        );
        match refused {
            Some(path) => {
                let reason = format!(
                    "the artifact directory refused {}: No such file or directory (os error 2)",
                    scratch.0.join(path).display()
                );
                assert_eq!(
                    outcome.map(drop),
                    Err(Stop::Refused {
                        code: REJECTED,
                        reason: Text::from(reason)
                    })
                );
                assert!(!started, "a refused step starts no child");
            }
            None => {
                assert_eq!(exited(outcome), 0);
                assert!(started, "the step starts its child");
            }
        }
        let left = fs::read(scratch.0.join("out")).expect("out is read");
        assert_eq!(left.is_empty(), truncated, "{stdout} and {stderr}");
    }
}

#[test]
fn the_child_gets_exactly_the_environment_and_the_directory_it_is_given() {
    let scratch = Scratch::new("test-run-given");
    let run = |argv: &[&str], given: &Environ| {
        let outcome = supervised(
            &Interrupt::new(),
            &words(argv),
            &scratch.0.join("out"),
            &scratch.0.join("err"),
            Some(&scratch.0),
            given,
            &mut |_| (),
        );
        assert_eq!(exited(outcome), 0);
        String::from_utf8(fs::read(scratch.0.join("out")).expect("out is read")).expect("UTF-8")
    };
    let given: Environ = vec![("ONE".into(), "1".into()), ("TWO".into(), "2".into())];
    let mut listed: Vec<String> = run(&["/usr/bin/env"], &given)
        .lines()
        .map(str::to_owned)
        .collect();
    listed.sort();
    assert_eq!(listed, ["ONE=1", "TWO=2"]);
    assert_eq!(
        run(&["/bin/pwd", "-P"], &given).trim_end(),
        scratch.0.to_str().expect("UTF-8")
    );
}

const ROLE: &str = "TEST_RUN_SUPERVISE_ROLE";
const STARTED: &str = "TEST_RUN_SUPERVISE_STARTED";
const ROLE_LIMIT: Duration = Duration::from_secs(120);

/// `in_role` starts the case `name` again in a child of the test executable, with `mode` and
/// `scratch` in [`ROLE`], `input` as its standard input and the null device as its output, and requires
/// that the child passes within [`ROLE_LIMIT`] and claims its start.
fn in_role(name: &str, mode: &str, scratch: &Scratch, input: Stdio) {
    let mut role = OsString::from(format!("{mode}:"));
    role.push(&scratch.0);
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args([
            "--exact",
            &format!("test_run::supervise::tests::{name}"),
            "--test-threads=1",
        ])
        .env(ROLE, role)
        .stdin(input)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let start = Start::of(&mut command, STARTED);
    let mut child = command.spawn().expect("the role starts");
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the role is polled") {
            break status;
        }
        if begun.elapsed() >= ROLE_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{mode}: the role ran past {ROLE_LIMIT:?}");
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert!(status.success(), "{mode}: the role passes: {status}");
    assert!(start.taken(), "{mode}: the role claimed its start");
}

fn role() -> Option<(String, PathBuf)> {
    started_again(STARTED)?;
    let role = std::env::var(ROLE).expect("the role is given a mode");
    let (mode, dir) = role
        .split_once(':')
        .expect("the role names a mode and a directory");
    Some((mode.to_owned(), dir.into()))
}

#[test]
fn the_child_inherits_the_callers_standard_input() {
    if let Some((mode, dir)) = role() {
        let outcome = supervised(
            &Interrupt::new(),
            &words(&["/usr/bin/readlink", "/proc/self/fd/0"]),
            &dir.join(format!("{mode}.out")),
            &dir.join(format!("{mode}.err")),
            None,
            &vec![("PATH".into(), "/usr/bin:/bin".into())],
            &mut |_| (),
        );
        assert_eq!(exited(outcome), 0);
        return;
    }
    let scratch = Scratch::new("test-run-input");
    let input = scratch.0.join("input");
    fs::write(&input, "").expect("the input is written");
    let name = "the_child_inherits_the_callers_standard_input";
    in_role(
        name,
        "file",
        &scratch,
        File::open(&input).expect("the input opens").into(),
    );
    in_role(name, "null", &scratch, Stdio::null());
    let named = |mode: &str| {
        let out = fs::read_to_string(scratch.0.join(format!("{mode}.out"))).expect("out is read");
        out.trim_end().to_owned()
    };
    assert_eq!(named("file"), input.to_str().expect("UTF-8"));
    assert_eq!(named("null"), "/dev/null");
}

#[test]
fn an_ignored_or_auto_reaped_sigchld_is_a_fault_before_any_child() {
    if let Some((mode, dir)) = role() {
        // SAFETY: all-zero bytes are a valid `sigaction`, and `sigaction` reads the local `action`
        // alone.
        let set = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            match mode.as_str() {
                "ignored" => action.sa_sigaction = libc::SIG_IGN,
                "nocldwait" => action.sa_flags = libc::SA_NOCLDWAIT,
                _ => {}
            }
            libc::sigaction(libc::SIGCHLD, &raw const action, std::ptr::null_mut())
        };
        assert_eq!(set, 0, "the role sets SIGCHLD");
        let mut started = false;
        let outcome = supervised(
            &Interrupt::new(),
            &words(&["/bin/true"]),
            &dir.join(format!("{mode}.out")),
            &dir.join(format!("{mode}.err")),
            None,
            &vec![("PATH".into(), "/usr/bin:/bin".into())],
            &mut |_| started = true,
        );
        let reason = match mode.as_str() {
            "ignored" => Some(crate::process::SIGCHLD_IGNORED),
            "nocldwait" => Some(crate::process::SIGCHLD_NOCLDWAIT),
            _ => None,
        };
        match reason {
            Some(reason) => {
                assert_eq!(
                    outcome.map(drop),
                    Err(Stop::Fault(Text::from(format!("supervise: {reason}"))))
                );
                assert!(!started, "no child starts");
            }
            None => assert_eq!(exited(outcome), 0),
        }
        fs::write(dir.join(format!("ran.{mode}")), "").expect("the role records its run");
        return;
    }
    let scratch = Scratch::new("test-run-sigchld");
    for mode in ["ignored", "nocldwait", "default"] {
        in_role(
            "an_ignored_or_auto_reaped_sigchld_is_a_fault_before_any_child",
            mode,
            &scratch,
            Stdio::null(),
        );
        assert!(scratch.0.join(format!("ran.{mode}")).exists(), "{mode}");
    }
}

#[test]
fn an_artifacts_directory_under_a_link_to_nothing_is_a_fault() {
    let scratch = Scratch::new("test-run-dangling");
    let linked = scratch.0.join("linked");
    std::os::unix::fs::symlink(scratch.0.join("missing"), &linked).expect("the link is made");
    assert_eq!(
        made(&linked, &Text::from("ci-7-1-lane")),
        Err(Stop::Fault(Text::from(format!(
            "open: the run directory {} cannot be made: File exists (os error 17)",
            linked.display()
        ))))
    );
    assert!(fs::symlink_metadata(scratch.0.join("missing")).is_err());
    fs::create_dir(scratch.0.join("missing")).expect("the link's target is made");
    assert_eq!(
        made(&linked, &Text::from("ci-7-1-lane")),
        Ok(linked.join("ci-7-1-lane"))
    );
}

/// The text of a program that writes its own `/proc` record to `<its file>.marker`, then one line
/// to each standard stream, with the shell's builtins alone.
const BODY: &str = "read -r record < /proc/self/stat\necho \"$record\" > \"$0.marker\"\necho out\n\
                    echo err >&2\n";

/// `planted` makes the directory `name` under `scratch` and writes `text` to `program` in it, behind
/// `#!/bin/sh` where `interpreter` holds and alone otherwise. It returns the program's path.
///
/// # Panics
///
/// The directory's path holds a colon, so it cannot stand as one entry of a `PATH`.
fn planted(scratch: &Scratch, name: &str, program: &str, interpreter: bool, text: &str) -> PathBuf {
    let directory = scratch.0.join(name);
    assert!(
        !directory.as_os_str().as_encoded_bytes().contains(&b':'),
        "the scratch directory's path holds a colon and cannot be one PATH entry; set TMPDIR to a \
         directory whose path holds none"
    );
    fs::create_dir(&directory).expect("the directory is made");
    let line = if interpreter { "#!/bin/sh\n" } else { "" };
    let path = directory.join(program);
    crate::fixtures::tests::script(&path, &format!("{line}{text}"));
    path
}

/// `marked` is whether the marker of the program at `path` stands.
fn marked(path: &Path) -> bool {
    let mut marker = path.as_os_str().to_owned();
    marker.push(".marker");
    Path::new(&marker)
        .try_exists()
        .expect("the marker's status reads")
}

/// `ids` reads the process id, the group and the session from one `/proc/<pid>/stat` record. The
/// command's name can hold `)`, so the last `)` ends it.
///
/// # Panics
///
/// The record lacks its closing parenthesis or one of the three fields.
fn ids(record: &str) -> [&str; 3] {
    let (ahead, behind) = record
        .rsplit_once(')')
        .expect("the record names its command");
    let pid = ahead
        .split_whitespace()
        .next()
        .expect("the record opens with the id");
    let mut fields = behind.split_whitespace().skip(2);
    let group = fields.next().expect("the record holds the group");
    let session = fields.next().expect("the record holds the session");
    [pid, group, session]
}

fn written(file: &Path) -> String {
    fs::read_to_string(file).expect("the output is read")
}

/// Each arm starts `tool` through `supervised`: by its path, with a `PATH` that holds no `tool`,
/// and by its name along a `PATH` of its directory alone. The file with no interpreter line is
/// the start's error with both output files truncated, no child held and no marker; the same
/// text behind `#!/bin/sh` runs as the held child, leads its session and group and writes the
/// two files.
#[test]
fn a_program_without_an_interpreter_line_is_the_start_s_error_and_no_shell_runs_it() {
    for (interpreter, named) in [(false, true), (false, false), (true, true), (true, false)] {
        let arm = format!("interpreter line {interpreter}, named by a path {named}");
        let scratch = Scratch::new("test-run-unrunnable");
        let tool = planted(&scratch, "bin", "tool", interpreter, BODY);
        let (program, path) = if named {
            (tool.clone().into_os_string(), scratch.0.clone())
        } else {
            (OsString::from("tool"), scratch.0.join("bin"))
        };
        let (out, err) = (scratch.0.join("out"), scratch.0.join("err"));
        for file in [&out, &err] {
            fs::write(file, "old").expect("the old output is written");
        }
        let mut leader = None;
        let outcome = supervised(
            &Interrupt::new(),
            &[program],
            &out,
            &err,
            Some(&scratch.0),
            &vec![("PATH".into(), path.into_os_string())],
            &mut |child| leader = Some(child.id().to_string()),
        );
        assert_eq!(marked(&tool), interpreter, "{arm}");
        if interpreter {
            assert_eq!(exited(outcome), 0, "{arm}");
            let leader = leader.expect("the started child is held");
            let mut marker = tool.into_os_string();
            marker.push(".marker");
            assert_eq!(
                ids(&written(Path::new(&marker))),
                [leader.as_str(); 3],
                "{arm}: the program is the held child and leads its group and session"
            );
            assert_eq!(
                (written(&out), written(&err)),
                ("out\n".into(), "err\n".into()),
                "{arm}"
            );
        } else {
            match outcome {
                Ok(Supervised::Unstarted(error)) => {
                    assert_eq!(error.raw_os_error(), Some(libc::ENOEXEC), "{arm}");
                    assert_eq!(error.to_string(), "Exec format error (os error 8)");
                }
                other => panic!("{arm}: the start fails, not {other:?}"),
            }
            assert_eq!(leader, None, "{arm}: no child is held");
            assert_eq!(
                (written(&out), written(&err)),
                (String::new(), String::new()),
                "{arm}"
            );
        }
    }
}

/// The text of a Cargo stand-in: its marker, then one `compiler-artifact` line on standard output
/// that names the stand-in's own file as the library's test executable.
const ARTIFACT: &str = "echo ran > \"$0.marker\"\nprintf '{\"reason\":\"compiler-artifact\",\"executable\":\"%s\",\
                        \"profile\":{\"test\":true},\"target\":{\"kind\":[\"lib\"]}}\\n' \"$0\"\n";

/// A run whose `PATH` holds `git` with no interpreter line records the probe's line for it, and a
/// build whose Cargo is such a file, named by a path outside that `PATH`, is a fault that names
/// the start's error; neither writes its marker. Behind `#!/bin/sh` the probe records Git's
/// output with Git's marker written, and the build returns the executable that Cargo's output
/// names with Cargo's marker written.
#[test]
fn a_run_reports_a_program_without_an_interpreter_line_as_unstarted() {
    for interpreter in [false, true] {
        let scratch = Scratch::new("test-run-unrunnable-run");
        let git = planted(&scratch, "bin", "git", interpreter, BODY);
        let cargo = planted(&scratch, "cargo", "tool", interpreter, ARTIFACT);
        let request = Request {
            test: Text::from("a::case"),
            package: Text::from("package"),
            cargo: cargo.clone().into_os_string(),
            artifacts: scratch.0.join("artifacts"),
            run_id: Some(Text::from("run")),
            lane: "lane".to_owned(),
        };
        let interrupt = Interrupt::new();
        let environ: Environ = vec![("PATH".into(), scratch.0.join("bin").into_os_string())];
        let mut run = Run::new(request, &interrupt, &environ);
        let host = Host {
            kernel: Text::from("kernel"),
            architecture: Text::from("architecture"),
            processors: Some(2),
            cpu: Text::from("cpu"),
        };
        assert_eq!(run.open(&Text::from("local"), host), Ok(()));
        let revision = run.record().get("revision").cloned();
        assert_eq!(
            (marked(&git), marked(&cargo)),
            (interpreter, false),
            "the probes start Git alone"
        );
        let built = build(&mut run);
        assert_eq!(marked(&cargo), interpreter);
        if interpreter {
            assert_eq!(revision, Some(Value::String(Text::from("out"))));
            assert_eq!(built, Ok(cargo));
        } else {
            let unstarted = "unavailable: Exec format error (os error 8)";
            assert_eq!(revision, Some(Value::String(Text::from(unstarted))));
            let fault = text!(
                "build: ",
                cargo.as_os_str(),
                " cannot start: Exec format error (os error 8)"
            );
            assert_eq!(built, Err(Stop::Fault(fault)));
        }
    }
}

/// The given `PATH` holds the relative entry `bin`, once and as the first of two values, the
/// second being `decoy`. `tool` is `cat` under `bin` of the child's working directory and prints
/// its own argument vector and initial environment: the name as given, and the first value as
/// its one variable. With the working directory `empty`, which holds no `bin` and a runnable
/// `decoy/tool`, the same command is not found for either environment.
#[test]
fn a_relative_entry_of_the_given_path_is_read_against_the_child_s_directory() {
    assert_ne!(
        std::env::var_os("PATH"),
        Some(OsString::from("bin")),
        "the test process's own PATH is the case's relative entry, which the case tells apart from \
         the given one; run the tests with another PATH"
    );
    let once: Environ = vec![("PATH".into(), "bin".into())];
    let mut twice = once.clone();
    twice.push(("PATH".into(), "decoy".into()));
    let rows = [
        ("once", &once, true),
        ("twice", &twice, true),
        ("once, no bin", &once, false),
        ("twice, no bin", &twice, false),
    ];
    for (row, given, holds_bin) in rows {
        let scratch = Scratch::new("test-run-relative");
        let empty = scratch.0.join("empty");
        for directory in [scratch.0.join("bin"), empty.join("decoy")] {
            fs::create_dir_all(&directory).expect("the directory is made");
            std::os::unix::fs::symlink("/usr/bin/cat", directory.join("tool"))
                .expect("the link is made");
        }
        let out = scratch.0.join("out");
        let outcome = supervised(
            &Interrupt::new(),
            &words(&["tool", "/proc/self/cmdline", "/proc/self/environ"]),
            &out,
            &scratch.0.join("err"),
            Some(if holds_bin { &scratch.0 } else { &empty }),
            given,
            &mut |_| (),
        );
        if holds_bin {
            assert_eq!(exited(outcome), 0, "{row}");
            assert_eq!(
                fs::read(&out).expect("out is read"),
                b"tool\0/proc/self/cmdline\0/proc/self/environ\0PATH=bin\0",
                "{row}"
            );
        } else {
            assert!(
                matches!(outcome, Ok(Supervised::Unstarted(ref error)) if error.raw_os_error() == Some(libc::ENOENT)),
                "{row}: {outcome:?}"
            );
        }
    }
}

/// A program with an interpreter line that is found along `PATH` gets as its script operand the
/// candidate the search tried: an absolute entry, a `/` and the name; a relative entry, a `/` and
/// the name, read against the child's working directory; `./` and the name for an empty entry;
/// and an entry that ends in a `/` and the name, with no second `/`.
#[test]
fn a_script_found_along_the_path_is_named_by_the_candidate_the_search_tried() {
    let scratch = Scratch::new("test-run-operand");
    planted(&scratch, "bin", "tool", true, "printf '%s\\n' \"$0\"\n");
    let bin = scratch.0.join("bin");
    let entry = bin.clone().into_os_string();
    let mut absolute = entry.clone();
    absolute.push("/tool");
    let mut slashed = entry.clone();
    slashed.push("/");
    let rows = [
        ("an absolute entry", entry, &scratch.0, absolute.clone()),
        (
            "an entry that ends in a slash",
            slashed,
            &scratch.0,
            absolute,
        ),
        (
            "a relative entry",
            "bin".into(),
            &scratch.0,
            "bin/tool".into(),
        ),
        ("an empty entry", OsString::new(), &bin, "./tool".into()),
    ];
    for (row, path, cwd, operand) in rows {
        let out = scratch.0.join("out");
        let outcome = supervised(
            &Interrupt::new(),
            &words(&["tool"]),
            &out,
            &scratch.0.join("err"),
            Some(cwd),
            &vec![("PATH".into(), path)],
            &mut |_| (),
        );
        assert_eq!(exited(outcome), 0, "{row}");
        let mut line = operand.into_encoded_bytes();
        line.push(b'\n');
        assert!(
            fs::read(&out).expect("out is read") == line,
            "{row}: the script's operand is the candidate"
        );
    }
}

/// A command the last hook's preparation refuses is unstarted, with both output files truncated
/// and no child held: a searched name of more than `NAME_MAX` bytes gives `ENAMETOOLONG`, where
/// the search of the one missing `PATH` entry gives `ENOENT` for a short name, and a NUL byte in a
/// variable's value gives `InvalidInput`.
#[test]
fn a_command_the_last_hook_refuses_is_unstarted_with_both_files_truncated() {
    let scratch = Scratch::new("test-run-refusal");
    let missing = scratch.0.join("missing").into_os_string();
    let long = "n".repeat(libc::NAME_MAX as usize + 1);
    let searched: Environ = vec![("PATH".into(), missing)];
    let mut nul = searched.clone();
    nul.push(("VALUE".into(), "a\0b".into()));
    let rows = [
        (
            "a name past NAME_MAX",
            long.as_str(),
            &searched,
            Some(libc::ENAMETOOLONG),
        ),
        ("a short name", "tool", &searched, Some(libc::ENOENT)),
        ("a NUL byte in a value", "/bin/true", &nul, None),
    ];
    let (out, err) = (scratch.0.join("out"), scratch.0.join("err"));
    for (row, program, given, raw) in rows {
        for file in [&out, &err] {
            fs::write(file, "old").expect("the old output is written");
        }
        let mut started = false;
        let outcome = supervised(
            &Interrupt::new(),
            &words(&[program]),
            &out,
            &err,
            None,
            given,
            &mut |_| started = true,
        );
        match outcome {
            Ok(Supervised::Unstarted(error)) => {
                assert_eq!(error.raw_os_error(), raw, "{row}");
                if raw.is_none() {
                    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{row}");
                }
            }
            other => panic!("{row}: the start fails, not {other:?}"),
        }
        assert!(!started, "{row}: no child is held");
        assert_eq!(
            (written(&out), written(&err)),
            (String::new(), String::new()),
            "{row}"
        );
    }
}

/// The role ignores SIGXFSZ and starts `cat /proc/self/status` twice: through `supervised`, and
/// by the standard library with no hook. The second child inherits the ignored signal, so the
/// status shows the difference; the supervised child holds SIGXFSZ at its default.
#[test]
fn the_child_starts_with_sigxfsz_at_its_default_under_a_caller_that_ignores_it() {
    let name = "the_child_starts_with_sigxfsz_at_its_default_under_a_caller_that_ignores_it";
    if let Some((_, dir)) = role() {
        // SAFETY: `signal` takes a signal number and a disposition constant and touches no memory
        // of the caller; the role is this process alone.
        let set = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
        assert_ne!(set, libc::SIG_ERR, "the role ignores SIGXFSZ");
        let outcome = supervised(
            &Interrupt::new(),
            &words(&["/usr/bin/cat", "/proc/self/status"]),
            &dir.join("supervised.out"),
            &dir.join("supervised.err"),
            None,
            &vec![("PATH".into(), "/usr/bin:/bin".into())],
            &mut |_| (),
        );
        assert_eq!(exited(outcome), 0);
        let plain = Command::new("/usr/bin/cat")
            .arg("/proc/self/status")
            .stdin(Stdio::null())
            .stdout(File::create(dir.join("plain.out")).expect("the output opens"))
            .stderr(Stdio::null())
            .status()
            .expect("the plain child runs");
        assert!(plain.success(), "{plain}");
        return;
    }
    let scratch = Scratch::new("test-run-sigxfsz");
    in_role(name, "ignored", &scratch, Stdio::null());
    let ignores = |file: &str| {
        let status = written(&scratch.0.join(file));
        let mask = status
            .lines()
            .find_map(|line| line.strip_prefix("SigIgn:"))
            .map(|mask| u64::from_str_radix(mask.trim(), 16).expect("a mask is hexadecimal"))
            .expect("the status names the ignored signals");
        mask & (1 << (libc::SIGXFSZ - 1)) != 0
    };
    assert!(
        ignores("plain.out"),
        "a child started with no hook inherits the ignored SIGXFSZ"
    );
    assert!(
        !ignores("supervised.out"),
        "the supervised child holds SIGXFSZ at its default"
    );
}

fn timed_in(
    scratch: &Scratch,
    interrupt: &Interrupt,
    argv: &[OsString],
    limit: Option<Duration>,
    held: &mut dyn FnMut(&Child),
) -> Result<super::Timed, Stop> {
    super::timed(
        interrupt,
        argv,
        &scratch.0.join("out"),
        &scratch.0.join("err"),
        Some(&scratch.0),
        &environ(scratch),
        limit,
        held,
    )
}

/// The leader is a shell that ignores SIGTERM and writes the wait status of its child to `ended`
/// in the scratch directory. The child is a shell that `env` starts with SIGTERM at its default;
/// it creates `ready` and replaces itself with a `sleep`, which keeps that disposition. The hook
/// returns once `ready` exists, so the stop's SIGTERM finds the leader's trap set and the child's
/// SIGTERM at its default. `timed` sets the deadline before it calls the hook, so time spent
/// waiting for `ready` counts toward the limit. A status of 128 plus SIGTERM shows that SIGTERM
/// ended the child, and `ended` shows that the leader survived SIGTERM long enough to record the
/// status. A child that outlives the SIGTERM holds the leader in its wait until the group's
/// SIGKILL ends both, so the leader writes no `ended`.
#[test]
fn a_timed_wait_that_reaches_its_limit_expires_and_reaps_the_leader() {
    let scratch = Scratch::new("test-run-expiry");
    let ready = scratch.0.join("ready");
    let mut pinned = None;
    let begun = Instant::now();
    let outcome = timed_in(
        &scratch,
        &Interrupt::new(),
        &words(&[
            "/bin/sh",
            "-c",
            "trap '' TERM; /usr/bin/env --default-signal=TERM /bin/sh -c \
             ': > ready; exec /usr/bin/sleep 60'; echo \"$?\" > ended",
        ]),
        Some(Duration::from_millis(200)),
        &mut |child| {
            pinned = Some(Pinned::child(child));
            let waited = Instant::now();
            while !ready.exists() {
                assert!(waited.elapsed() < LIMIT, "the child creates `ready`");
                thread::sleep(Duration::from_millis(10));
            }
        },
    );
    assert!(matches!(outcome, Ok(super::Timed::Expired)), "{outcome:?}");
    assert!(begun.elapsed() >= Duration::from_millis(200));
    assert_eq!(
        fs::read_to_string(scratch.0.join("ended")).ok(),
        Some(format!("{}\n", 128 + libc::SIGTERM)),
        "SIGTERM ends the sleep, and the shell exits with no SIGKILL"
    );
    assert!(
        pinned.expect("the hook ran").reaped(),
        "timed reaped the leader"
    );
}

/// `Duration::MAX` overflows the deadline calculation; `timed` still returns the leader's exit status.
#[test]
fn a_leader_that_exits_within_the_limit_gives_its_status() {
    let scratch = Scratch::new("test-run-within");
    for limit in [Duration::from_secs(60), Duration::MAX] {
        let outcome = timed_in(
            &scratch,
            &Interrupt::new(),
            &words(&["/bin/sh", "-c", "/usr/bin/sleep 0.2; exit 7"]),
            Some(limit),
            &mut |_| (),
        );
        assert!(
            matches!(outcome, Ok(super::Timed::Within(Supervised::Exited(7)))),
            "{limit:?}: {outcome:?}"
        );
    }
}

/// The hook waits for the leader to exit before `timed` reads its state, so the read observes the exit
/// despite the zero limit.
#[test]
fn a_leader_the_last_read_finds_ended_is_an_exit_past_the_limit() {
    let scratch = Scratch::new("test-run-ended");
    let outcome = timed_in(
        &scratch,
        &Interrupt::new(),
        &words(&["/bin/sh", "-c", "exit 5"]),
        Some(Duration::ZERO),
        &mut |child| assert!(ends(&Pinned::child(child)), "the leader exits"),
    );
    assert!(
        matches!(outcome, Ok(super::Timed::Within(Supervised::Exited(5)))),
        "{outcome:?}"
    );
}

#[test]
fn a_signal_recorded_by_the_limit_refuses_ahead_of_expiry() {
    let scratch = Scratch::new("test-run-signal-limit");
    for recorded in [true, false] {
        let interrupt = Interrupt::new();
        if recorded {
            interrupt.record(libc::SIGTERM);
        }
        let outcome = timed_in(
            &scratch,
            &interrupt,
            &words(&["/usr/bin/sleep", "60"]),
            Some(Duration::ZERO),
            &mut |_| (),
        );
        if recorded {
            assert_eq!(outcome.err(), Some(Stop::interrupted(libc::SIGTERM)));
        } else {
            assert!(matches!(outcome, Ok(super::Timed::Expired)), "{outcome:?}");
        }
    }
}

fn reread_in(scratch: &Scratch, reads_again: bool) -> Result<super::Timed, Stop> {
    let pinned = std::cell::OnceCell::new();
    let go = scratch.0.join("go");
    super::timed_with(
        &Interrupt::new(),
        &words(&[
            "/bin/sh",
            "-c",
            "end=$(($(/usr/bin/date +%s) + 60)); until [ -e go ]; do \
             [ \"$(/usr/bin/date +%s)\" -lt \"$end\" ] || exit 9; /usr/bin/sleep 0.01; done; exit 7",
        ]),
        &scratch.0.join("out"),
        &scratch.0.join("err"),
        Some(&scratch.0),
        &environ(scratch),
        Some(Duration::ZERO),
        &mut |child| {
            pinned
                .set(Pinned::child(child))
                .expect("the hook runs once");
        },
        &mut |pid| {
            File::create_new(&go)?;
            assert!(
                ends(pinned.get().expect("the hook ran")),
                "the leader exits"
            );
            if reads_again {
                crate::process::leader(pid)
            } else {
                Ok(Leader::Running)
            }
        },
        &mut crate::process::stop_group,
    )
}

/// The zero limit ends the wait at its first read, while the leader still waits for the file `go`.
/// The further read creates `go` and waits for the leader's exit before it reads the state, so the
/// exit falls behind the cutoff and between the two reads. The control arm waits for the same exit
/// and returns `Leader::Running` in place of the further read. A leader that finds no `go` within
/// 60 s exits 9, so a wait that loses its limit ends the case with that status.
#[test]
fn a_leader_that_exits_behind_the_last_sample_gives_its_exit() {
    let read = reread_in(&Scratch::new("test-run-reread"), true);
    assert!(
        matches!(read, Ok(super::Timed::Within(Supervised::Exited(7)))),
        "{read:?}"
    );
    let sampled = reread_in(&Scratch::new("test-run-sampled"), false);
    assert!(matches!(sampled, Ok(super::Timed::Expired)), "{sampled:?}");
}

type Stopping = Option<(Option<Duration>, bool)>;

type Outlived<'a> = (&'a str, &'a [&'a str], bool, Option<Duration>, Option<i32>);

fn outlived_in(
    scratch: &Scratch,
    interrupt: &Interrupt,
    program: &[&str],
    limit: Option<Duration>,
    during: Option<i32>,
) -> (Result<super::Timed, Stop>, Stopping) {
    let mut pinned = None;
    let mut stopping = None;
    let outcome = super::timed_with(
        interrupt,
        &words(program),
        &scratch.0.join("out"),
        &scratch.0.join("err"),
        Some(&scratch.0),
        &environ(scratch),
        limit,
        &mut |child| pinned = Some(Pinned::child(child)),
        &mut crate::process::leader,
        &mut |_, stop| {
            stopping = Some((stop.reap(), stop.kills_leader()));
            if let Some(signal) = during {
                assert_eq!(interrupt.recorded(), None, "no signal ahead of the stop");
                interrupt.record(signal);
            }
            Ok(GroupStopped::Running)
        },
    );
    let pinned = pinned.expect("the hook ran");
    if !pinned.ended() {
        assert_eq!(pinned.signal(libc::SIGKILL).ok(), Some(true));
    }
    let mut status: libc::c_int = 0;
    // SAFETY: `waitpid` writes the wait status into `status`, a live `c_int` that the call borrows
    // for its duration, and reaps `pinned.pid`, a child of this process that no other wait reaped.
    let reaped = unsafe { libc::waitpid(pinned.pid, &raw mut status, 0) };
    assert_eq!(reaped, pinned.pid, "the case reaps the stand-in");
    pinned.released();
    (outcome, stopping)
}

/// The stop's reap waits at most [`GRACE`] behind a SIGKILL through the leader's identity. A leader
/// that outlives that bound gives the interruption where a signal is recorded ahead of the stop or
/// during it, else the expiry behind a wait that reached its limit, else the fault that names the
/// stop it outlived.
#[test]
fn a_leader_that_outlives_the_reap_s_bound_gives_the_expiry_or_the_interruption() {
    const SLEEP: &[&str] = &["/usr/bin/sleep", "60"];
    let interrupted = Some(Err(Stop::interrupted(libc::SIGTERM)));
    let rows: [Outlived<'_>; 5] = [
        ("an expired wait", SLEEP, false, Some(Duration::ZERO), None),
        (
            "a signal ahead of an unbounded wait",
            SLEEP,
            true,
            None,
            None,
        ),
        (
            "a signal ahead of a bounded wait",
            SLEEP,
            true,
            Some(Duration::ZERO),
            None,
        ),
        (
            "a signal during the stop",
            SLEEP,
            false,
            Some(Duration::ZERO),
            Some(libc::SIGTERM),
        ),
        ("neither", &["/bin/true"], false, None, None),
    ];
    for (row, program, signalled, limit, during) in rows {
        let interrupt = Interrupt::new();
        if signalled {
            interrupt.record(libc::SIGTERM);
        }
        let scratch = Scratch::new("test-run-outlived");
        let (outcome, stopping) = outlived_in(&scratch, &interrupt, program, limit, during);
        assert_eq!(stopping, Some((Some(GRACE), true)), "{row}");
        match row {
            "an expired wait" => {
                assert!(
                    matches!(outcome, Ok(super::Timed::Expired)),
                    "{row}: {outcome:?}"
                );
            }
            "neither" => assert_eq!(
                outcome.err(),
                Some(Stop::Fault(Text::from(
                    "supervise: the group of /bin/true cannot be stopped: its leader outlived the stop"
                ))),
                "{row}"
            ),
            _ => assert_eq!(Some(outcome.map(drop)), interrupted.clone(), "{row}"),
        }
    }
}

/// The open of an output file, which `truncated` and the save of `artifact.json` share, holds
/// the rule of an open that does not wait: a FIFO with no reader at the name is refused inside
/// the bound, where an open that waits for a reader fails the case there.
#[test]
fn the_open_of_an_output_file_waits_for_no_end_and_gives_a_regular_file_alone() {
    crate::hardware_host::within::waits_for_no_end("the open of an output file", |path| {
        super::truncated(path).is_ok()
    });
}

/// An output file is made as a regular file under its own name. A FIFO whose reader the case
/// holds open is refused by what its descriptor is, where an open that asks no descriptor
/// hands the child a FIFO; a link at the name is refused and its target keeps its bytes, where
/// an open that follows the link truncates the target; a FIFO with no reader is refused by the
/// open's own error, inside the bound, where an open that waits is released by a reader the
/// case opens and fails the row; and a regular file at the name is truncated. Each refusal is
/// that of the artifact directory, with the code of a rejected input.
#[test]
fn an_output_file_is_made_as_a_regular_file_under_its_own_name() {
    use std::os::unix::fs::OpenOptionsExt;

    let scratch = Scratch::new("test-run-output-kind");
    let refused = |path: &Path, error: &str| Stop::Refused {
        code: REJECTED,
        reason: Text::from(format!(
            "the artifact directory refused {}: {error}",
            path.display()
        )),
    };
    let read = scratch.0.join("read");
    crate::hardware_host::within::fifo(&read);
    let reader = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&read)
        .expect("the FIFO's reader opens");
    assert_eq!(
        super::truncated(&read).map(drop),
        Err(refused(&read, "the entry is no regular file"))
    );
    drop(reader);
    let (target, link) = (scratch.0.join("target"), scratch.0.join("link"));
    fs::write(&target, "kept\n").expect("the target is written");
    std::os::unix::fs::symlink(&target, &link).expect("the link is made");
    let looped = "Too many levels of symbolic links (os error 40)";
    assert_eq!(
        super::truncated(&link).map(drop),
        Err(refused(&link, looped))
    );
    assert_eq!(fs::read(&target).expect("the target reads"), b"kept\n");
    let unread = scratch.0.join("unread");
    crate::hardware_host::within::fifo(&unread);
    let absent = "No such device or address (os error 6)";
    let (opened, pipe) = (unread.clone(), unread.clone());
    let waited = crate::hardware_host::within::released(
        "the open of an output file beside a FIFO with no reader",
        move || super::truncated(&opened).map(drop),
        move || {
            let reader = File::options()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&pipe);
            drop(reader);
        },
    );
    assert_eq!(waited, Err(refused(&unread, absent)));
    let file = scratch.0.join("file");
    fs::write(&file, "old\n").expect("the file is written");
    let made = super::truncated(&file).expect("a regular file opens");
    assert!(made.metadata().expect("its status reads").is_file());
    assert_eq!(fs::read(&file).expect("the file reads"), b"");
}

/// A caller that made an output's file itself hands the open the path of its own descriptor of
/// it, `/proc/self/fd/<number>`, so that no name can be put in the file's place. That path is a
/// link of the kernel's to the file the descriptor names, and the open takes it for what it
/// is: it gives the regular file that the descriptor names, truncated, and refuses a FIFO and a
/// directory that a descriptor names as it refuses them at a name. The descriptor it gives
/// carries `O_NONBLOCK`, as every output's does: an open that drops the flag for this spelling
/// fails at the read of the descriptor's flags.
///
/// A link at a name is still refused, and its target keeps its bytes: an open that follows
/// every link passes the rows above and fails there. So are the other spellings of the path of a
/// held descriptor, `/dev/fd/<number>` and `/proc/<own pid>/fd/<number>`: each is a link at a
/// name, and the file the descriptor names keeps its bytes. A rule that takes `/dev/fd`, or
/// every path under `/proc`, truncates the file and fails at its row.
#[test]
fn an_output_at_the_path_of_this_process_s_own_descriptor_is_the_file_the_descriptor_names() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let scratch = Scratch::new("test-run-output-own");
    let own = |held: &File| PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    let refused = |path: &Path, error: &str| Stop::Refused {
        code: REJECTED,
        reason: Text::from(format!(
            "the artifact directory refused {}: {error}",
            path.display()
        )),
    };
    let file = scratch.0.join("file");
    fs::write(&file, "old\n").expect("the file is written");
    let held = File::open(&file).expect("the file opens");
    let made = super::truncated(&own(&held)).expect("the file a descriptor names opens");
    let identity = |file: &File| {
        let status = file.metadata().expect("its status reads");
        (status.dev(), status.ino(), status.is_file())
    };
    assert_eq!(identity(&made), identity(&held));
    assert_eq!(fs::read(&file).expect("the file reads"), b"");
    // SAFETY: `F_GETFL` takes no third argument and reads the flags of `made`'s descriptor,
    // which stays open for the call.
    let flags = unsafe { libc::fcntl(made.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0, "F_GETFL: {}", io::Error::last_os_error());
    assert_ne!(
        flags & libc::O_NONBLOCK,
        0,
        "the output at the path of an own descriptor is opened with O_NONBLOCK"
    );

    let pipe = scratch.0.join("pipe");
    crate::hardware_host::within::fifo(&pipe);
    let reader = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&pipe)
        .expect("the FIFO's reader opens");
    let path = own(&reader);
    assert_eq!(
        super::truncated(&path).map(drop),
        Err(refused(&path, "the entry is no regular file"))
    );
    let directory = File::open(&scratch.0).expect("the directory opens");
    let path = own(&directory);
    assert_eq!(
        super::truncated(&path).map(drop),
        Err(refused(&path, "Is a directory (os error 21)"))
    );

    fs::write(&file, "kept\n").expect("the file is written");
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&file, &link).expect("the link is made");
    let looped = "Too many levels of symbolic links (os error 40)";
    let number = held.as_raw_fd();
    for path in [
        link,
        PathBuf::from(format!("/dev/fd/{number}")),
        PathBuf::from(format!("/proc/{}/fd/{number}", std::process::id())),
    ] {
        // The row's premise: on this host the path names the held file, so the refusal below is
        // that of a link at a name and of no missing entry.
        let named = fs::metadata(&path)
            .map(|status| (status.dev(), status.ino(), status.is_file()))
            .ok();
        assert_eq!(
            named,
            Some(identity(&held)),
            "{}: on this host the path names no file, or another than the held one, so the \
             row cannot show the refusal of a link here",
            path.display()
        );
        assert_eq!(
            super::truncated(&path).map(drop),
            Err(refused(&path, looped)),
            "{}",
            path.display()
        );
        assert_eq!(
            fs::read(&file).expect("the file reads"),
            b"kept\n",
            "{}",
            path.display()
        );
    }
}
