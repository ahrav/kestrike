use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Value};
use kestrike_tools::text::Text;

use super::rejected::{names, reported_for};
use super::signals::{stopped, stub_env};
use super::support::{
    BINARY, Call, Fixture, PROGRAM, Running, SPAWN, assert_alive, at, executable, me, pid_in,
    private_dir, real_git, state_of, text, wait_for, write,
};
use crate::pre_push_checks::file_size::started;
use crate::scratch_support::{
    FILE_SIZE, MARK, delegating, ignored_masks, ignoring_file_size, mask_record,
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
/// checkout unchanged. The run's `PATH` is one directory that holds the wrapper alone, so both legs
/// run their stand-ins with no other program on it, an interpreter of the host among them.
#[test]
fn a_cleanup_git_step_that_cannot_start_leaves_the_later_removals_to_run() {
    for deleted in [true, false] {
        let fx = Fixture::new();
        let binaries = fx.root.join("only");
        private_dir(&binaries);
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
        let programs: Vec<_> = fs::read_dir(&binaries)
            .expect("lists")
            .map(|entry| entry.expect("an entry lists").file_name())
            .collect();
        let stands: &[&str] = if deleted { &[] } else { &["git"] };
        assert_eq!(
            programs,
            stands,
            "the one directory of the run's PATH holds its Git alone: {}",
            done.shown()
        );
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
            let place = fx.place("step");
            let hold = if signalled {
                format!("exec >/dev/null 2>&1; {}", place.hold())
            } else {
                String::new()
            };
            let env = fx.git_wrapper(&format!(
                "case \"$*\" in \"{step}\"*) {hold}exit 1;; esac\nexec GIT \"$@\"\n"
            ));
            let running = fx.spawn_tool(&Call {
                env: Some(env),
                ..Call::default()
            });
            if signalled {
                running.signal_ahead_of_exit(&place, libc::SIGTERM);
            }
            let done = running.finish();
            if signalled {
                assert!(place.released().exists(), "{step}");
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
        let running = fx.spawn_tool_after(&Call::default(), &format!("trap '' {name}"));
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
        let running = fx.spawn(&Call {
            env: Some(stub_env(&fx, &[])),
            ..Call::default()
        });
        let holder_file = fx.state.join("holder.pid");
        wait_for(&holder_file);
        let holder = fx
            .pinned(&holder_file)
            .expect("the holder carries the fixture's state directory");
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
            assert_alive(holder.pid);
        } else {
            std::thread::sleep(Duration::from_millis(500));
            assert_alive(running.pid());
            assert_eq!(
                holder.signal(libc::SIGKILL).ok(),
                Some(true),
                "the holder takes SIGKILL"
            );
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
    let env = stub_env(&fx, &[(SPAWN, std::ffi::OsStr::new("reaped"))]);
    let running = Running::start(fx.start(&Call {
        env: Some(env),
        ..Call::default()
    }));
    let holder_file = fx.state.join("holder.pid");
    wait_for(&holder_file);
    let holder = fx
        .pinned(&holder_file)
        .expect("the holder carries the fixture's state directory");
    let start = Instant::now();
    let done = running.finish();
    assert!(
        start.elapsed() < Duration::from_secs(60),
        "the stop returns while the pipe is held"
    );
    stopped(&fx, &done, libc::SIGTERM);
    assert_alive(holder.pid);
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

/// With `TMPDIR` unset or empty the run judges `/tmp`. Where [`reported_for`] finds a path the tool
/// is sure to report of the resolved `/tmp` for the test's user, as a directory of the way that its
/// group or other users can write or that neither root nor the test's user owns, the run is
/// rejected with nothing on standard output and the one line that [`names`] holds to the found
/// paths. The run under `/tmp` cannot be made on such a host, so the arm fails where
/// `KESTRIKE_REQUIRE_BODY` is set. Every other `/tmp` is used.
#[test]
fn an_unset_or_empty_temporary_directory_is_tmp() {
    let reported = reported_for(Path::new("/tmp"), me());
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
        if reported.0.is_empty() && reported.1.is_empty() {
            assert_eq!(done.code, 0, "{}", done.shown());
        } else {
            assert_eq!(
                (done.code, done.stdout.as_str()),
                (2, ""),
                "{}",
                done.shown()
            );
            names(&done.stderr, &reported, "/tmp");
            assert!(
                std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
                "a case whose body cannot run on the host gives no verdict under \
                 KESTRIKE_REQUIRE_BODY: the tool reports {reported:?} of /tmp"
            );
        }
    }
}

/// A program that cannot start refuses the base leg with exit 1, and a `PATH` that holds no `git`
/// ends with exit 1 and one line `red-green: MESSAGE` on standard error.
#[test]
fn a_missing_runner_or_git_is_one_line_with_exit_1() {
    let fx = Fixture::new();
    let missing = fx.root.join("no-runner");
    let done = fx.red_green(&Call {
        env: Some(fx.with_env(&[(PROGRAM, missing.as_os_str())])),
        ..Call::default()
    });
    assert_eq!(done.code, 1, "{}", done.shown());
    assert_eq!(
        done.stdout,
        "red-green refused: a leg could not run: No such file or directory (os error 2)\n",
        "{}",
        done.shown()
    );
    let binaries = fx.root.join("no-git");
    private_dir(&binaries);
    let done = fx.tool(&Call {
        env: Some(fx.with_env(&[("PATH", binaries.as_os_str())])),
        ..Call::default()
    });
    assert_eq!(done.code, 1, "{}", done.shown());
    assert_eq!(done.stdout, "", "{}", done.shown());
    let lines: Vec<&str> = done.stderr.lines().collect();
    assert_eq!(lines.len(), 1, "{}", done.shown());
    assert!(lines[0].starts_with("red-green: git: "), "{}", lines[0]);
}

/// The stub runner's wrapper names the test executable and its starts directory as shell words, so a
/// directory that holds an apostrophe, a double quote and a backslash still starts the stub.
#[test]
fn the_stub_runner_names_a_path_with_quotes_and_a_backslash() {
    let fx = Fixture::new();
    let odd = fx.root.join("it's \"a\" \\ dir");
    private_dir(&odd);
    let stub = odd.join("stub-runner");
    super::standins::stub_runner(&stub, &odd.join("starts"));
    let ran = Command::new(&stub)
        .current_dir(&fx.repo)
        .env("FAKE_STATE", &fx.state)
        .output()
        .expect("the stub runs");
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
        let done = fx
            .spawn_tool_after(&Call::default(), "exec 1>/dev/full")
            .finish();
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

/// A `git` first on `PATH` without an interpreter line fails the first Git step's start with the
/// kernel's `ENOEXEC` (os error 8), and its text never runs. The same text under an interpreter line
/// runs, writes the marker and lets the run prove the fix.
#[test]
fn a_git_without_an_interpreter_line_fails_its_start_and_no_shell_runs_it() {
    for interpreter in [false, true] {
        let fx = Fixture::new();
        let first = fx.root.join("first");
        private_dir(&first);
        executable(
            &first.join("git"),
            &delegating(interpreter, MARK, "REAL_GIT"),
        );
        let mut env = fx.path_env(&first);
        env.push(("REAL_GIT".into(), real_git().into_os_string()));
        let done = fx.tool(&Call {
            env: Some(env),
            ..Call::default()
        });
        let ran = first
            .join("ran")
            .try_exists()
            .expect("the marker's entry reads");
        assert_eq!(ran, interpreter, "{}", done.shown());
        if interpreter {
            assert_eq!(done.code, 0, "{}", done.shown());
        } else {
            assert_eq!(done.code, 1, "{}", done.shown());
            assert!(
                done.stderr.contains("Exec format error (os error 8)"),
                "{}",
                done.shown()
            );
        }
    }
}

/// Each Git child and each runner starts with SIGXFSZ out of its ignored set, whether the tool itself
/// starts with the signal at its default or ignored. The same Git wrapper started under a shell that
/// ignores SIGXFSZ records the signal in its set.
#[test]
fn every_git_child_and_runner_starts_with_sigxfsz_at_its_default() {
    for disposition in [libc::SIG_DFL, libc::SIG_IGN] {
        let fx = Fixture::new();
        let first = fx.root.join("first");
        private_dir(&first);
        let mut env = fx.path_env(&first);
        for (program, delegate, real) in [
            ("git", "REAL_GIT", real_git()),
            ("runner", "REAL_RUNNER", PathBuf::from(BINARY)),
        ] {
            executable(
                &first.join(program),
                &delegating(true, &mask_record(program), delegate),
            );
            env.push((delegate.into(), real.into_os_string()));
        }
        env.push((PROGRAM.into(), first.join("runner").into_os_string()));
        let call = Call {
            env: Some(env),
            ..Call::default()
        };
        let mut command = fx.start(&call);
        started(&mut command, disposition, None);
        let done = Running::start(command).finish();
        assert_eq!(done.code, 0, "{disposition:?}: {}", done.shown());
        let (gits, runners) = (
            ignored_masks(&first, "git"),
            ignored_masks(&first, "runner"),
        );
        assert!(gits.len() >= 4, "{disposition:?}: {gits:x?}");
        assert!(runners.len() >= 2, "{disposition:?}: {runners:x?}");
        for mask in gits.iter().chain(&runners) {
            assert_eq!(
                mask & FILE_SIZE,
                0,
                "{disposition:?}: {gits:x?} {runners:x?}"
            );
        }
        assert_eq!(
            ignoring_file_size(&first.join("git"), "REAL_GIT", &real_git()),
            [FILE_SIZE]
        );
    }
}

/// A leg program without an interpreter line fails the runner's start with the kernel's `ENOEXEC`
/// (os error 8), and its text never runs. The same text under an interpreter line runs, writes the
/// marker and lets the run exit 0; each leg's runner, whose second argument is `reproduce-test`,
/// leads its session and starts with `GIT_NOGLOB_PATHSPECS` unset.
#[test]
fn a_python3_without_an_interpreter_line_fails_the_runner_s_start_and_no_shell_runs_it() {
    for interpreter in [false, true] {
        let fx = Fixture::new();
        let first = fx.root.join("first");
        private_dir(&first);
        let record = format!(
            "{MARK}\ncase \"$2\" in reproduce-test)\n\
             read -r _ _ _ _ _ session _ < /proc/$$/stat\n\
             if [ \"$session\" = \"$$\" ]; then led=leads; else led=follows; fi\n\
             echo \"$led ${{GIT_NOGLOB_PATHSPECS-unset}}\" >> \"${{0%/*}}/runners\" ;;\nesac"
        );
        executable(
            &first.join("runner"),
            &delegating(interpreter, &record, "REAL_RUNNER"),
        );
        let mut env = fx.path_env(&first);
        env.push(("REAL_RUNNER".into(), BINARY.into()));
        env.push((PROGRAM.into(), first.join("runner").into_os_string()));
        env.push(("GIT_NOGLOB_PATHSPECS".into(), "1".into()));
        let done = fx.red_green(&Call {
            env: Some(env),
            ..Call::default()
        });
        let ran = first
            .join("ran")
            .try_exists()
            .expect("the marker's entry reads");
        assert_eq!(ran, interpreter, "{}", done.shown());
        if interpreter {
            assert_eq!(done.code, 0, "{}", done.shown());
            let runners = std::fs::read_to_string(first.join("runners")).expect("the record reads");
            assert_eq!(runners, "leads unset\nleads unset\n", "{}", done.shown());
        } else {
            assert_eq!(done.code, 1, "{}", done.shown());
            assert_eq!(
                done.stdout.lines().collect::<Vec<_>>(),
                ["red-green refused: a leg could not run: Exec format error (os error 8)"],
                "{}",
                done.shown()
            );
        }
    }
}
