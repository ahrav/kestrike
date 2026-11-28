use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Value};
use kestrike_tools::text::Text;

use super::signals::{stopped, stub_top};
use super::support::{
    Call, Fixture, Running, SPAWN, assert_alive, at, executable, kill, pid_in, private_dir,
    real_git, state_of, text, wait_for, write,
};

fn quoted(path: &Path) -> String {
    json::text(&Value::String(Text::from_os(path.as_os_str())))
}

/// `ignored_mask` is `signals` in the bit layout of a process status's `SigIgn` line.
fn ignored_mask(signals: &[i32]) -> u64 {
    signals.iter().map(|signal| 1u64 << (signal - 1)).sum()
}

fn ignored_of(path: &Path) -> Vec<u64> {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .lines()
        .map(|line| u64::from_str_radix(line.trim(), 16).expect("a SigIgn mask is hexadecimal"))
        .collect()
}

/// A runner copy hits the shell's file size limit before the build starts.
#[test]
fn a_file_size_limit_refuses_the_leg_and_the_worktrees_go() {
    let fx = Fixture::new();
    let limited = fx.start_tool_after(&Call::default(), "trap - XFSZ; ulimit -f 40 || exit 99");
    let done = Running::start(limited).finish();
    assert_eq!(done.code, 1, "{}", done.shown());
    let line = done.line();
    assert!(
        line.starts_with("red-green refused: a leg could not run: ")
            && line.contains("/scripts/")
            && line.contains("(os error 27)"),
        "{line}"
    );
    let (_, receipt) = fx.receipt(&done);
    assert!(text(at(&receipt, "result")).starts_with("refused: a leg could not run: "));
    assert_eq!(fx.build_legs(), Vec::<String>::new());
    fx.assert_checkout_unchanged();
    let unlimited = fx.start_tool_after(&Call::default(), "trap - XFSZ");
    let done = Running::start(unlimited).finish();
    assert_eq!(done.code, 0, "{}", done.shown());
}

#[test]
fn the_cleanup_git_children_start_with_the_handled_signals_ignored() {
    let fx = Fixture::new();
    let (added, removed) = (fx.state.join("add.log"), fx.state.join("remove.log"));
    let env = fx.git_wrapper(&format!(
        "mask=$(awk '/^SigIgn:/ {{ print $2 }}' /proc/$$/status)\ncase \"$*\" in\n  \
         *\"worktree add \"*) echo \"$mask\" >> '{}';;\n  \"worktree remove \"*) echo \"$mask\" >> '{}';;\n\
         esac\nexec GIT \"$@\"\n",
        added.display(),
        removed.display()
    ));
    let done = fx.tool(&Call {
        env: Some(env),
        ..Call::default()
    });
    assert_eq!(done.code, 0, "{}", done.shown());
    let handled = ignored_mask(&[libc::SIGHUP, libc::SIGINT, libc::SIGTERM]);
    let adds = ignored_of(&added);
    assert_eq!(adds.len(), 2);
    assert!(adds.iter().all(|mask| mask & handled == 0), "{adds:x?}");
    let removals = ignored_of(&removed);
    assert_eq!(removals.len(), 2);
    assert!(
        removals.iter().all(|mask| mask & handled == handled),
        "{removals:x?}"
    );
    fx.assert_checkout_unchanged();
}

/// The wrapper deletes itself at the first `worktree remove`, so each later cleanup Git step fails to
/// start; cleanup still empties `fx.tmp`. With the wrapper intact, the tool exits 0 and leaves the
/// checkout unchanged.
#[test]
fn a_cleanup_git_step_that_cannot_start_leaves_the_later_removals_to_run() {
    for deleted in [true, false] {
        let fx = Fixture::new();
        let binaries = fx.root.join("only");
        private_dir(&binaries);
        symlink("/usr/bin/python3", binaries.join("python3")).expect("python3 is linked");
        let delete = if deleted {
            "/usr/bin/rm -f \"$0\""
        } else {
            ":"
        };
        executable(
            &binaries.join("git"),
            &format!(
                "#!/bin/sh\ncase \"$*\" in \"worktree remove \"*) {delete};; esac\nexec '{}' \"$@\"\n",
                real_git().display()
            ),
        );
        let done = fx.tool(&Call {
            env: Some(fx.with_env(&[("PATH", binaries.as_os_str())])),
            ..Call::default()
        });
        assert_eq!(
            fs::read_dir(&fx.tmp).expect("lists").count(),
            0,
            "{}",
            done.shown()
        );
        if deleted {
            assert_eq!(done.code, 1, "{}", done.shown());
            assert_eq!(done.stdout, "", "{}", done.shown());
            assert_eq!(
                done.stderr.lines().last(),
                Some("red-green: git: No such file or directory (os error 2)"),
                "{}",
                done.shown()
            );
        } else {
            assert_eq!(done.code, 0, "{}", done.shown());
            fx.assert_checkout_unchanged();
        }
    }
}

/// The base build leaves a symlink to `sentinel` at the temporary directory's path, and the cleanup
/// preserves the link and the contents of `sentinel/keep`.
#[test]
fn a_link_at_the_temporary_directory_path_stays_with_what_it_names() {
    let fx = Fixture::new();
    let sentinel = fx.root.join("sentinel");
    private_dir(&sentinel);
    write(&sentinel.join("keep"), "kept\n");
    fx.plan(&format!(
        r#"{{"base": {{"link_temp": {}, "build_exit": 101}}}}"#,
        quoted(&sentinel)
    ));
    let done = fx.tool(&Call::default());
    assert_eq!(done.code, 1, "{}", done.shown());
    assert_eq!(
        fs::read_to_string(sentinel.join("keep")).ok().as_deref(),
        Some("kept\n")
    );
    let links: Vec<_> = fs::read_dir(&fx.tmp)
        .expect("lists")
        .map(|entry| entry.expect("an entry lists").path())
        .filter(|path| path.is_symlink())
        .collect();
    assert_eq!(links.len(), 1, "{}", done.shown());
    assert_eq!(fs::read_link(&links[0]).ok(), Some(sentinel));
}

/// SIGTERM takes precedence over Git's exit status 1 in repository discovery (`rev-parse`) and in the
/// listing of the head's files (`ls-tree`). When Git's exit status 1 decides the result, the tool
/// rejects at `rev-parse` (exit 2) and refuses at `ls-tree` (exit 1).
#[test]
fn a_signal_recorded_by_the_end_of_a_git_step_ends_the_run_ahead_of_its_result() {
    for (step, code, line) in [
        (
            "rev-parse --show-toplevel",
            2,
            "red-green rejected: the invoking directory is not",
        ),
        (
            "ls-tree -r -z --full-tree ",
            1,
            "red-green refused: git ls-tree ",
        ),
    ] {
        for signalled in [true, false] {
            let fx = Fixture::new();
            let kill = if signalled {
                fx.signal_tool("TERM")
            } else {
                String::new()
            };
            let env = fx.git_wrapper(&format!(
                "case \"$*\" in \"{step}\"*) {kill}exit 1;; esac\nexec GIT \"$@\"\n"
            ));
            let done = fx.tool(&Call {
                env: Some(env),
                ..Call::default()
            });
            if signalled {
                stopped(&fx, &done, libc::SIGTERM);
            } else {
                assert_eq!(done.code, code, "{step}: {}", done.shown());
                let shown = format!("{}{}", done.stdout, done.stderr);
                assert!(shown.starts_with(line), "{step}: {}", done.shown());
            }
        }
    }
}

#[test]
fn a_start_with_a_handled_signal_ignored_still_records_it() {
    for (name, signal) in [("HUP", libc::SIGHUP), ("INT", libc::SIGINT)] {
        let probe = Command::new("/bin/sh")
            .args([
                "-c",
                &format!("trap '' {name}; exec /usr/bin/cat /proc/self/status"),
            ])
            .output()
            .expect("the probe runs");
        let status = String::from_utf8_lossy(&probe.stdout).into_owned();
        let mask = status
            .lines()
            .find_map(|line| line.strip_prefix("SigIgn:"))
            .map(|mask| u64::from_str_radix(mask.trim(), 16).expect("a SigIgn mask is hexadecimal"))
            .expect("the status names SigIgn");
        assert_eq!(
            mask & ignored_mask(&[signal]),
            ignored_mask(&[signal]),
            "{name}"
        );
        let fx = Fixture::new();
        fx.plan(r#"{"base": {"attempt": "hang"}}"#);
        let running =
            Running::start(fx.start_tool_after(&Call::default(), &format!("trap '' {name}")));
        let grandchild = fx.state.join("grandchild.pid");
        wait_for(&grandchild);
        assert_alive(pid_in(&grandchild));
        running.signal(signal);
        let done = running.finish();
        stopped(&fx, &done, signal);
        super::support::assert_gone(pid_in(&grandchild));
    }
}

/// The stub runner exits while a `sleep` it started holds its standard error. SIGTERM after the
/// runner's reap ends the run at once and leaves the `sleep` running; with no signal, the run waits
/// for the `sleep` and then finishes proven.
#[test]
fn a_runner_that_exits_while_a_descendant_holds_its_pipe() {
    for signalled in [true, false] {
        let fx = Fixture::new();
        fx.plan(r#"{"base": {"stub": "holder"}, "head": {"stub": "real"}}"#);
        let running = fx.spawn_tool(&Call {
            top: Some(stub_top(&fx)),
            ..Call::default()
        });
        let holder_file = fx.state.join("holder.pid");
        wait_for(&holder_file);
        let holder = Holder(pid_in(&holder_file));
        let stub = pid_in(&fx.state.join("stub.pid"));
        let start = Instant::now();
        while state_of(stub).is_some() {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "the stub runner is reaped"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        if signalled {
            running.signal(libc::SIGTERM);
            let done = running.finish();
            stopped(&fx, &done, libc::SIGTERM);
            assert_alive(holder.0);
        } else {
            std::thread::sleep(Duration::from_millis(500));
            assert_alive(running.pid());
            assert!(kill(holder.0, libc::SIGKILL));
            let done = running.finish();
            assert_eq!(done.code, 0, "{}", done.shown());
            fx.assert_checkout_unchanged();
        }
    }
}

/// A signal recorded once a started runner has exited, while a descendant of it still holds a pipe,
/// ends the run at once with 128 plus the signal: the stop finds the runner exited, so it neither
/// signals it nor waits for the held pipe, and the descendant keeps running.
#[test]
fn a_signal_after_the_runner_exits_skips_the_held_pipe() {
    let fx = Fixture::new();
    fx.plan(r#"{"base": {"stub": "holder"}, "head": {"stub": "real"}}"#);
    let env = fx.with_env(&[(SPAWN, std::ffi::OsStr::new("reaped"))]);
    let running = Running::start(fx.start(&Call {
        top: Some(stub_top(&fx)),
        env: Some(env),
        ..Call::default()
    }));
    let holder_file = fx.state.join("holder.pid");
    wait_for(&holder_file);
    let holder = Holder(pid_in(&holder_file));
    let start = Instant::now();
    let done = running.finish();
    assert!(
        start.elapsed() < Duration::from_secs(60),
        "the stop returns while the pipe is held"
    );
    stopped(&fx, &done, libc::SIGTERM);
    assert_alive(holder.0);
}

struct Holder(i32);

impl Drop for Holder {
    fn drop(&mut self) {
        kill(self.0, libc::SIGKILL);
    }
}

#[test]
fn the_attempt_number_names_each_leg_directory() {
    let fx = Fixture::new();
    let done = fx.tool(&Call {
        env: Some(fx.with_env(&[("GITHUB_RUN_ATTEMPT", std::ffi::OsStr::new("2"))])),
        ..Call::default()
    });
    assert_eq!(done.code, 0, "{}", done.shown());
    let (_, receipt) = fx.receipt(&done);
    for leg in ["base", "head"] {
        let artifact = text(at(at(at(&receipt, "legs"), leg), "artifact"));
        assert!(
            artifact.ends_with(&format!("-2-{leg}/artifact.json")),
            "{artifact}"
        );
    }
}

/// With `TMPDIR` unset or empty the run judges `/tmp`: a `/tmp` that all users can write is rejected,
/// and any other is used.
#[test]
fn an_unset_or_empty_temporary_directory_is_tmp() {
    use std::os::unix::fs::MetadataExt;
    let shared = fs::metadata("/tmp").expect("/tmp stats").mode() & 0o022 != 0;
    for empty in [true, false] {
        let fx = Fixture::new();
        let env = if empty {
            fx.with_env(&[("TMPDIR", std::ffi::OsStr::new(""))])
        } else {
            fx.env
                .iter()
                .filter(|(name, _)| name != "TMPDIR")
                .cloned()
                .collect()
        };
        let done = fx.tool(&Call {
            env: Some(env),
            ..Call::default()
        });
        if shared {
            assert_eq!(done.code, 2, "{}", done.shown());
            assert!(
                done.stderr
                    .starts_with("red-green rejected: another user owns or can write /tmp"),
                "{}",
                done.shown()
            );
        } else {
            assert_eq!(done.code, 0, "{}", done.shown());
        }
    }
}

/// A top whose `scripts/` lacks the runner, and a `PATH` that holds no `git`, each end with exit 1 and
/// one line `red-green: MESSAGE` on standard error.
#[test]
fn a_missing_runner_or_git_is_one_line_with_exit_1() {
    let fx = Fixture::new();
    let top = fx.root.join("empty-top");
    private_dir(&top);
    private_dir(&top.join("scripts"));
    let binaries = fx.root.join("no-git");
    private_dir(&binaries);
    symlink("/usr/bin/python3", binaries.join("python3")).expect("python3 is linked");
    for (call, named) in [
        (
            Call {
                top: Some(top),
                ..Call::default()
            },
            "/scripts/reproduce-test.py: ",
        ),
        (
            Call {
                env: Some(fx.with_env(&[("PATH", binaries.as_os_str())])),
                ..Call::default()
            },
            "red-green: git: ",
        ),
    ] {
        let done = fx.tool(&call);
        assert_eq!(done.code, 1, "{}", done.shown());
        assert_eq!(done.stdout, "", "{}", done.shown());
        let lines: Vec<&str> = done.stderr.lines().collect();
        assert_eq!(lines.len(), 1, "{}", done.shown());
        assert!(
            lines[0].starts_with("red-green: ") && lines[0].contains(named),
            "{}",
            lines[0]
        );
    }
}

/// The stub runner's text names the real runner as a Python string literal, so a path that holds an
/// apostrophe, a double quote and a backslash still imports it.
#[test]
fn the_stub_runner_names_a_path_with_quotes_and_a_backslash() {
    let fx = Fixture::new();
    let odd = fx.root.join("it's \"a\" \\ dir");
    private_dir(&odd);
    let real = odd.join("reproduce-test.py");
    fs::copy(
        super::support::root().join("scripts/reproduce-test.py"),
        &real,
    )
    .expect("copied");
    fs::copy(
        super::support::root().join("scripts/select-tests.py"),
        odd.join("select-tests.py"),
    )
    .expect("copied");
    let stub = odd.join("stub.py");
    write(&stub, super::standins::stub_runner(&real));
    let ran = Command::new("python3")
        .arg(&stub)
        .current_dir(&fx.repo)
        .env("FAKE_STATE", &fx.state)
        .output()
        .expect("python3 runs");
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "Traceback (most recent call last): the runner stopped\n",
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
}

/// A result line that `/dev/full` takes no byte of exits 120 and leaves the receipt's result as written;
/// the refusal of a passing base does the same.
#[test]
fn a_result_line_that_cannot_be_written_exits_120() {
    for (plan, result) in [
        ("{}", "proven"),
        (r#"{"base": {"attempt": "pass"}}"#, "refused: "),
    ] {
        let fx = Fixture::new();
        fx.plan(plan);
        let full = fx.start_tool_after(&Call::default(), "exec 1>/dev/full");
        let done = Running::start(full).finish();
        assert_eq!(done.code, 120, "{}", done.shown());
        assert!(
            done.stderr
                .ends_with("red-green: standard output: No space left on device (os error 28)\n"),
            "{}",
            done.shown()
        );
        let (_, receipt) = fx.receipt(&done);
        assert!(text(at(&receipt, "result")).starts_with(result), "{plan}");
    }
}

/// The stand-ins' signal goes only to the process the test names as the tool under test. A shell whose
/// parent is the named process signals it; one whose named process is another, a sleeping child of this
/// test, sends nothing and leaves it running.
#[test]
fn a_stand_in_signals_only_the_tool_the_test_names() {
    let fx = Fixture::new();
    let named = fx.state.join("named.pid");
    let got = fx.state.join("got");
    let snippet = super::support::signal_named(&named, "TERM");
    let outer = |name: &str| {
        format!(
            "trap \"touch '{}'; exit 0\" TERM\n{name}\n/bin/sh -c \"$1\"\nsleep 2\n",
            got.display()
        )
    };
    let control = Command::new("/bin/sh")
        .arg("-c")
        .arg(outer(&format!("echo $$ > '{}'", named.display())))
        .arg("sh")
        .arg(&snippet)
        .status()
        .expect("the control's shell runs");
    assert!(control.success());
    assert!(got.exists(), "the named parent gets the signal");
    fs::remove_file(&got).expect("the mark goes");
    fs::remove_file(&named).expect("the name goes");
    let mut other = Command::new("/bin/sleep")
        .arg("30")
        .spawn()
        .expect("the other process starts");
    let other_pid = i32::try_from(other.id()).expect("a process ID fits i32");
    let tested = Command::new("/bin/sh")
        .arg("-c")
        .arg(outer(&format!("echo {other_pid} > '{}'", named.display())))
        .arg("sh")
        .arg(&snippet)
        .status()
        .expect("the tested shell runs");
    assert!(tested.success());
    assert!(!got.exists(), "the parent that is not named gets no signal");
    assert_alive(other_pid);
    let _ = other.kill();
    let _ = other.wait();
}
