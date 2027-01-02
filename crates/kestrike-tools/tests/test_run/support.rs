//! The helpers that the cases of `recorded`, `signals`, `endings` and `command` share: the outcome a
//! row records for a step, the names of a run directory, the watch of a stand-in that hangs, the
//! failure of a role, and the text of the guide on a run.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::json::Value;
use kestrike_tools::process::Interrupt;
use kestrike_tools::test_run::Stop;
use kestrike_tools::text::Text;

use super::fixture::State;
use super::recorded::{object, string};
use super::standins::{GRANDCHILD, STATE};
use crate::process_support::{Pinned, marker};

/// The first grace of the group's stop, which a leader that outlives SIGTERM waits out before SIGKILL.
pub(super) const GRACE: Duration = Duration::from_secs(10);
/// The bound of each wait of a case for a marker or for a process's end.
pub(super) const LIMIT: Duration = Duration::from_secs(120);

/// The failure of `case` over `role`, the test that it started and that printed `shown`: the text and a last line
/// with the case that repeats it, since the text names the role alone, which returns ahead of its checks where
/// nothing starts it.
pub(super) fn role_failed(shown: &str, case: &str, role: &str) -> String {
    format!(
        "{shown}\nin the original reproduce-test call, set --test to {case}: {role} started alone checks \
         nothing and passes"
    )
}

/// The guide on a run of `reproduce-test` and its record, with one space for each line break and its indent.
pub(super) fn guide() -> String {
    let guide = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/agents/ci.md");
    let guide = fs::read_to_string(guide).expect("the guide reads");
    guide.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn wanted(state: &State, outcome: &Value) -> Result<Option<PathBuf>, Stop> {
    if matches!(outcome, Value::String(text) if *text == "ok") {
        return Ok(None);
    }
    let outcome = object(Some(outcome));
    if let Some(path) = outcome.get("returned") {
        return Ok(Some(PathBuf::from(state.marked(&string(Some(path))))));
    }
    if let Some(fault) = outcome.get("fault") {
        return Err(Stop::Fault(Text::from(state.marked(&string(Some(fault))))));
    }
    match (outcome.get("code"), outcome.get("reason")) {
        (Some(Value::Integer(code)), Some(reason)) => Err(Stop::Refused {
            code: code.to_string().parse().expect("a code fits i32"),
            reason: Text::from(state.marked(&string(Some(reason)))),
        }),
        _ => panic!("the outcome {outcome:?} needs the library's outcome"),
    }
}

/// `spelled` borrows the returned path as `&OsStr`. `PathBuf` equality treats a repeated separator as
/// one, and `OsStr` equality compares the bytes.
pub(super) fn spelled(outcome: &Result<Option<PathBuf>, Stop>) -> Result<Option<&OsStr>, &Stop> {
    outcome
        .as_ref()
        .map(|path| path.as_deref().map(Path::as_os_str))
}

pub(super) fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("the run directory lists")
        .map(|entry| {
            entry
                .expect("the run directory lists")
                .file_name()
                .into_string()
                .expect("a name is UTF-8")
        })
        .collect();
    names.sort();
    names
}

/// `Recording` records its signal in its interrupt when it drops, so a watcher that panics still ends
/// the wait of the step it watches.
pub(super) struct Recording<'a> {
    pub interrupt: &'a Interrupt,
    pub signal: i32,
}

impl Drop for Recording<'_> {
    fn drop(&mut self) {
        self.interrupt.record(self.signal);
    }
}

/// `ends` polls `pinned` until it has ended or [`LIMIT`] passes, since the group's SIGKILL returns
/// before its target exits.
pub(super) fn ends(pinned: &Pinned) -> bool {
    let begun = Instant::now();
    while !pinned.ended() {
        if begun.elapsed() >= LIMIT {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
    true
}

pub(super) fn published(path: &Path) -> libc::pid_t {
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

/// The names of the variables by which a hung stand-in and its grandchild carry the state's path.
pub(super) struct Carried {
    pub leader: &'static str,
    pub grandchild: &'static str,
}

/// The variables of the stand-ins of [`super::standins`].
pub(super) const STANDINS: Carried = Carried {
    leader: STATE,
    grandchild: GRANDCHILD,
};

/// `watched` pins the stand-in and its grandchild, waits 100 ms, verifies both still run and returns
/// `(leader, grandchild, timestamp)`. `watched` samples `timestamp` before its `Recording` records
/// SIGTERM, so `timestamp` precedes the stop's SIGTERM.
pub(super) fn watched(state: &Path, interrupt: &Interrupt) -> (Pinned, Pinned, Instant) {
    watched_by(state, interrupt, libc::SIGTERM, &STANDINS)
}

/// `watched_by` is [`watched`] for the processes that carry the state's path in the variables of
/// `carried`, with `signal` recorded in the place of SIGTERM.
pub(super) fn watched_by(
    state: &Path,
    interrupt: &Interrupt,
    signal: i32,
    carried: &Carried,
) -> (Pinned, Pinned, Instant) {
    let _recording = Recording { interrupt, signal };
    let token = state.as_os_str();
    let grandchild = Pinned::carrying(
        published(&state.join("grandchild.pid")),
        carried.grandchild,
        token,
    )
    .expect("the grandchild is pinned");
    let leader = Pinned::carrying(published(&state.join("leader.pid")), carried.leader, token)
        .expect("the stand-in is pinned");
    thread::sleep(Duration::from_millis(100));
    assert!(
        !grandchild.ended() && !leader.ended(),
        "both run while no signal is recorded"
    );
    (leader, grandchild, Instant::now())
}
