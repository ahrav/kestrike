//! A signal recorded while a stand-in hangs stops the group that the stand-in leads. The stand-in and its
//! grandchild ignore SIGTERM, so the stop's SIGKILL behind its first grace of ten seconds ends both. The
//! case pins both processes by pidfds while they run, records SIGTERM in the run's interrupt, and finds
//! both ended once the step returns the refusal with code 5.

use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Value};
use kestrike_tools::process::Interrupt;
use kestrike_tools::test_run::Stop;
use kestrike_tools::text::Text;

use super::recorded::{array, artifact, bounded_step, object, row_named, state_of, step, string};
use super::standins::{GRANDCHILD, STATE};
use crate::process_support::{Pinned, marker};

const CLEAN: &str = "builds_once_and_stops_exactly_at_n_clean_attempts";
const GRACE: Duration = Duration::from_secs(10);
const LIMIT: Duration = Duration::from_secs(120);

/// `Recording` records SIGTERM in its interrupt when it drops, so a watcher that panics still ends the
/// wait of the step it watches.
struct Recording<'a>(&'a Interrupt);

impl Drop for Recording<'_> {
    fn drop(&mut self) {
        self.0.record(libc::SIGTERM);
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

/// `watched` pins the stand-in and its grandchild, waits 100 ms, verifies both still run and returns
/// `(leader, grandchild, timestamp)`. `watched` samples `timestamp` before its `Recording` records
/// SIGTERM, so `timestamp` precedes the stop's SIGTERM.
fn watched(state: &Path, interrupt: &Interrupt) -> (Pinned, Pinned, Instant) {
    let _recording = Recording(interrupt);
    let token = state.as_os_str();
    let grandchild = Pinned::carrying(published(&state.join("grandchild.pid")), GRANDCHILD, token)
        .expect("the grandchild is pinned");
    let leader = Pinned::carrying(published(&state.join("leader.pid")), STATE, token)
        .expect("the stand-in is pinned");
    thread::sleep(Duration::from_millis(100));
    assert!(
        !grandchild.ended() && !leader.ended(),
        "both run while no signal is recorded"
    );
    (leader, grandchild, Instant::now())
}

fn clean_state() -> (super::fixture::State, &'static kestrike_tools::json::Object) {
    let row = row_named(CLEAN);
    let recorded_run = object(array(row.get("runs")).first());
    let state = state_of(row);
    let replay = json::text(&Value::Object(object(recorded_run.get("replay")).clone()));
    fs::write(state.path.join("replay.json"), replay).expect("the replay is written");
    (state, row)
}

fn interrupted_during(call: &str, steps: &[&str]) {
    let (state, row) = clean_state();
    fs::write(state.path.join("hang"), call).expect("the hang is written");
    let environ = state.environ(row.get("environment"));
    let interrupt = Interrupt::new();
    let mut run = state.run(None, &interrupt, &environ);
    thread::scope(|scope| {
        let watcher = scope.spawn(|| watched(&state.path, &interrupt));
        let mut outcome = Ok(None);
        for name in steps {
            outcome = step(&mut run, name);
            if outcome.is_err() {
                break;
            }
        }
        let (leader, grandchild, recorded) = watcher
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        let waited = recorded.elapsed();
        assert_eq!(interrupt.deliveries(), 1, "the watcher records one signal");
        assert_eq!(outcome, Err(interrupted()));
        assert!(leader.ended(), "the stand-in has ended");
        assert!(ends(&grandchild), "the grandchild is gone or a zombie");
        assert!(
            state.path.join("leader.term").exists(),
            "SIGTERM reached the stand-in while it ran"
        );
        assert!(
            waited >= GRACE && waited < LIMIT,
            "SIGKILL follows the grace: {waited:?}"
        );
    });
    let recorded_run = object(array(row.get("runs")).first());
    let before = &array(recorded_run.get("done"))[steps.len() - 2];
    let before = string(object(Some(before)).get("after"));
    assert_eq!(
        artifact(&run),
        Some(state.marked(&before)),
        "the interrupted step leaves the bytes the step ahead of it saved"
    );
    assert!(
        run.record().get("build").is_none(),
        "the interrupted step records no build"
    );
}

fn interrupted() -> Stop {
    Stop::Refused {
        code: 5,
        reason: Text::from("interrupted by signal 15"),
    }
}

#[test]
fn an_interruption_during_cargo_metadata_stops_its_group() {
    interrupted_during("metadata", &["open", "resolve"]);
}

#[test]
fn an_interruption_during_a_toolchain_probe_stops_its_group() {
    interrupted_during("rustc", &["open", "resolve"]);
}

#[test]
fn an_interruption_during_the_build_stops_the_build_group() {
    interrupted_during("build", &["open", "resolve", "build"]);
}

#[test]
fn a_signal_recorded_before_a_step_refuses_it_at_its_first_child() {
    for recorded_before in [None, Some("open"), Some("resolve")] {
        let (state, row) = clean_state();
        let environ = state.environ(row.get("environment"));
        let interrupt = Interrupt::new();
        let mut run = state.run(None, &interrupt, &environ);
        let mut outcomes = Vec::new();
        for name in ["open", "resolve"] {
            if recorded_before == Some(name) {
                interrupt.record(libc::SIGTERM);
            }
            outcomes.push(bounded_step(&mut run, &interrupt, &state.path, name));
            if outcomes.last().is_some_and(Result::is_err) {
                break;
            }
        }
        let dir = run.dir().expect("the run has a directory");
        let probed = |name: &str| dir.join(format!("{name}.stdout")).exists();
        match recorded_before {
            None => {
                assert_eq!(outcomes, [Ok(None), Ok(None)]);
                assert!(
                    probed("git-revision") && probed("rustc"),
                    "every probe runs"
                );
            }
            Some("open") => {
                assert_eq!(outcomes, [Err(interrupted())]);
                assert!(probed("git-status") && !probed("git-revision"));
                assert_eq!(artifact(&run), None, "a refused open saves nothing");
            }
            Some(_) => {
                assert_eq!(outcomes, [Ok(None), Err(interrupted())]);
                assert!(probed("metadata") && !probed("rustc"));
            }
        }
    }
}
