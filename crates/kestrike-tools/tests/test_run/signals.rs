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
use kestrike_tools::test_run::{INTERRUPTED, Stop};
use kestrike_tools::text::Text;

use super::recorded::{array, object, row_named, state_of, step};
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
                .parse()
                .expect("an id is a number");
        }
        assert!(begun.elapsed() < LIMIT, "{} is published", path.display());
        thread::sleep(Duration::from_millis(10));
    }
}

/// `watched` pins the stand-in and its grandchild, waits 100 ms, verifies both still run, records
/// SIGTERM and returns `(leader, grandchild, timestamp)`, sampling `timestamp` after `interrupt.record`
/// returns.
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
    interrupt.record(libc::SIGTERM);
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
    fs::write(state.path.join("hang"), format!("{call} stubborn")).expect("the hang is written");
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
    let saved = run
        .dir()
        .map(|dir| fs::read_to_string(dir.join("artifact.json")).expect("artifact.json is read"));
    let saved =
        json::parse(&saved.expect("the run has a directory")).expect("artifact.json is JSON");
    assert!(
        matches!(&saved, Value::Object(record) if record.get("build").is_none()),
        "the interrupted step records no build"
    );
}

fn interrupted() -> Stop {
    Stop::Refused {
        code: INTERRUPTED,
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
    for recorded in [false, true] {
        let (state, row) = clean_state();
        let environ = state.environ(row.get("environment"));
        let interrupt = Interrupt::new();
        let mut run = state.run(None, &interrupt, &environ);
        assert_eq!(step(&mut run, "open"), Ok(None));
        if recorded {
            interrupt.record(libc::SIGTERM);
        }
        let outcome = step(&mut run, "resolve");
        let dir = run.dir().expect("the run has a directory");
        let probed = dir.join("rustc.stdout").exists();
        if recorded {
            assert_eq!(outcome, Err(interrupted()));
            assert!(dir.join("metadata.stdout").exists() && !probed);
        } else {
            assert_eq!(outcome, Ok(None));
            assert!(probed, "the probe runs where no signal is recorded");
        }
    }
}
