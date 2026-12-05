//! The tests use the `held` hook of `supervised` to pin each child before checking its state after
//! supervision. They run host commands from `/usr/bin` and `/bin` with `out` and `err` in each case's
//! scratch directory.

use std::ffi::OsString;
use std::fs;
use std::fs::File;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::{Supervised, supervised};
use crate::environ::Environ;
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::process_support::{Pinned, marker};
use crate::restart::{Start, started_again};
use crate::test_run::run::made;
use crate::test_run::{Host, REJECTED, Request, Run, Stop, build};
use crate::text::Text;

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
    let fields: Vec<&str> = stat
        .rsplit_once(')')
        .expect("the record names its command")
        .1
        .split_whitespace()
        .collect();
    let pid = out
        .split_whitespace()
        .next()
        .expect("the record opens with the id");
    assert_eq!(
        (fields[2], fields[3]),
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

#[test]
fn a_leader_that_another_waiter_reaped_is_a_fault() {
    for reaped in [false, true] {
        let scratch = Scratch::new("test-run-reaped");
        let outcome = supervise_in(
            &scratch,
            &Interrupt::new(),
            &words(&["/bin/true"]),
            &mut |child| {
                if reaped {
                    let pid = libc::pid_t::try_from(child.id()).expect("an id fits pid_t");
                    let mut status = 0;
                    // SAFETY: `waitpid` writes the one `c_int` that `status` names, which outlives
                    // the call.
                    assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
                }
            },
        );
        if reaped {
            assert_eq!(
                outcome.map(drop),
                Err(Stop::Fault(Text::from(
                    "supervise: the group of /bin/true cannot be stopped: another waiter reaped its \
                     leader"
                )))
            );
        } else {
            assert_eq!(exited(outcome), 0);
        }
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

fn role() -> Option<(String, std::path::PathBuf)> {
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

/// The text of a program that writes its own `/proc` record to `marker` beside its file, then one
/// line to each standard stream, with the shell's builtins alone.
const BODY: &str = "read -r record < /proc/self/stat\necho \"$record\" > \"${0%/*}/marker\"\necho out\n\
                    echo err >&2\n";

/// `planted` writes `bin/tool` and `bin/git` under `scratch`, each [`BODY`] behind `#!/bin/sh` where
/// `interpreter` holds and [`BODY`] alone otherwise, and returns `bin`.
fn planted(scratch: &Scratch, interpreter: bool) -> std::path::PathBuf {
    let bin = scratch.0.join("bin");
    fs::create_dir(&bin).expect("the directory is made");
    let line = if interpreter { "#!/bin/sh\n" } else { "" };
    for name in ["tool", "git"] {
        crate::fixtures::tests::script(&bin.join(name), &format!("{line}{BODY}"));
    }
    bin
}

fn stands(path: &Path) -> bool {
    path.try_exists().expect("the entry's status reads")
}

/// Each arm starts `tool`, by its path and by its name along a `PATH` of its directory alone. The
/// file with no interpreter line is the start's error with both output files truncated, no child
/// held and no marker; the same text behind `#!/bin/sh` runs as the leader of its session and
/// group and writes the two files.
#[test]
fn a_program_without_an_interpreter_line_is_the_start_s_error_and_no_shell_runs_it() {
    for (interpreter, named) in [(false, true), (false, false), (true, true), (true, false)] {
        let arm = format!("interpreter line {interpreter}, named by a path {named}");
        let scratch = Scratch::new("test-run-unrunnable");
        let bin = planted(&scratch, interpreter);
        let program = if named {
            bin.join("tool").into_os_string()
        } else {
            OsString::from("tool")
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
            &vec![("PATH".into(), bin.clone().into_os_string())],
            &mut |child| leader = Some(child.id().to_string()),
        );
        let written = |file: &Path| fs::read_to_string(file).expect("the output is read");
        assert_eq!(stands(&bin.join("marker")), interpreter, "{arm}");
        if interpreter {
            assert_eq!(exited(outcome), 0, "{arm}");
            let record = written(&bin.join("marker"));
            let pid = record.split_whitespace().next().map(str::to_owned);
            let fields: Vec<&str> = record
                .rsplit_once(')')
                .expect("the record names its command")
                .1
                .split_whitespace()
                .collect();
            assert!(leader.is_some(), "{arm}: the child is held");
            assert_eq!(
                (pid, Some(fields[2].to_owned()), Some(fields[3].to_owned())),
                (leader.clone(), leader.clone(), leader),
                "{arm}: the program is the child and leads its group and session"
            );
            assert_eq!(
                (written(&out), written(&err)),
                ("out\n".into(), "err\n".into())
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
                (String::new(), String::new())
            );
        }
    }
}

/// A run whose `PATH` holds `git` with no interpreter line records the probe's line for it, and a
/// build whose Cargo is such a file, named by its path, is a fault that names the start's error;
/// neither writes the marker. Behind `#!/bin/sh` the probe records the program's output, the
/// build reads it and the marker stands.
#[test]
fn a_run_reports_a_program_without_an_interpreter_line_as_unstarted() {
    for interpreter in [false, true] {
        let scratch = Scratch::new("test-run-unrunnable-run");
        let bin = planted(&scratch, interpreter);
        let cargo = bin.join("tool");
        let request = Request {
            test: Text::from("a::case"),
            package: Text::from("package"),
            cargo: cargo.clone().into_os_string(),
            artifacts: scratch.0.join("artifacts"),
            run_id: Some(Text::from("run")),
            lane: "lane".to_owned(),
        };
        let interrupt = Interrupt::new();
        let environ: Environ = vec![("PATH".into(), bin.clone().into_os_string())];
        let mut run = Run::new(request, &interrupt, &environ);
        let host = Host {
            uname: Text::from("uname"),
            cpu: Text::from("cpu"),
        };
        assert_eq!(run.open(&Text::from("local"), host), Ok(()));
        let revision = run.record().get("revision").cloned();
        let built = build(&mut run);
        assert_eq!(stands(&bin.join("marker")), interpreter);
        if interpreter {
            assert_eq!(revision, Some(Value::String(Text::from("out"))));
            assert_eq!(
                built,
                Err(Stop::Refused {
                    code: REJECTED,
                    reason: Text::from("the build named 0 executables for lib: []")
                })
            );
        } else {
            let unstarted = "unavailable: Exec format error (os error 8)";
            assert_eq!(revision, Some(Value::String(Text::from(unstarted))));
            assert_eq!(
                built,
                Err(Stop::Fault(Text::from(format!(
                    "build: {} cannot start: Exec format error (os error 8)",
                    cargo.display()
                ))))
            );
        }
    }
}

/// The given `PATH` holds the relative entry `bin`, once and as the first of two values. The
/// program under `bin` of the child's working directory starts, with the first value as its one
/// `PATH`; with another working directory, which holds no `bin`, the same command is not found.
#[test]
fn a_relative_entry_of_the_given_path_is_read_against_the_child_s_directory() {
    let once: Environ = vec![("PATH".into(), "bin".into())];
    let mut twice = once.clone();
    twice.push(("PATH".into(), "/usr/bin:/bin".into()));
    for (given, holds_bin) in [
        (&once, true),
        (&twice, true),
        (&once, false),
        (&twice, false),
    ] {
        let scratch = Scratch::new("test-run-relative");
        let bin = scratch.0.join("bin");
        fs::create_dir(&bin).expect("the directory is made");
        let listing = "#!/bin/sh\necho \"$PATH\"\n/usr/bin/env\n";
        crate::fixtures::tests::script(&bin.join("tool"), listing);
        let empty = scratch.0.join("empty");
        fs::create_dir(&empty).expect("the directory is made");
        let out = scratch.0.join("out");
        let outcome = supervised(
            &Interrupt::new(),
            &words(&["tool"]),
            &out,
            &scratch.0.join("err"),
            Some(if holds_bin { &scratch.0 } else { &empty }),
            given,
            &mut |_| (),
        );
        if holds_bin {
            assert_eq!(exited(outcome), 0);
            let out = fs::read_to_string(out).expect("out is read");
            let paths: Vec<&str> = out
                .lines()
                .filter(|line| *line == "bin" || line.starts_with("PATH="))
                .collect();
            assert_eq!(paths, ["bin", "PATH=bin"], "{} values of PATH", given.len());
        } else {
            assert!(
                matches!(outcome, Ok(Supervised::Unstarted(ref error)) if error.raw_os_error() == Some(libc::ENOENT)),
                "{outcome:?}"
            );
        }
    }
}
