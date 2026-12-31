//! The cases of signals: a handled signal stops the supervised group, removes the worktree and writes an
//! incomplete report; an ignored one stays ignored; a killed runner stops its tool through the
//! parent-death signal. The two signal windows run each in a process of its own, started from this test
//! executable.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kestrike_tools::args::Parsed;
use kestrike_tools::json::Value;
use kestrike_tools::tools::mutants_diff::{self, INTERRUPT, Run};

use crate::restart::{Start, bounded, started_again, without_token, without_token_under};

use super::fixture::{
    self, Fixture, HANGUP_PAUSE, MARKER_LIMIT, Plan, RUN_LIMIT, SOURCE, end_sleeper, lib_rs,
    listed, names_sleeper, two_mutants,
};
use super::standins::SLEEPER;

/// The variable that names the window a re-started test executable runs.
const ROLE: &str = "MUTANTS_DIFF_WINDOW";
const PLACE: &str = "MUTANTS_DIFF_PLACE";
const ARGS: &str = "MUTANTS_DIFF_ARGS";
/// The environment variable named by `STARTED` identifies the window's start directory.
const STARTED: &str = "MUTANTS_DIFF_STARTED";
const PASSED: &str = "the window passed: ";
const SPAWN_CASE: &str = "mutants_diff::signals::a_signal_during_a_spawn_stops_the_new_process";
const HAND_OFF_CASE: &str = "mutants_diff::signals::a_first_signal_at_the_hand_off_to_cleanup_still_removes_the_worktree_and_writes_the_report";
/// Each of the two waits for a group leader after SIGTERM and after SIGKILL; a child that ends in less
/// time ended on SIGTERM.
const GRACE: Duration = Duration::from_secs(10);

fn reason(report: &kestrike_tools::json::Object) -> (bool, String) {
    let complete = report.get("complete") == Some(&Value::Bool(true));
    let reason = match report.get("reason") {
        Some(Value::String(text)) => text.to_string(),
        other => format!("{other:?}"),
    };
    (complete, reason)
}

#[test]
fn a_signal_while_a_mutant_runs_stops_the_tool_and_removes_the_worktree() {
    let fx = Fixture::new("signal-run");
    let before = fx.snapshot();
    // The fourth run starts the tool with SIGINT, SIGTERM and SIGHUP blocked; its SIGTERM stops the run
    // and reaches the stand-in as in the first three.
    let blocked = [false, false, false, true];
    for (signal, blocked) in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGTERM]
        .into_iter()
        .zip(blocked)
    {
        fx.clear();
        fx.plan(&Plan {
            hang: true,
            ..Plan::caught(&two_mutants())
        });
        let start = if blocked {
            fx.start().blocked()
        } else {
            fx.start()
        };
        let mut runner = fx.start_until_ready(start, "ready");
        runner.signal(signal);
        let out = runner.communicate(RUN_LIMIT);
        assert_eq!(out.code, 1, "{signal}: {}", out.all());
        let report = fx.report(Some(&out));
        assert_eq!(
            reason(&report),
            (false, format!("interrupted by signal {signal}"))
        );
        let Some(Value::Array(mutants)) = report.get("mutants") else {
            panic!("mutants is an array")
        };
        let outcomes: Vec<&Value> = mutants
            .iter()
            .map(|mutant| match mutant {
                Value::Object(mutant) => mutant.get("outcome").expect("an outcome"),
                other => panic!("{other:?}"),
            })
            .collect();
        let expected = [
            Value::String("caught".into()),
            Value::String("not-run".into()),
        ];
        assert_eq!(outcomes, expected.iter().collect::<Vec<_>>(), "{signal}");
        assert!(out.lines()[0].ends_with("; incomplete"), "{}", out.all());
        assert_eq!(
            fx.snapshot(),
            before,
            "{signal}: the dirty worktree is removed"
        );
        assert!(
            fx.state.join("terminated").exists(),
            "{signal}: the tool received SIGTERM first"
        );
        fx.assert_gone("grandchild.pid");
        fx.assert_gone("ready");
    }
}

#[test]
fn a_second_signal_during_cleanup_is_discarded() {
    let fx = Fixture::new("second-signal");
    let mutants = listed(&lib_rs(), &[format!("{SOURCE}/lib.rs:2:1: m")]);
    fx.plan(&Plan {
        list_hang: true,
        hold: true,
        ..Plan::new(&mutants, &[])
    });
    let before = fx.snapshot();
    let mut runner = fx.start_until_ready(fx.start(), "ready");
    runner.signal(libc::SIGTERM);
    fx.wait_for("terminating", &mut runner);
    runner.signal(libc::SIGINT);
    fs::write(fx.state.join("release"), "").expect("the release is written");
    let out = runner.communicate(RUN_LIMIT);
    assert_eq!(out.code, 1, "{}", out.all());
    let report = fx.report(Some(&out));
    assert_eq!(
        reason(&report),
        (false, format!("interrupted by signal {}", libc::SIGTERM))
    );
    assert_eq!(fx.snapshot(), before);
    assert!(fx.builds().is_empty());
    fx.assert_gone("grandchild.pid");
    fx.assert_gone("ready");
}

#[test]
fn a_signal_while_the_worktree_is_added_or_the_listing_runs_stops_it_and_removes_the_worktree() {
    let fx = Fixture::new("signal-early");
    let mutants = listed(&lib_rs(), &[format!("{SOURCE}/lib.rs:2:1: m")]);
    let before = fx.snapshot();
    let phases = [
        (
            "worktree add",
            Some(fx.git_wrapper("hang-add")),
            Plan::new(&mutants, &[]),
        ),
        (
            "listing",
            None,
            Plan {
                list_hang: true,
                ..Plan::new(&mutants, &[])
            },
        ),
    ];
    for (phase, env, plan) in phases {
        fx.clear();
        fx.plan(&plan);
        let start = match env {
            Some(env) => fx.start().env(env),
            None => fx.start(),
        };
        let mut runner = fx.start_until_ready(start, "ready");
        runner.signal(libc::SIGTERM);
        let out = runner.communicate(RUN_LIMIT);
        assert_eq!(out.code, 1, "{phase}: {}", out.all());
        let report = fx.report(Some(&out));
        assert_eq!(
            reason(&report),
            (false, format!("interrupted by signal {}", libc::SIGTERM)),
            "{phase}"
        );
        assert_eq!(fx.snapshot(), before, "{phase}");
        assert!(fx.builds().is_empty(), "{phase}");
        fx.assert_gone("ready");
    }
}

#[test]
fn a_signal_ignored_at_start_stays_ignored() {
    let fx = Fixture::new("ignored-hangup");
    fx.plan(&Plan {
        hang: true,
        ..Plan::caught(&two_mutants())
    });
    let mut runner = fx.start_until_ready(fx.start().ignore_hangup(), "ready");
    runner.signal(libc::SIGHUP);
    thread::sleep(HANGUP_PAUSE);
    assert!(
        runner.poll().is_none(),
        "a run started under nohup outlives its terminal"
    );
    runner.signal(libc::SIGTERM);
    let out = runner.communicate(RUN_LIMIT);
    assert_eq!(out.code, 1, "{}", out.all());
    assert_eq!(
        reason(&fx.report(Some(&out))).1,
        format!("interrupted by signal {}", libc::SIGTERM)
    );
}

#[test]
fn a_killed_runner_stops_the_tool() {
    let fx = Fixture::new("killed-runner");
    fx.plan(&Plan {
        hang: true,
        ..Plan::caught(&two_mutants())
    });
    let mut runner = fx.start_until_ready(fx.start(), "ready");
    runner.kill();
    runner.communicate(RUN_LIMIT);
    fx.assert_gone("ready");
    fx.assert_gone("grandchild.pid");
    let start = Instant::now();
    while !fx.state.join("terminated").exists() && start.elapsed() < MARKER_LIMIT {
        thread::sleep(Duration::from_millis(100));
    }
    assert!(
        fx.state.join("terminated").exists(),
        "the tool received SIGTERM when the runner died"
    );
}

/// `start_window` starts this test executable again for the test `name` with `window` in [`ROLE`], in
/// `cwd` with `env`, and fails the case unless that run passes within [`RUN_LIMIT`].
/// The window starts with SIGINT and SIGTERM at their default actions, whatever dispositions this
/// process inherited, so the handlers it installs record the signals it sends itself.
/// The window must claim its start token for the case to pass.
fn start_window(name: &str, window: &str, cwd: &Path, env: &fixture::Env) {
    let mut command = Command::new("/usr/bin/env");
    command
        .arg("--default-signal=INT,TERM")
        .arg(std::env::current_exe().expect("the test executable is known"))
        .args(["--exact", name, "--nocapture", "--test-threads", "1"])
        .current_dir(cwd)
        .env_clear()
        .envs(fixture::with(env, &[(ROLE, OsStr::new(window))]));
    let start = Start::of(&mut command, STARTED);
    let output = bounded(command, RUN_LIMIT);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown = format!(
        "{window}: {}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(stdout.contains("1 passed"), "{shown}");
    assert!(start.taken(), "the window left its token: {shown}");
    println!("{PASSED}{window}");
}

fn window() -> Option<String> {
    started_again(STARTED)?;
    Some(std::env::var(ROLE).expect("a window is given its name"))
}

fn raise(signal: i32) {
    // SAFETY: `raise` takes an integer; the handlers record the signal and return.
    assert_eq!(unsafe { libc::raise(signal) }, 0);
}

fn window_sleeper() -> &'static str {
    static TAG: OnceLock<String> = OnceLock::new();
    TAG.get_or_init(|| {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.subsec_nanos());
        format!("600.375{}{nanos:09}", std::process::id())
    })
}

/// `sleeper_runs` holds while a process runs the spawn window's sleeper.
fn sleeper_runs() -> bool {
    let needle = format!("sleep\0{}\0", window_sleeper());
    fs::read_dir("/proc")
        .expect("procfs is mounted")
        .filter_map(Result::ok)
        .any(|entry| {
            fs::read(entry.path().join("cmdline")).is_ok_and(|cmdline| {
                cmdline
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes())
            })
        })
}

/// `blocked` returns the `SigBlk` mask of a `/proc/<pid>/status` text.
fn blocked(status: &str) -> u64 {
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("SigBlk:"))
        .expect("the status has SigBlk");
    u64::from_str_radix(line.trim(), 16).expect("the mask is hexadecimal")
}

/// `spawn_window` runs in a process of its own. With `before` the signal is recorded before the child
/// starts; with `after` a thread sends it once the child has written its signal mask.
fn spawn_window(window: &str) {
    let place = PathBuf::from(std::env::var_os(PLACE).expect("the place is given"));
    mutants_diff::install_handlers().expect("the handlers install");
    let mask = place.join(format!("{window}.mask"));
    let script = "trap 'printf TERM > \"$1.term\"; exit 143' TERM; \
                  grep '^SigBlk:' /proc/self/status > \"$1.tmp\" && mv \"$1.tmp\" \"$1\"; \
                  sleep \"$2\" & wait";
    let argv = [
        OsStr::new("sh"),
        OsStr::new("-c"),
        OsStr::new(script),
        OsStr::new("sh"),
        mask.as_os_str(),
        OsStr::new(window_sleeper()),
    ];
    let (stdout, stderr) = (
        place.join(format!("{window}.out")),
        place.join(format!("{window}.err")),
    );
    let env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let (sent, signaled) = std::sync::mpsc::channel();
    if window == "before" {
        raise(libc::SIGTERM);
        sent.send(Some(Instant::now())).expect("the time is sent");
    } else {
        let mask = mask.clone();
        thread::spawn(move || {
            let start = Instant::now();
            let ready = || mask.exists() && sleeper_runs();
            while !ready() && start.elapsed() < MARKER_LIMIT {
                thread::sleep(Duration::from_millis(10));
            }
            sent.send(ready().then(Instant::now))
                .expect("the time is sent");
            // SAFETY: `kill` and `getpid` take and return integers.
            unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
        });
    }
    let ended = mutants_diff::supervise(&INTERRUPT, &argv, &stdout, &stderr, None, &env);
    let signaled = signaled.recv().expect("the signal time arrives");
    let stop = ended.expect_err("the recorded signal stops the child");
    let elapsed = signaled
        .expect("the mask and the sleeper stood before the signal")
        .elapsed();
    assert_eq!(
        (stop.code(), stop.reason().to_string()),
        (1, format!("interrupted by signal {}", libc::SIGTERM))
    );
    assert!(
        elapsed < GRACE,
        "the new process ended on SIGTERM, before SIGKILL could follow: {elapsed:?}"
    );
    let gone = Instant::now();
    while sleeper_runs() && gone.elapsed() < GRACE {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !sleeper_runs(),
        "the stop ended every member of the child's group"
    );
    if window == "after" {
        let term = fs::read_to_string(format!("{}.term", mask.display())).unwrap_or_default();
        assert_eq!(term, "TERM", "the new process ended on SIGTERM");
        let blocked = blocked(&fs::read_to_string(&mask).expect("the child wrote its mask"));
        let handled =
            [libc::SIGINT, libc::SIGTERM, libc::SIGHUP].map(|signal| 1u64 << (signal - 1));
        assert_eq!(
            blocked & handled.iter().sum::<u64>(),
            0,
            "the new process starts with none of the three blocked"
        );
    }
    let delivered = INTERRUPT.deliveries();
    raise(libc::SIGINT);
    assert_eq!(
        INTERRUPT.deliveries(),
        delivered + 1,
        "the later signal reached its handler"
    );
    assert_eq!(
        INTERRUPT.recorded(),
        Some(libc::SIGTERM),
        "a later signal changes nothing"
    );
}

#[test]
fn a_signal_during_a_spawn_stops_the_new_process() {
    if let Some(window) = window() {
        spawn_window(&window);
        return;
    }
    let fx = Fixture::new("spawn-window");
    let env = fixture::with(&fx.env, &[(PLACE, fx.state.as_os_str())]);
    for window in ["before", "after"] {
        start_window(SPAWN_CASE, window, &fx.state, &env);
    }
}

/// `hand_off_window` runs the tool's steps in a process of its own and records SIGTERM between the last
/// step and the hand-off to cleanup.
fn hand_off_window() {
    let args: Vec<OsString> = std::env::var(ARGS)
        .expect("the arguments are given")
        .split('\n')
        .map(OsString::from)
        .collect();
    let Parsed::Run(options) = mutants_diff::parse(&args) else {
        panic!("the arguments parse: {args:?}");
    };
    let prepared = mutants_diff::preflight(Path::new("/"), options).expect("the input passes");
    let mut run = Run::new(prepared);
    run.install().expect("the handlers install");
    let executed = run.execute();
    assert!(executed.is_ok(), "{executed:?}");
    assert_eq!(INTERRUPT.recorded(), None);
    let listed = Command::new("git")
        .args(["worktree", "list", "--porcelain"])
        .output()
        .expect("git starts");
    let records = String::from_utf8_lossy(&listed.stdout)
        .matches("worktree ")
        .count();
    assert_eq!(records, 2, "the run's worktree stands at the hand-off");
    raise(libc::SIGTERM);
    let stop = run.hand_off(executed);
    assert_eq!(run.finish(stop), 1);
}

#[test]
fn a_first_signal_at_the_hand_off_to_cleanup_still_removes_the_worktree_and_writes_the_report() {
    if window().is_some() {
        hand_off_window();
        return;
    }
    let fx = Fixture::new("hand-off");
    fx.plan(&Plan::caught(&listed(
        &lib_rs(),
        &[format!("{SOURCE}/lib.rs:2:1: m")],
    )));
    let before = fx.git(&["worktree", "list", "--porcelain"]);
    let args = [
        "--base".to_owned(),
        fx.base.clone(),
        "--head".to_owned(),
        fx.head.clone(),
        "--artifacts".to_owned(),
        fx.artifacts.display().to_string(),
        "--cargo".to_owned(),
        fx.cargo.display().to_string(),
    ]
    .join("\n");
    let env = fixture::with(&fx.env, &[(ARGS, OsStr::new(&args))]);
    start_window(HAND_OFF_CASE, "hand-off", &fx.repo, &env);
    let report = fx.report(None);
    assert_eq!(
        reason(&report),
        (false, format!("interrupted by signal {}", libc::SIGTERM))
    );
    assert_eq!(fx.git(&["worktree", "list", "--porcelain"]), before);
}

#[test]
fn the_window_variables_over_an_empty_directory_still_start_each_window() {
    for (case, windows) in [(SPAWN_CASE, 2), (HAND_OFF_CASE, 1)] {
        let ran = without_token(case, &[ROLE, PLACE, STARTED]);
        let stdout = ran.passed();
        assert_eq!(stdout.matches(PASSED).count(), windows, "{}", ran.shown);
    }
}

/// `SigIgn` and `SigBlk` of `/proc/self/status` hold bit `signal - 1` for an ignored and for a
/// blocked signal.
fn inherited(field: &str, signal: i32) -> bool {
    let status = fs::read_to_string("/proc/self/status").expect("the status reads");
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .expect("the status has the field");
    let mask = u64::from_str_radix(mask.trim(), 16).expect("the mask is hexadecimal");
    mask & (1 << (signal - 1)) != 0
}

const HOSTILE: &str = "mutants_diff::signals::each_window_passes_where_the_runner_ignores_the_signals_and_blocks_sigxfsz";
/// The environment variable named by `HOSTILE_AT` identifies the probe's start directory.
const HOSTILE_AT: &str = "MUTANTS_DIFF_HOSTILE";
const HOSTILE_STATE: &str = "the runner's state stands: ";
const HOSTILE_WINDOWS: &str = "the windows passed under the runner's state: ";

/// The probe claims its start, reports its inherited signal state and returns. The parent checks
/// the claim and the reported signal state before running the window cases.
#[test]
fn each_window_passes_where_the_runner_ignores_the_signals_and_blocks_sigxfsz() {
    let options = ["--ignore-signal=INT,TERM", "--block-signal=XFSZ"];
    if started_again(HOSTILE_AT).is_some() {
        let state = [
            inherited("SigIgn:", libc::SIGINT),
            inherited("SigIgn:", libc::SIGTERM),
            inherited("SigBlk:", libc::SIGXFSZ),
        ];
        println!("{HOSTILE_STATE}{state:?}");
        return;
    }
    let mut probe = Command::new("/usr/bin/env");
    probe
        .args(options)
        .arg(std::env::current_exe().expect("the test executable is known"))
        .args(["--exact", HOSTILE, "--nocapture", "--test-threads", "1"]);
    let start = Start::of(&mut probe, HOSTILE_AT);
    let output = bounded(probe, RUN_LIMIT);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown = format!(
        "the probe: {}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(start.taken(), "the probe left its token: {shown}");
    let stood = format!("{HOSTILE_STATE}[true, true, true]\n");
    assert!(stdout.contains(&stood), "{shown}");
    let mut passed = 0;
    for (case, windows) in [(SPAWN_CASE, 2), (HAND_OFF_CASE, 1)] {
        let ran = without_token_under(case, &[ROLE, PLACE, STARTED], &options);
        let stdout = ran.passed();
        assert_eq!(stdout.matches(PASSED).count(), windows, "{}", ran.shown);
        passed += windows;
    }
    println!("{HOSTILE_WINDOWS}{passed}");
}

#[test]
fn the_probe_s_variables_over_an_empty_directory_still_run_the_windows() {
    let ran = without_token(HOSTILE, &[PLACE, HOSTILE_AT]);
    let stdout = ran.passed();
    let windows = format!("{HOSTILE_WINDOWS}3\n");
    assert!(stdout.contains(&windows), "{}", ran.shown);
}

struct Sleeper(std::process::Child);

impl Sleeper {
    fn start(tag: &str) -> Self {
        Self::started(Command::new("sleep").arg(tag))
    }

    fn started(command: &mut Command) -> Self {
        let child = command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("the sleeper starts");
        Self(child)
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn the_window_s_sleeper_is_told_from_the_sleeper_of_another_start() {
    let within = |runs: bool| {
        let start = Instant::now();
        while sleeper_runs() != runs && start.elapsed() < MARKER_LIMIT {
            thread::sleep(Duration::from_millis(10));
        }
        sleeper_runs() == runs
    };
    let decoy = Sleeper::start(&format!("600.375{}", std::process::id()));
    let decoy_runs = Path::new("/proc").join(decoy.0.id().to_string());
    assert!(decoy_runs.exists(), "the other start's sleeper runs");
    assert!(
        !sleeper_runs(),
        "the other start's sleeper is not this one's"
    );
    let own = Sleeper::start(window_sleeper());
    assert!(within(true), "this start's sleeper is seen while it runs");
    drop(own);
    assert!(within(false), "this start's sleeper is gone");
    assert!(decoy_runs.exists(), "the other start's sleeper still runs");
}

/// The number in a fixture's `grandchild.pid` can have gone to the sleeper of another fixture. The
/// cleanup then sends that sleeper nothing, and it kills a sleeper that carries the fixture's own state
/// directory.
#[test]
fn the_cleanup_kills_its_own_fixture_s_sleeper_and_no_other() {
    let fx = Fixture::new("sleepers");
    let start = |state: &OsStr| {
        let mut command = Command::new("sleep");
        let sleeper = Sleeper::started(command.arg(SLEEPER).env("FAKE_STATE", state));
        let pid = libc::pid_t::try_from(sleeper.0.id()).expect("a process id fits pid_t");
        let begun = Instant::now();
        while !names_sleeper(pid) && begun.elapsed() < MARKER_LIMIT {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(names_sleeper(pid), "the sleeper runs");
        sleeper
    };
    let cleaned = |sleeper: &Sleeper| {
        let marker = fx.state.join("grandchild.pid");
        fs::write(marker, sleeper.0.id().to_string()).expect("the marker is written");
        end_sleeper(&fx.state);
    };
    let mut other = start(OsStr::new("/the/state/of/another/fixture"));
    cleaned(&other);
    let mut own = start(fx.state.as_os_str());
    cleaned(&own);
    let ended = own.0.wait().expect("the own sleeper is waited for");
    assert_eq!(ended.signal(), Some(libc::SIGKILL));
    let left = other.0.try_wait().expect("the other sleeper is looked at");
    assert_eq!(left, None, "the other fixture's sleeper still runs");
}
