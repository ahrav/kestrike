//! These tests cover build-lock lifetime and signal handling.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use super::standins::{STANDIN_STARTS, recorder_child, recorder_exec, stub_runner};
#[cfg(target_env = "gnu")]
use super::support::TRACED;
use super::support::{
    Call, Done, Fixture, HOOKLESS, Lessor, MADE, MAKE_TEMP, PROGRAM, Place, Running, SPAWN,
    SPAWNED, assert_alive, assert_gone, at, keys, not_run, pid_in, read, state_of, text, wait_for,
    write,
};
#[cfg(target_env = "gnu")]
use super::tracer::Trace;
use crate::process_support::{Pinned, Stat};
use crate::restart::shell_word;

const ENDS: Duration = Duration::from_secs(30);

/// `stub_env` writes the stub runner into the fixture's root once and returns the fixture's
/// environment with `extra` set and [`PROGRAM`] naming the stub, which the role's legs then start.
pub fn stub_env(fx: &Fixture, extra: &[(&str, &OsStr)]) -> Vec<(OsString, OsString)> {
    let stub = fx.root.join("stub-runner");
    if !stub.exists() {
        stub_runner(&stub, &fx.root.join("stub-starts"));
    }
    let mut vars = extra.to_vec();
    vars.push((PROGRAM, stub.as_os_str()));
    fx.with_env(&vars)
}

/// A signal-stopped run exits with status `128 + signal`, leaves stdout empty, writes no receipt and
/// preserves the checkout. If `base.pid` exists, the recorded runner must have terminated when
/// `stopped` checks it.
pub fn stopped(fx: &Fixture, done: &Done, signal: i32) {
    assert_eq!(done.code, 128 + signal, "{}", done.shown());
    assert_eq!(done.stdout, "", "{}", done.shown());
    assert_eq!(fx.receipts(), Vec::<PathBuf>::new());
    let runner = fx.state.join("base.pid");
    if runner.exists() {
        assert_eq!(state_of(pid_in(&runner)), None, "the run reaped its runner");
    }
    fx.assert_checkout_unchanged();
}

struct Point<'a> {
    place: Option<&'a Place>,
    ready: PathBuf,
    plan: &'a str,
    call: Call,
    signal: i32,
    again: bool,
    before: &'a dyn Fn(),
}

impl Default for Point<'_> {
    fn default() -> Self {
        Self {
            place: None,
            ready: PathBuf::new(),
            plan: "{}",
            call: Call::default(),
            signal: libc::SIGTERM,
            again: false,
            before: &|| {},
        }
    }
}

fn interrupt(fx: &Fixture, point: &Point<'_>) {
    let Point {
        place,
        ready,
        plan,
        call,
        signal,
        again,
        before,
    } = point;
    let (signal, again) = (*signal, *again);
    fx.plan(plan);
    let running = fx.spawn_tool(call);
    if let Some(place) = place {
        running.signal_at(place, signal);
    } else {
        wait_for(ready);
        if ready.ends_with("grandchild.pid") {
            let worker = pid_in(ready);
            assert_alive(worker);
            let holder = pid_in(&ready.with_file_name("supervised.pid"));
            let named = Stat::read(worker).expect("the worker's record reads");
            assert_eq!(
                named.map(|stat| stat.parent),
                Some(holder),
                "the worker {worker} is a child of the stand-in that holds the leg"
            );
            let streams = |process: i32| {
                [0, 1, 2].map(|stream| {
                    fs::read_link(format!("/proc/{process}/fd/{stream}"))
                        .unwrap_or_else(|error| panic!("stream {stream} of {process}: {error}"))
                })
            };
            assert_eq!(
                streams(worker),
                streams(holder),
                "the worker {worker} holds the three streams of the stand-in that holds the leg"
            );
        }
        before();
        running.signal(signal);
    }
    if again {
        std::thread::sleep(std::time::Duration::from_millis(500));
        running.signal(signal);
    }
    let done = running.finish();
    stopped(fx, &done, signal);
}

/// The surviving runner keeps the build lock after SIGKILL terminates the command: a second run prints
/// the waiting line once and waits for the surviving runner to release the build lock.
#[test]
fn a_runner_left_by_a_killed_command_keeps_the_build_lock() {
    let fx = Fixture::new();
    fx.plan(r#"{"base": {"build_hang": true}}"#);
    let first = fx.spawn_tool(&Call::default());
    wait_for(&fx.state.join("grandchild.pid"));
    first.signal(libc::SIGKILL);
    let killed = first.finish();
    assert_eq!(killed.code, -libc::SIGKILL, "{}", killed.shown());
    let runner = fx
        .recorded_parent("base")
        .expect("the build's stand-in still has the runner it recorded as its parent");
    assert_alive(runner.pid);
    let second = second_run_waits(&fx);
    assert_eq!(
        runner.signal(libc::SIGTERM).ok(),
        Some(true),
        "the runner takes SIGTERM"
    );
    let done = second.finish();
    assert_eq!(done.code, 0, "{}", done.shown());
    assert_eq!(done.stderr.matches("waiting for another run").count(), 1);
    assert_gone(pid_in(&fx.state.join("grandchild.pid")));
}

fn second_run_waits(fx: &Fixture) -> super::support::Running {
    fx.plan("{}");
    let second = fx.spawn_tool(&Call::default());
    let target = fx.repo.join("target/red-green/build");
    assert_eq!(
        second.first_stderr_line(),
        Some(format!(
            "red-green: waiting for another run that builds in {}\n",
            target.display()
        ))
    );
    assert_eq!(fx.build_legs(), ["base"]);
    second
}

/// A build keeps the build lock after SIGKILL terminates its runner. The first run reports the base
/// leg as incomplete, and a second run waits for the build lock.
#[test]
fn a_build_left_by_a_killed_runner_keeps_the_build_lock() {
    let fx = Fixture::new();
    fx.plan(r#"{"base": {"build_hang": true}}"#);
    let first = fx.spawn_tool(&Call::default());
    wait_for(&fx.state.join("grandchild.pid"));
    let pinned = |name: &str| {
        fx.pinned(&fx.state.join(name))
            .expect("the build's process carries the fixture's state directory")
    };
    let (build, worker) = (pinned("supervised.pid"), pinned("grandchild.pid"));
    let runner = fx
        .recorded_parent("base")
        .expect("the build's stand-in has the runner it recorded as its parent");
    assert_eq!(
        runner.signal(libc::SIGKILL).ok(),
        Some(true),
        "the runner takes SIGKILL"
    );
    let done = first.finish();
    assert_eq!(done.code, 1, "{}", done.shown());
    assert!(
        done.stdout
            .contains("the runner did not complete the base leg: exit -9"),
        "{}",
        done.shown()
    );
    assert_alive(build.pid);
    let second = second_run_waits(&fx);
    drop((build, worker));
    let done = second.finish();
    assert_eq!(done.code, 0, "{}", done.shown());
}

/// The run records `proven` even when it receives SIGTERM during final cleanup.
#[test]
fn a_signal_during_the_final_cleanup_lets_the_run_finish() {
    let fx = Fixture::new();
    let delivered = fx.state.join("delivered");
    let place = fx.place("removal");
    let hold = place.hold();
    let env = fx.git_wrapper(&format!(
        "case \"$*\" in \"worktree remove \"*) [ -e '{0}' ] || {{ touch '{0}'; {hold}\
         echo 'fatal: refused' >&2; exit 1; }};;\nesac\nexec GIT \"$@\"\n",
        delivered.display()
    ));
    let running = fx.spawn_tool(&Call {
        env: Some(env),
        ..Call::default()
    });
    running.signal_at(&place, libc::SIGTERM);
    let done = running.finish();
    assert!(delivered.exists());
    assert!(
        place.released().exists(),
        "the signal was sent inside the removal"
    );
    assert_eq!(done.code, 0, "{}", done.shown());
    assert!(done.stdout.starts_with("red-green: "), "{}", done.shown());
    let (path, receipt) = fx.receipt(&done);
    assert_eq!(text(at(&receipt, "result")), "proven");
    assert_eq!(fx.receipts(), [path]);
    assert_eq!(fx.build_legs(), ["base", "head"]);
    assert!(!done.stderr.contains("could not remove worktree"));
    fx.assert_checkout_unchanged();
    let always = fx.git_wrapper(
        "case \"$*\" in \"worktree remove \"*/base) echo 'fatal: refused' >&2; exit 1;;\nesac\n\
         exec GIT \"$@\"\n",
    );
    let done = fx.tool(&Call {
        env: Some(always),
        ..Call::default()
    });
    assert_eq!(done.code, 0, "{}", done.shown());
    let named: Vec<&str> = done
        .stderr
        .lines()
        .filter_map(|line| line.strip_prefix("red-green: could not remove worktree "))
        .collect();
    let [named] = named[..] else {
        panic!("one worktree is named: {}", done.shown());
    };
    let tree = named
        .strip_suffix("/base: fatal: refused")
        .expect("the base worktree is named with Git's error");
    assert!(
        tree.starts_with(&format!("{}/kestrike-red-green-", fx.tmp.display()))
            && !tree.contains(char::is_whitespace),
        "{named}"
    );
    assert_eq!(fx.worktrees(), 2);
    assert_eq!(fs::read_dir(&fx.tmp).expect("listed").count(), 0);
}

/// A SIGTERM during a build stops the leg, ends the build's process group and removes the worktrees.
#[test]
fn a_sigterm_during_a_build_stops_the_leg_and_removes_the_worktrees() {
    let fx = Fixture::new();
    interrupt(
        &fx,
        &Point {
            ready: fx.state.join("grandchild.pid"),
            plan: r#"{"base": {"build_hang": true}}"#,
            ..Point::default()
        },
    );
    assert_gone(pid_in(&fx.state.join("grandchild.pid")));
    assert_gone(pid_in(&fx.state.join("supervised.pid")));
    let builds = fx.builds();
    let session = kestrike_tools::json::text(at(&builds[0], "runner_session"));
    assert_eq!(session, read(&fx.state.join("base.pid")).trim());
    // SAFETY: `getsid(0)` reads this process's session ID and touches no memory.
    let own = unsafe { libc::getsid(0) };
    assert_ne!(session, own.to_string());
}

/// A SIGTERM during an attempt that ignores SIGTERM, as its worker does, stops the leg: the run waits
/// through a second SIGTERM for the runner's exit before the first worktree removal.
#[test]
fn a_sigterm_during_an_attempt_stops_the_leg_and_removes_the_worktrees() {
    let fx = Fixture::new();
    let (observed, alive) = (
        fx.state.join("remove-observed"),
        fx.state.join("runner-alive"),
    );
    let probe = format!(
        "pid=$(cat '{}')\nif [ -e \"/proc/$pid\" ] && [ \"$(sed 's/.*) //' \"/proc/$pid/stat\" | cut -d' ' -f1)\" \
         != Z ]; then touch '{}'; fi\n",
        fx.state.join("base.pid").display(),
        alive.display()
    );
    let env = fx.git_wrapper(&format!(
        "case \"$*\" in \"worktree remove \"*)\n{probe}touch '{}';;\nesac\nexec GIT \"$@\"\n",
        observed.display()
    ));
    let control = || {
        let status = std::process::Command::new("/bin/sh")
            .args(["-c", &probe])
            .status()
            .expect("the probe runs");
        assert!(status.success());
        assert!(alive.exists(), "the probe sees the running runner");
        fs::remove_file(&alive).expect("the probe's mark is removed");
        for (file, held) in [
            ("supervised.pid", "the attempt"),
            ("grandchild.pid", "the attempt's worker"),
        ] {
            let process = pid_in(&fx.state.join(file));
            let ignored = read(&PathBuf::from(format!("/proc/{process}/status")))
                .lines()
                .find_map(|line| line.strip_prefix("SigIgn:"))
                .map(|mask| {
                    u64::from_str_radix(mask.trim(), 16).expect("a SigIgn mask is hexadecimal")
                })
                .expect("the status names SigIgn");
            assert_ne!(
                ignored & (1 << (libc::SIGTERM - 1)),
                0,
                "{held} ignores SIGTERM: {ignored:x}"
            );
        }
    };
    interrupt(
        &fx,
        &Point {
            ready: fx.state.join("grandchild.pid"),
            plan: r#"{"base": {"attempt": "stubborn"}}"#,
            call: Call {
                env: Some(env),
                ..Call::default()
            },
            again: true,
            before: &control,
            ..Point::default()
        },
    );
    assert!(observed.exists());
    assert!(!alive.exists());
    assert_gone(pid_in(&fx.state.join("grandchild.pid")));
    assert_gone(pid_in(&fx.state.join("supervised.pid")));
}

#[test]
fn a_sighup_or_sigint_during_an_attempt_stops_the_leg_and_removes_the_worktrees() {
    let fx = Fixture::new();
    for signal in [libc::SIGHUP, libc::SIGINT] {
        let _ = fs::remove_file(fx.state.join("grandchild.pid"));
        interrupt(
            &fx,
            &Point {
                ready: fx.state.join("grandchild.pid"),
                plan: r#"{"base": {"attempt": "hang"}}"#,
                signal,
                ..Point::default()
            },
        );
        assert_gone(pid_in(&fx.state.join("grandchild.pid")));
    }
}

/// When SIGTERM arrives during the overlay checkout, the run waits for the checkout to finish and
/// exits before the build.
#[test]
fn a_sigterm_during_the_overlay_waits_for_it_and_starts_no_leg() {
    let fx = Fixture::new();
    let finished = fx.state.join("overlay-finished");
    let place = fx.place("overlay");
    let hold = place.hold();
    let env = fx.git_wrapper(&format!(
        "GIT \"$@\"\nstatus=$?\ncase \"$*\" in \"{HOOKLESS}--literal-pathspecs checkout \"*)\n  \
         {hold}sleep 1; touch '{}' ;;\nesac\nexit \"$status\"\n",
        finished.display()
    ));
    interrupt(
        &fx,
        &Point {
            place: Some(&place),
            call: Call {
                env: Some(env),
                ..Call::default()
            },
            ..Point::default()
        },
    );
    assert!(
        place.released().exists(),
        "the signal was sent inside the checkout"
    );
    assert!(finished.exists());
    assert_eq!(fx.build_legs(), Vec::<String>::new());
    let quiet = fx.git_wrapper(&format!(
        "GIT \"$@\"\nstatus=$?\ncase \"$*\" in \"{HOOKLESS}--literal-pathspecs checkout \"*)\n  sleep 1 ;;\n\
         esac\nexit \"$status\"\n"
    ));
    let done = fx.tool(&Call {
        env: Some(quiet),
        ..Call::default()
    });
    assert_eq!(done.code, 0, "{}", done.shown());
    assert_eq!(fx.build_legs(), ["base", "head"]);
}

/// When SIGTERM arrives during the head worktree's add, the run waits for that Git step to finish,
/// then removes both worktrees.
#[test]
fn a_sigterm_between_legs_starts_no_head_leg_and_removes_the_worktrees() {
    let fx = Fixture::new();
    let finished = fx.state.join("add-finished");
    let place = fx.place("between");
    let hold = place.hold();
    let env = fx.git_wrapper(&format!(
        "GIT \"$@\"\nstatus=$?\ncase \"$*\" in \"{HOOKLESS}worktree add --quiet --detach \"*/head\" \"*)\n  \
         GIT worktree lock \"$7\"; {hold}sleep 1; touch '{}' ;;\nesac\n\
         exit \"$status\"\n",
        finished.display()
    ));
    interrupt(
        &fx,
        &Point {
            place: Some(&place),
            call: Call {
                env: Some(env),
                ..Call::default()
            },
            ..Point::default()
        },
    );
    assert!(
        place.released().exists(),
        "the signal was sent inside the add"
    );
    assert!(finished.exists());
    assert_eq!(fx.build_legs(), ["base"]);
}

/// If temporary directory creation fails, red-green refuses the run and writes a receipt with an empty
/// `legs` object. A SIGTERM recorded while the directory is made stops the run, and the cleanup
/// removes that directory.
#[test]
fn a_temporary_directory_step_is_shielded_and_its_failure_is_refused() {
    let fx = Fixture::new();
    let made = fx.state.join("made.txt");
    let env = fx.with_env(&[(MAKE_TEMP, OsStr::new("fail")), (MADE, made.as_os_str())]);
    let done = fx.red_green(&Call {
        env: Some(env),
        ..Call::default()
    });
    assert_eq!(done.code, 1, "{}", done.shown());
    assert_eq!(
        done.stdout,
        "red-green refused: a leg could not run: no temporary directory\n"
    );
    assert!(
        fx.repo
            .join("target/red-green/build/red-green.lock")
            .is_file()
    );
    let (_, receipt) = fx.receipt(&done);
    assert_eq!(keys(at(&receipt, "legs")), Vec::<String>::new());
    assert_eq!(read(&made), format!("{}\n", fx.tmp.display()));
    fx.assert_checkout_unchanged();
    let fx = Fixture::new();
    let made = fx.state.join("made.txt");
    let env = fx.with_env(&[(MAKE_TEMP, OsStr::new("signal")), (MADE, made.as_os_str())]);
    let done = fx.red_green(&Call {
        env: Some(env),
        ..Call::default()
    });
    stopped(&fx, &done, libc::SIGTERM);
    let lines: Vec<PathBuf> = read(&made).lines().map(PathBuf::from).collect();
    let [parent, directory] = &lines[..] else {
        panic!("the maker logs its parent and its directory: {lines:?}");
    };
    assert_eq!(parent, &fx.tmp);
    assert_eq!(directory.parent(), Some(fx.tmp.as_path()));
    assert!(!directory.exists());
    assert_eq!(fx.build_legs(), Vec::<String>::new());
}

/// Whether the lessor's write lease holds the read of the `leg`'s evidence at `place` for the
/// case's signal. On a mount that grants no lease nothing holds that read, and the arm is not
/// run, by [`not_run`]: it says so on standard error, gives no verdict on the held read, and
/// fails a run that asks for each case's body.
fn read_held(lessor: &mut Lessor, place: &Place, leg: &str) -> bool {
    let held = lessor.leased(place);
    if !held {
        not_run(&format!(
            "the mount grants no write lease, so nothing holds the read of the {leg}'s evidence"
        ));
    }
    held
}

/// Sends SIGTERM during the read of the base leg's evidence, behind its runner's exit, and
/// holds the run to the base's judgment and a stop ahead of the head leg. With `refused` the
/// lessor takes no lease, as on a mount that grants none.
fn signal_during_the_base_s_read(refused: bool) {
    let fx = Fixture::new();
    fx.plan(r#"{"base": {"stub": "leased"}}"#);
    let place = fx.place("base-leased");
    let mut lessor = fx.lessor(&place, refused);
    let running = fx.spawn(&Call {
        env: Some(stub_env(&fx, &[])),
        ..Call::default()
    });
    if read_held(&mut lessor, &place, "base") {
        running.signal_at(&place, libc::SIGTERM);
        let done = running.finish();
        lessor.finish();
        stopped(&fx, &done, libc::SIGTERM);
        assert!(place.released().exists());
        assert!(place.freed().exists());
        assert_eq!(fx.build_legs(), ["base"]);
    } else {
        running.finish();
        lessor.finish();
    }
}

/// If SIGTERM arrives during the read of the base leg's evidence after the runner exits, red-green
/// finishes judging the base and stops before the head leg starts. The read is held by a write lease
/// on the leg's standard output, for whose holder the read waits: the run still lives when the
/// lease is let go behind the signal. On a mount that grants no lease that arm is not run, and
/// says so; the case below holds the read there. SIGTERM during runner execution stops the leg.
#[test]
fn a_signal_waits_once_the_runner_has_exited() {
    signal_during_the_base_s_read(false);
    let fx = Fixture::new();
    interrupt(
        &fx,
        &Point {
            ready: fx.state.join("grandchild.pid"),
            plan: r#"{"base": {"attempt": "hang"}}"#,
            ..Point::default()
        },
    );
    assert_gone(pid_in(&fx.state.join("grandchild.pid")));
}

/// The two runs whose last leg's read a case holds: the leg, the fixture's plan, the run's exit
/// code and the opening of its line on standard output. The head leg of a proven run, and the
/// base leg of a run refused for a passing base.
const LAST_LEGS: [(&str, &str, i32, &str); 2] = [
    (
        "head",
        r#"{"base": {"stub": "real"}, "head": {"stub": "leased"}}"#,
        0,
        "red-green: ",
    ),
    (
        "base",
        r#"{"base": {"stub": "leased", "attempt": "pass"}}"#,
        1,
        "red-green refused: the test passes on the base",
    ),
];

/// Sends SIGTERM during the read of the last leg's evidence, behind its runner's exit, for each
/// run of [`LAST_LEGS`], and holds each run to its whole end. With `refused` the lessor takes
/// no lease, as on a mount that grants none.
fn signal_during_the_last_leg_s_read(refused: bool) {
    for (last, plan, code, line) in LAST_LEGS {
        let fx = Fixture::new();
        fx.plan(plan);
        let place = fx.place(&format!("{last}-leased"));
        let mut lessor = fx.lessor(&place, refused);
        let running = fx.spawn(&Call {
            env: Some(stub_env(&fx, &[])),
            ..Call::default()
        });
        if !read_held(&mut lessor, &place, last) {
            running.finish();
            lessor.finish();
            continue;
        }
        running.signal_at(&place, libc::SIGTERM);
        let done = running.finish();
        lessor.finish();
        assert_eq!(done.code, code, "{last}: {}", done.shown());
        assert!(done.stdout.starts_with(line), "{last}: {}", done.shown());
        assert!(place.released().exists(), "{last}");
        assert!(place.freed().exists(), "{last}");
        let (_, receipt) = fx.receipt(&done);
        assert_eq!(
            text(at(&receipt, "result")) == "proven",
            code == 0,
            "{last}"
        );
        fx.assert_checkout_unchanged();
    }
}

/// If SIGTERM arrives during the read of the last leg's evidence after its runner exits, red-green
/// finishes the run: the head leg of a proven run, and the base leg of a run refused for a passing
/// base. The read is held by a write lease on the leg's standard output, as in the case above,
/// and on a mount that grants no lease each arm is not run, and says so.
#[test]
fn a_signal_after_the_head_runner_exits_lets_the_run_finish() {
    signal_during_the_last_leg_s_read(false);
}

/// The thread of `running` that runs the tool, traced from ahead of the run's first step, so
/// that the case can hold that thread at its open of a leg's standard output where no lease
/// holds the read. At the seize no leg has started. Where the host lets no process trace its
/// child nothing holds the read, and the arm is not run, by [`not_run`].
#[cfg(target_env = "gnu")]
fn traced(fx: &Fixture, running: &Running, place: &Place, leg: &str) -> Option<Trace> {
    let unstarted = || assert_eq!(fx.build_legs(), Vec::<String>::new(), "{leg}");
    let refused = match running.traced(place, unstarted) {
        Ok(trace) => return Some(trace),
        Err(refused) => refused,
    };
    not_run(&format!(
        "no lease holds the read of the {leg}'s evidence, and the host lets no process trace its \
         child: {refused}"
    ));
    None
}

/// Runs the traced thread to the regular-file reader's open of the attempt output that the
/// leg's stub named, and sends SIGTERM while the trace holds the thread ahead of that open. The
/// held call is that open by its path, as the call gives it. The lessor holds no lease, and no
/// process that the thread started on its way is traced: the trace reaches the one thread. The
/// trace is off when this returns, ahead of the case's assertions on the run.
#[cfg(target_env = "gnu")]
fn signal_at_the_traced_open(running: &Running, lessor: &mut Lessor, place: &Place, trace: Trace) {
    let mut trace = trace;
    let held = trace.run_to_open(|path| place.names_output(path), || place.refuse_failed());
    assert!(held.ends_with("attempt-1.stdout"), "{}", held.display());
    assert!(!lessor.leased(place), "no lease holds the read");
    let started = trace.children().to_vec();
    assert!(!started.is_empty(), "the traced thread started its runner");
    let untraced = started.iter().all(|(_, tracer)| *tracer == 0);
    assert!(
        untraced,
        "a process the thread started is traced: {started:?}"
    );
    running.signal_traced(place, libc::SIGTERM, trace);
}

/// The arm of [`signal_during_the_base_s_read`] on a mount that grants no lease: the lessor
/// takes none, and the case's trace of the role's thread holds the read.
#[cfg(target_env = "gnu")]
fn signal_during_the_base_s_traced_read() {
    let fx = Fixture::new();
    fx.plan(r#"{"base": {"stub": "leased"}}"#);
    let place = fx.place("base-leased");
    let mut lessor = fx.lessor(&place, true);
    let running = fx.spawn(&Call {
        env: Some(stub_env(&fx, &[(TRACED, place.prefix())])),
        ..Call::default()
    });
    let Some(trace) = traced(&fx, &running, &place, "base") else {
        running.finish();
        lessor.finish();
        return;
    };
    signal_at_the_traced_open(&running, &mut lessor, &place, trace);
    let done = running.finish();
    lessor.finish();
    stopped(&fx, &done, libc::SIGTERM);
    assert!(place.released().exists());
    assert!(place.freed().exists());
    assert_eq!(fx.build_legs(), ["base"]);
}

/// The read of the base leg's evidence is held where no lease holds it, so the signal is sent
/// during that read on a mount that grants no lease as well. The lessor takes no lease, as on
/// such a mount, and the case traces the one thread of the role that runs the tool, from ahead
/// of the run's first step, and stops it at the regular-file reader's open of the leg's
/// standard output. SIGTERM is sent while the thread stands there: red-green finishes judging
/// the base and stops before the head leg starts, and the run lives behind the detach. The
/// runner that the thread started is not traced. A case that sends its signal only under a
/// lease ends this arm with no signal sent.
#[cfg(target_env = "gnu")]
#[test]
fn a_signal_waits_once_the_runner_has_exited_where_no_lease_holds_the_read() {
    signal_during_the_base_s_traced_read();
}

/// The read of the last leg's evidence is held where no lease holds it: the lessor takes no
/// lease, and the case's trace of the role's thread stops it at the reader's open of the leg's
/// standard output while SIGTERM is sent. Red-green finishes the run, for the head leg of a
/// proven run and for the base leg of a run refused for a passing base. A case that sends its
/// signal only under a lease ends both arms with no signal sent.
#[cfg(target_env = "gnu")]
#[test]
fn a_signal_after_the_last_runner_exits_lets_the_run_finish_where_no_lease_holds_the_read() {
    for (last, plan, code, line) in LAST_LEGS {
        let fx = Fixture::new();
        fx.plan(plan);
        let place = fx.place(&format!("{last}-leased"));
        let mut lessor = fx.lessor(&place, true);
        let running = fx.spawn(&Call {
            env: Some(stub_env(&fx, &[(TRACED, place.prefix())])),
            ..Call::default()
        });
        let Some(trace) = traced(&fx, &running, &place, last) else {
            running.finish();
            lessor.finish();
            continue;
        };
        signal_at_the_traced_open(&running, &mut lessor, &place, trace);
        let done = running.finish();
        lessor.finish();
        assert_eq!(done.code, code, "{last}: {}", done.shown());
        assert!(done.stdout.starts_with(line), "{last}: {}", done.shown());
        assert!(place.released().exists(), "{last}");
        assert!(place.freed().exists(), "{last}");
        let (_, receipt) = fx.receipt(&done);
        assert_eq!(
            text(at(&receipt, "result")) == "proven",
            code == 0,
            "{last}"
        );
        fx.assert_checkout_unchanged();
    }
}

/// The variable under which [`an_arm_that_nothing_holds_is_not_run_and_fails_a_run_that_asks_for_its_body`]
/// starts itself again as an arm that nothing holds: `lease` for the arm of a lessor that takes
/// no lease, `trace` for the arm of a trace that the host refuses.
const UNHELD: &str = "RED_GREEN_UNHELD_ARM";

/// Where nothing holds the read of a leg's evidence, an arm that sends its signal during that
/// read is not run: it says so, and a run that asks for each case's body fails there. The case
/// starts itself as a child for two arms of the base leg's read. In the first the lessor takes
/// no lease, as on a mount that grants none. In the second it takes none either, and a filter
/// on the child's thread answers `ptrace` with `EPERM`, as a host that lets no process trace
/// its child does. The child with no `KESTRIKE_REQUIRE_BODY` ends well, and its standard error
/// says `not run` with the reason. The child under `KESTRIKE_REQUIRE_BODY` fails by the words
/// of a body that was required. An arm that ends quietly where nothing held its read passes
/// under both and counts as a case that sent its signal.
#[test]
fn an_arm_that_nothing_holds_is_not_run_and_fails_a_run_that_asks_for_its_body() {
    match std::env::var(UNHELD).as_deref() {
        Ok("lease") => return signal_during_the_base_s_read(true),
        #[cfg(target_env = "gnu")]
        Ok(_) => {
            crate::process_support::call_answered(libc::SYS_ptrace, libc::EPERM);
            return signal_during_the_base_s_traced_read();
        }
        _ => {}
    }
    let name = "red_green::signals::\
                an_arm_that_nothing_holds_is_not_run_and_fails_a_run_that_asks_for_its_body";
    let lease = "the mount grants no write lease, so nothing holds the read of the base's evidence";
    #[cfg(target_env = "gnu")]
    let trace = "no lease holds the read of the base's evidence, and the host lets no process \
                 trace its child: Operation not permitted";
    let arms = [
        ("lease", lease),
        #[cfg(target_env = "gnu")]
        ("trace", trace),
    ];
    for (arm, reason) in arms {
        for required in [false, true] {
            let mut child = Command::new(std::env::current_exe().expect("the test executable"));
            child
                .args(["--exact", name, "--nocapture", "--test-threads=1"])
                .env(UNHELD, arm)
                .env_remove("KESTRIKE_REQUIRE_BODY");
            if required {
                child.env("KESTRIKE_REQUIRE_BODY", "1");
            }
            let done = Running::start(child).finish();
            let (code, said) = match required {
                false => (0, format!("not run: {reason}")),
                true => (
                    101,
                    format!(
                        "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
                    ),
                ),
            };
            assert_eq!(done.code, code, "{arm} {required}: {}", done.shown());
            assert!(
                done.stderr.contains(&said),
                "{arm} {required}: {}",
                done.shown()
            );
        }
    }
}

/// Red-green handles a signal recorded during spawn as soon as it registers the runner: the first
/// recorded signal determines red-green's exit status, and red-green reaps the runner before it exits.
/// If spawn fails, red-green uses the first recorded signal to determine its exit status; with no
/// signal recorded, red-green refuses the run. A runner the start has already reaped gets no SIGTERM,
/// and the run still exits 143.
#[test]
fn a_signal_during_a_spawn_takes_effect_once_the_runner_is_registered() {
    let fx = Fixture::new();
    let spawned = fx.state.join("spawned.txt");
    let env = fx.with_env(&[
        (SPAWN, OsStr::new("signal")),
        (SPAWNED, spawned.as_os_str()),
    ]);
    let done = fx.red_green(&Call {
        env: Some(env),
        ..Call::default()
    });
    stopped(&fx, &done, libc::SIGINT);
    assert_eq!(
        state_of(pid_in(&spawned)),
        None,
        "the run reaped the started runner"
    );
    let fx = Fixture::new();
    let env = fx.with_env(&[(SPAWN, OsStr::new("fail"))]);
    let done = fx.red_green(&Call {
        env: Some(env),
        ..Call::default()
    });
    stopped(&fx, &done, libc::SIGTERM);
    assert_eq!(fx.build_legs(), Vec::<String>::new());
    let env = fx.with_env(&[(SPAWN, OsStr::new("error"))]);
    let done = fx.red_green(&Call {
        env: Some(env),
        ..Call::default()
    });
    assert_eq!(done.code, 1, "{}", done.shown());
    assert_eq!(
        done.stdout,
        "red-green refused: a leg could not run: spawn failed\n"
    );
    assert_eq!(fx.receipts().len(), 1);
    let fx = Fixture::new();
    let env = fx.with_env(&[(SPAWN, OsStr::new("reaped"))]);
    let done = fx.red_green(&Call {
        env: Some(env),
        ..Call::default()
    });
    stopped(&fx, &done, libc::SIGTERM);
    assert_eq!(fx.build_legs(), ["base"]);
}

/// `Shell::start` launches the shell with SIGTERM's default action, piped stdin and the fixture's
/// environment, in the fixture's state directory. The shell's `$0` is this test executable and its
/// environment names the fixture's directory of starts in [`STANDIN_STARTS`], which the recorder's
/// shell texts read. Its `PATH` names one directory, which does not exist: a shell text starts each
/// program by its whole path, and one that started a program by its name, an interpreter of the host
/// among them, would find none. The guard sends it SIGKILL through a pidfd when the case ends or
/// unwinds.
struct Shell {
    child: Child,
    _guard: Pinned,
}

impl Shell {
    fn start(fx: &Fixture, script: &str, args: &[&str]) -> Self {
        let child = Command::new("/usr/bin/env")
            .args(["--default-signal=TERM", "/bin/sh", "-c", script])
            .arg(std::env::current_exe().expect("the test executable is known"))
            .args(args)
            .env_clear()
            .envs(fx.env.iter().cloned())
            .env(STANDIN_STARTS, &fx.starts)
            .env("PATH", fx.root.join("no-programs"))
            .current_dir(&fx.state)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .expect("the shell starts");
        let guard = Pinned::child(&child);
        Self {
            child,
            _guard: guard,
        }
    }

    fn id(&self) -> libc::pid_t {
        libc::pid_t::try_from(self.child.id()).expect("a process id fits pid_t")
    }

    fn ended(&mut self, what: &str) -> ExitStatus {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().expect("the shell is polled") {
                return status;
            }
            assert!(start.elapsed() < ENDS, "{what} ended within {ENDS:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// `let_go` closes the shell's standard input, which ends a `read` the shell waits in, and
    /// returns the shell's exit status. It panics if a poll finds the shell still running and
    /// elapsed time has reached [`ENDS`].
    fn let_go(&mut self, what: &str) -> ExitStatus {
        drop(self.child.stdin.take());
        self.ended(what)
    }
}

/// A shell runs the recorder for the leg `$1` as its child and waits for it, then for a line or EOF
/// on stdin, and exits 0. A shell that a signal ends shows that signal in its status in place of the
/// exit 0.
fn recording() -> String {
    format!("{} wait; read line; exit 0", recorder_child())
}

/// The bystander's id in the record models a stale parent record: the kernel can reassign the
/// parent's id after the parent exits. The bystander and the `reaped` starter wait in `read` and exit
/// 0 once the case lets them go, so a signal that reached one shows in its status. In the row
/// `reaped` the stand-in ends between the pin and the second check. If the starter exits before the
/// stand-in records its parent, the test process adopts the stand-in, and `recorded_parent` refuses
/// that adoptive parent.
#[test]
fn a_signal_by_a_stand_in_s_record_reaches_the_parent_the_kernel_names_and_no_other_process() {
    let fx = Fixture::new();
    let recording = recording();
    let record = |leg: &str| {
        wait_for(&fx.state.join(format!("{leg}.standin")));
        fx.record(leg).expect("the stand-in's record reads")
    };
    let held = |standin: libc::pid_t| {
        fx.pinned_id(standin)
            .expect("the stand-in carries the fixture's state directory")
    };
    let refusal = |refused: io::Error, text: &str| {
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
        assert!(refused.to_string().contains(text), "{refused}");
    };

    let mut parent = Shell::start(&fx, &recording, &["living"]);
    let (standin, recorded) = record("living");
    let _living = held(standin);
    assert_eq!(recorded, parent.id());
    let pin = fx
        .recorded_parent("living")
        .expect("the kernel names the recorded parent");
    assert_eq!(pin.pid, recorded);
    assert_eq!(pin.signal(libc::SIGTERM).ok(), Some(true));
    let status = parent.ended("the living parent");
    assert_eq!(
        status.signal(),
        Some(libc::SIGTERM),
        "the living parent ended with {status}"
    );
    drop(pin);

    let mut bystander = Shell::start(&fx, "read line; exit 0", &[]);
    let mut starter = Shell::start(&fx, &recording, &["other"]);
    let (standin, _) = record("other");
    let other = held(standin);
    write(
        &fx.state.join("other.standin"),
        format!("{standin} {}\n", bystander.id()),
    );
    let refused = fx
        .recorded_parent("other")
        .expect_err("the record names a process that is not the stand-in's parent");
    refusal(refused, "at the first check");
    let status = bystander.let_go("the bystander");
    assert!(status.success(), "the bystander ended with {status}");
    assert_eq!(other.signal(libc::SIGKILL).ok(), Some(true));
    let status = starter.let_go("the bystander's starter");
    assert!(status.success(), "the starter ended with {status}");

    let mut starter = Shell::start(&fx, &recording, &["reaped"]);
    let (standin, _) = record("reaped");
    let ending = held(standin);
    let refused = fx
        .recorded_parent_with("reaped", || {
            assert_eq!(ending.signal(libc::SIGKILL).ok(), Some(true));
            let start = Instant::now();
            while !matches!(Stat::read(standin), Ok(None)) {
                assert!(start.elapsed() < ENDS, "the starter reaps its stand-in");
                std::thread::sleep(Duration::from_millis(10));
            }
        })
        .expect_err("the stand-in ended behind the pin");
    refusal(refused, "at the second check");
    let status = starter.let_go("the refused parent");
    assert!(status.success(), "the refused parent ended with {status}");

    let waiting = format!(
        "i=0; while [ ! -e go ]; do [ $i -lt 600 ] || exit 1; /usr/bin/sleep 0.05; i=$((i + 1)); \
         done; {}",
        recorder_exec()
    );
    let late = "/bin/sh -c \"$2\" \"$0\" \"$1\" & exit 0";
    let status = Shell::start(&fx, late, &["orphan", &waiting]).ended("the late starter");
    assert!(status.success(), "the starter ended with {status}");
    write(&fx.state.join("go"), "");
    let (standin, recorded) = record("orphan");
    let _orphan = held(standin);
    assert_eq!(
        u32::try_from(recorded).ok(),
        Some(std::process::id()),
        "this process had adopted the stand-in when it recorded its parent"
    );
    let refused = fx
        .recorded_parent("orphan")
        .expect_err("the record names the process that adopted the stand-in");
    refusal(refused, "which adopts orphans");
}

#[test]
fn a_marker_that_is_no_regular_file_or_holds_no_canonical_ids_is_refused() {
    let fx = Fixture::new();
    let at = |name: &str| fx.state.join(name);
    write(&at("whole.standin"), "12 34\n");
    assert_eq!(fx.record("whole").ok(), Some((12, 34)));
    std::os::unix::fs::symlink(at("whole.standin"), at("link.standin")).expect("the link is made");
    let fifo = std::ffi::CString::new(at("fifo.standin").into_os_string().into_encoded_bytes())
        .expect("a path holds no NUL");
    // SAFETY: `mkfifo` reads the NUL-terminated `fifo`, which outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    for (leg, text) in [
        ("short", "12 34"),
        ("signed", "12 +34\n"),
        ("padded", "012 34\n"),
        ("spaced", "12  34\n"),
        ("zero", "0 34\n"),
        ("one", "12\n"),
    ] {
        write(&at(&format!("{leg}.standin")), text);
    }
    let start = Instant::now();
    for leg in [
        "link", "fifo", "short", "signed", "padded", "spaced", "zero", "one",
    ] {
        assert!(fx.record(leg).is_err(), "{leg}");
    }
    for text in ["007", "+7", "7\n", "1", "0", "-7", ""] {
        write(&at("holder.pid"), text);
        let refused = fx.pinned(&at("holder.pid")).expect_err("the id is refused");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{text:?}");
    }
    assert!(start.elapsed() < ENDS, "each refusal returns at once");
}

/// A runner that answers the run's SIGTERM with exit 2 and the verdict of a group it cannot stop ends
/// the run with exit 1 and a line that quotes the verdict. A runner that answers with the same exit
/// and other words, or with exit 5 and the same words, ends it as the interruption.
#[test]
fn a_runner_that_cannot_stop_its_group_is_a_failed_stop_and_no_interruption() {
    let unstopped =
        "rejected input: supervise: the group of x cannot be stopped: its leader outlived the stop";
    for (code, verdict, failed) in [
        (2, unstopped, true),
        (2, "rejected input: the build named 0 executables", false),
        (5, unstopped, false),
    ] {
        let fx = Fixture::new();
        let ready = fx.state.join("runner-ready");
        let stub = fx.root.join("unstopped-runner");
        super::support::executable(
            &stub,
            &format!(
                "#!/bin/sh\ntrap 'printf \"%s\\n\" \"{verdict}\"; exit {code}' TERM\n: > {}\nwhile :; do \
                 /bin/sleep 0.05; done\n",
                shell_word(&ready)
            ),
        );
        let running = fx.spawn(&Call {
            env: Some(fx.with_env(&[(PROGRAM, stub.as_os_str())])),
            ..Call::default()
        });
        wait_for(&ready);
        running.signal(libc::SIGTERM);
        let done = running.finish();
        if failed {
            assert_eq!(done.code, 1, "{}", done.shown());
            assert_eq!(done.stdout, "", "{}", done.shown());
            assert!(
                done.stderr.contains(&format!(
                    "red-green: the runner could not stop its process group: {unstopped}"
                )),
                "{}",
                done.shown()
            );
            assert_eq!(fx.receipts(), Vec::<PathBuf>::new());
            fx.assert_checkout_unchanged();
        } else {
            stopped(&fx, &done, libc::SIGTERM);
        }
        assert_eq!(fx.worktrees(), 1, "{}", done.shown());
    }
}
