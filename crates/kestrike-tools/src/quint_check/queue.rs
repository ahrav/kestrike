//! The case queue: with `--cpus`, cases start in the roster's order while the CPUs they declare fit the
//! budget, and their progress and their ends reach the caller in the roster's order.
//!
//! A case declares the CPUs it holds from its start to its end: a TLC case its workers, a replay the
//! whole budget, since its `cargo test` builds with every CPU it finds, and every other case one. A
//! count above the budget holds the budget. The queue is first-come, first-served, the rule a batch
//! scheduler applies to jobs that declare their processors: the next case of the roster starts once
//! its CPUs are free, and no later case starts ahead of it. So no case waits behind one the roster
//! puts after it, the CPUs the running cases declare never pass the budget, and a budget of one CPU
//! runs the cases one at a time.
//!
//! The queue changes no deadline. A case's deadline bounds its wall-clock time whatever runs beside
//! it, so a budget above the host's CPUs, or workers below the count the deadline was set for, can
//! carry a long case past its deadline, which ends the run as incomplete.
//!
//! Each case writes its progress into a buffer of its own. The caller's stream receives the bytes of
//! the earliest case it has not wholly received as they arrive, then those of the next, so the stream
//! holds the lines a one-at-a-time run writes, in its order, and none of a case behind the first that
//! did not pass. A case that ends other than passed, or a failed write to the stream, starts no
//! further case; the cases already running end first, and [`run`] returns the ends in the roster's
//! order up to the first that did not pass.

use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;

use super::run::Runner;
use super::{Case, Command, End, LoadedCases};
use crate::environ::Environ;
use crate::json::Integer;
use crate::process::Interrupt;

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;

/// What the cases of one run share: the arguments of [`Runner::new`] and of [`Runner::cli_case`]
/// that do not name the case.
pub(super) struct Shared<'a> {
    pub(super) environ: &'a Environ,
    pub(super) interrupt: &'a Interrupt,
    pub(super) loaded: &'a LoadedCases<'a>,
    pub(super) source: &'a Path,
    pub(super) output: &'a Path,
    pub(super) quint: &'a OsStr,
    pub(super) workers: &'a Integer,
}

/// One case's progress bytes and its end, `None` until its thread leaves.
#[derive(Default)]
struct Slot {
    progress: Vec<u8>,
    end: Option<io::Result<End>>,
}

/// The queue's state, which its lock orders: the CPUs no running case holds, the count of running
/// cases, whether a further case may start, and one slot a selected case.
struct State {
    free: u64,
    running: usize,
    halted: bool,
    slots: Vec<Slot>,
}

/// The CPUs `case` holds while it runs: between 1 and `cpus`.
fn held(case: &Case, workers: &Integer, cpus: u64) -> u64 {
    match case.fields().command {
        Command::Tlc => {
            // Workers too many for a `u64` are more than any budget.
            let workers = workers.parts().1.parse().unwrap_or(u64::MAX);
            workers.clamp(1, cpus)
        }
        Command::Replay => cpus,
        Command::Typecheck | Command::Simulate => 1,
    }
}

/// A case thread panics outside the lock alone, so the lock is never poisoned.
fn locked(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state
        .lock()
        .expect("no thread panics under the queue's lock")
}

/// The stream a case's [`Runner`] writes: slot `at` of the queue.
struct Progress<'s> {
    state: &'s Mutex<State>,
    changed: &'s Condvar,
    at: usize,
}

impl Write for Progress<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        locked(self.state).slots[self.at]
            .progress
            .extend_from_slice(bytes);
        self.changed.notify_all();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Gives a case's CPUs back when its thread leaves, with the end the thread reached. A thread that
/// unwinds leaves no end, and the drop records a failure in its place, so the queue's loop ends and
/// the scope then carries the panic to the caller.
struct Leave<'s> {
    state: &'s Mutex<State>,
    changed: &'s Condvar,
    at: usize,
    cpus: u64,
    name: &'s str,
    end: Option<io::Result<End>>,
}

impl Drop for Leave<'_> {
    fn drop(&mut self) {
        let end = self.end.take().unwrap_or_else(|| {
            Ok(End::Failed(format!(
                "{}: the case's thread left without an end",
                self.name
            )))
        });
        let mut state = locked(self.state);
        state.halted |= !matches!(end, Ok(End::Passed(_)));
        state.slots[self.at].end = Some(end);
        state.free += self.cpus;
        state.running -= 1;
        drop(state);
        self.changed.notify_all();
    }
}

/// `run` runs `selected` under a budget of `cpus` CPUs, at least one, and returns the cases' ends in
/// their order: every end up to the first that is no [`End::Passed`], that one included. A failed
/// write to `out` is the end of the case whose bytes it held.
pub(super) fn run(
    shared: &Shared<'_>,
    selected: &[&Case],
    cpus: u64,
    out: &mut dyn Write,
) -> Vec<io::Result<End>> {
    let state = Mutex::new(State {
        free: cpus,
        running: 0,
        halted: false,
        slots: selected.iter().map(|_| Slot::default()).collect(),
    });
    let changed = Condvar::new();
    // The next case to start, the earliest case the stream has not wholly received, the bytes of it
    // the stream holds, whether the stream takes further bytes, and the write that failed with its
    // case.
    let (mut next, mut head, mut sent, mut open) = (0, 0, 0, true);
    let mut broken: Option<(usize, io::Error)> = None;
    thread::scope(|scope| {
        let mut guard = locked(&state);
        loop {
            while let Some(&case) = selected.get(next) {
                let claim = held(case, shared.workers, cpus);
                if guard.halted || claim > guard.free {
                    break;
                }
                guard.free -= claim;
                guard.running += 1;
                let (state, changed, at) = (&state, &changed, next);
                scope.spawn(move || {
                    let name = case.fields().name.as_str();
                    let mut leave = Leave {
                        state,
                        changed,
                        at,
                        cpus: claim,
                        name,
                        end: None,
                    };
                    let mut progress = Progress { state, changed, at };
                    leave.end = Some(
                        Runner::new(shared.environ, shared.interrupt, &mut progress).cli_case(
                            shared.loaded,
                            case,
                            shared.source,
                            shared.output,
                            shared.quint,
                            shared.workers,
                        ),
                    );
                });
                next += 1;
            }
            if open && head < next {
                let slot = &guard.slots[head];
                if sent < slot.progress.len() {
                    let bytes = slot.progress[sent..].to_vec();
                    drop(guard);
                    let wrote = out.write_all(&bytes).and_then(|()| out.flush());
                    guard = locked(&state);
                    match wrote {
                        Ok(()) => sent += bytes.len(),
                        Err(error) => {
                            guard.halted = true;
                            open = false;
                            broken = Some((head, error));
                        }
                    }
                    continue;
                }
                if let Some(end) = &slot.end {
                    open = matches!(end, Ok(End::Passed(_)));
                    (head, sent) = (head + 1, 0);
                    continue;
                }
            }
            if guard.running == 0 && (next == selected.len() || guard.halted) {
                break;
            }
            guard = changed
                .wait(guard)
                .expect("no thread panics under the queue's lock");
        }
    });
    let slots = state
        .into_inner()
        .expect("no thread panics under the queue's lock")
        .slots;
    let mut ends = Vec::new();
    for (at, slot) in slots.into_iter().take(next).enumerate() {
        let end = match broken.take_if(|(case, _)| *case == at) {
            Some((_, error)) => Err(error),
            None => slot.end.expect("every started case left an end"),
        };
        let passed = matches!(end, Ok(End::Passed(_)));
        ends.push(end);
        if !passed {
            break;
        }
    }
    ends
}
