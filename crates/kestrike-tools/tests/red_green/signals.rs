//! These tests cover build-lock lifetime and signal handling.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use super::standins::{recorder, stub_runner};
use super::support::{
    Call, Done, Fixture, HOOKLESS, MADE, MAKE_TEMP, Place, SPAWN, SPAWNED, assert_alive,
    assert_gone, at, keys, kill, pid_in, private_dir, read, root, state_of, text, wait_for, write,
};
use crate::process_support::{Pinned, Stat};

pub fn stub_top(fx: &Fixture) -> PathBuf {
    let top = fx.root.join("top");
    let scripts = top.join("scripts");
    if !scripts.exists() {
        private_dir(&top);
        private_dir(&scripts);
        fs::copy(
            root().join("scripts/select-tests.py"),
            scripts.join("select-tests.py"),
        )
        .expect("the selector is copied");
        write(
            &scripts.join("reproduce-test.py"),
            stub_runner(&root().join("scripts/reproduce-test.py")),
        );
    }
    top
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
            assert_alive(pid_in(ready));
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
    let runner = Orphan(
        fx.recorded_parent("base")
            .expect("the build's stand-in still has the runner it recorded as its parent"),
    );
    assert_alive(runner.0.pid);
    let second = second_run_waits(&fx);
    assert_eq!(
        runner.0.signal(libc::SIGTERM).ok(),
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

/// A pidfd pins the process-group leader. `Orphan::drop` sends SIGKILL to the group when this test
/// process is the leader's parent, the leader leads its own group and the pidfd then shows it
/// unreaped. An unreaped process keeps its id, so the record read ahead of that probe was the
/// leader's own; this test process is the one waiter of a child it adopted and waits for none, so the
/// id names the leader's group at the send. `Orphan::drop` returns when either check fails.
struct Orphan(Pinned);

impl Drop for Orphan {
    fn drop(&mut self) {
        let own = libc::pid_t::try_from(std::process::id()).expect("a process id fits pid_t");
        let leader = self.0.pid;
        let adopted = matches!(
            Stat::read(leader),
            Ok(Some(stat)) if stat.parent == own && stat.group == leader
        );
        if adopted && matches!(self.0.signal(0), Ok(true)) {
            kill(-leader, libc::SIGKILL);
        }
    }
}

/// A build keeps the build lock after SIGKILL terminates its runner. The first run reports the base
/// leg as incomplete, and a second run waits for the build lock.
#[test]
fn a_build_left_by_a_killed_runner_keeps_the_build_lock() {
    let fx = Fixture::new();
    fx.plan(r#"{"base": {"build_hang": true}}"#);
    let first = fx.spawn_tool(&Call::default());
    wait_for(&fx.state.join("grandchild.pid"));
    let orphan = Orphan(
        fx.pinned(&fx.state.join("supervised.pid"))
            .expect("the build's stand-in carries the fixture's state directory"),
    );
    drop(
        fx.signal_recorded_parent("base", libc::SIGKILL)
            .expect("the runner the build's stand-in recorded takes SIGKILL"),
    );
    let done = first.finish();
    assert_eq!(done.code, 1, "{}", done.shown());
    assert!(
        done.stdout
            .contains("the runner did not complete the base leg: exit -9"),
        "{}",
        done.shown()
    );
    assert_eq!(state_of(orphan.0.pid), Some('S'));
    let second = second_run_waits(&fx);
    drop(orphan);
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

/// A SIGTERM during an attempt that ignores SIGTERM stops the leg: the run waits through a second
/// SIGTERM for the runner's exit before the first worktree removal.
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

/// If SIGTERM arrives during the base artifact read after the runner exits, red-green finishes judging
/// the base and stops before the head leg starts. SIGTERM during runner execution stops the leg.
#[test]
fn a_signal_waits_once_the_runner_has_exited() {
    let fx = Fixture::new();
    fx.plan(r#"{"base": {"stub": "fifo"}}"#);
    let place = fx.place("base-fed");
    let running = fx.spawn_tool(&Call {
        top: Some(stub_top(&fx)),
        ..Call::default()
    });
    running.signal_at(&place, libc::SIGTERM);
    let done = running.finish();
    stopped(&fx, &done, libc::SIGTERM);
    assert!(place.released().exists());
    assert!(fx.state.join("base-fed.written").exists());
    assert_eq!(fx.build_legs(), ["base"]);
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

/// If SIGTERM arrives during the last leg's artifact read after its runner exits, red-green finishes
/// the run: the head leg of a proven run, and the base leg of a run refused for a passing base.
#[test]
fn a_signal_after_the_head_runner_exits_lets_the_run_finish() {
    for (last, plan, code, line) in [
        (
            "head",
            r#"{"base": {"stub": "real"}, "head": {"stub": "fifo"}}"#,
            0,
            "red-green: ",
        ),
        (
            "base",
            r#"{"base": {"stub": "fifo", "attempt": "pass"}}"#,
            1,
            "red-green refused: the test passes on the base",
        ),
    ] {
        let fx = Fixture::new();
        fx.plan(plan);
        let place = fx.place(&format!("{last}-fed"));
        let running = fx.spawn_tool(&Call {
            top: Some(stub_top(&fx)),
            ..Call::default()
        });
        running.signal_at(&place, libc::SIGTERM);
        let done = running.finish();
        assert_eq!(done.code, code, "{last}: {}", done.shown());
        assert!(done.stdout.starts_with(line), "{last}: {}", done.shown());
        assert!(place.released().exists(), "{last}");
        assert!(
            fx.state.join(format!("{last}-fed.written")).exists(),
            "{last}"
        );
        let (_, receipt) = fx.receipt(&done);
        assert_eq!(
            text(at(&receipt, "result")) == "proven",
            code == 0,
            "{last}"
        );
        fx.assert_checkout_unchanged();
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

/// The script gets the recording stand-in's Python text as `$1` and `leg` as `$2`, and starts in the
/// fixture's state directory.
fn recording(fx: &Fixture, script: &str, leg: &str) -> Child {
    Command::new("/bin/sh")
        .args(["-c", script, "sh", &recorder(), leg])
        .env_clear()
        .envs(fx.env.iter().cloned())
        .current_dir(&fx.state)
        .stdin(Stdio::null())
        .spawn()
        .expect("the starting shell starts")
}

/// The bystander's id in the record models a stale parent record: the kernel can reassign the
/// parent's id after the parent exits. If the starter exits before the stand-in records its parent,
/// the test process adopts the stand-in. `Fixture::signal_recorded_parent` refuses to signal that
/// adoptive parent.
#[test]
fn a_signal_by_a_stand_in_s_record_reaches_the_parent_the_kernel_names_and_no_other_process() {
    let fx = Fixture::new();
    let record = |leg: &str| {
        wait_for(&fx.state.join(format!("{leg}.standin")));
        fx.record(leg).expect("the stand-in's record reads")
    };
    let held = |standin: libc::pid_t| {
        fx.pinned_id(standin)
            .expect("the stand-in carries the fixture's state directory")
    };
    let under_a_shell = "python3 -c \"$1\" \"$2\" & wait";

    let mut parent = recording(&fx, under_a_shell, "living");
    let (standin, recorded) = record("living");
    let _living = held(standin);
    assert_eq!(u32::try_from(recorded).ok(), Some(parent.id()));
    let sent = fx
        .signal_recorded_parent("living", libc::SIGTERM)
        .expect("the parent the kernel names takes the signal");
    assert_eq!(sent.pid, recorded);
    let status = parent.wait().expect("the living parent is reaped");
    assert_eq!(
        status.signal(),
        Some(libc::SIGTERM),
        "the living parent ended with {status}"
    );
    drop(sent);

    let mut bystander = Command::new("sleep")
        .arg("600")
        .env_clear()
        .envs(fx.env.iter().cloned())
        .stdin(Stdio::null())
        .spawn()
        .expect("the bystander starts");
    let mut starter = recording(&fx, under_a_shell, "other");
    let (standin, _) = record("other");
    let _other = held(standin);
    write(
        &fx.state.join("other.standin"),
        format!("{standin} {}\n", bystander.id()),
    );
    let refused = fx
        .signal_recorded_parent("other", libc::SIGTERM)
        .expect_err("the record names a process that is not the stand-in's parent");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert!(
        refused.to_string().contains("the kernel names"),
        "{refused}"
    );
    bystander.kill().expect("the bystander is killed");
    let status = bystander.wait().expect("the bystander is reaped");
    assert_eq!(
        status.signal(),
        Some(libc::SIGKILL),
        "the bystander ended with {status} before the case killed it"
    );
    starter.kill().expect("the starter is killed");
    let status = starter.wait().expect("the starter is reaped");
    assert_eq!(
        status.signal(),
        Some(libc::SIGKILL),
        "the starter ended with {status} before the case killed it"
    );

    let late = "/bin/sh -c 'i=0; while [ ! -e go ]; do [ $i -lt 600 ] || exit 1; sleep 0.05; \
                i=$((i + 1)); done; exec python3 -c \"$1\" \"$2\"' sh \"$1\" \"$2\" & exit 0";
    let status = recording(&fx, late, "orphan")
        .wait()
        .expect("the starter is reaped");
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
        .signal_recorded_parent("orphan", libc::SIGTERM)
        .expect_err("the record names the process that adopted the stand-in");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert!(
        refused.to_string().contains("which adopts orphans"),
        "{refused}"
    );
}
