//! The worker can outlive `within`, which then marks the worker's `Watch` as left.
//! `Watch::open` returns an error if `within` has marked the watch as left, the cutoff has
//! arrived, or `heard` has recorded a signal.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Instant;

use crate::process::{FIRST_PAUSE, Interrupt, POLL};

#[derive(Clone)]
pub(super) struct Watch {
    cutoff: Instant,
    heard: Option<&'static Interrupt>,
    left: Arc<AtomicBool>,
}

impl Watch {
    pub(super) fn cutoff(&self) -> Instant {
        self.cutoff
    }

    pub(super) fn open(&self) -> io::Result<()> {
        if let Some(signal) = self.heard.and_then(Interrupt::recorded) {
            return Err(io::Error::other(format!(
                "signal {signal} arrived ahead of the call's next step"
            )));
        }
        let late = Instant::now() >= self.cutoff;
        match late || self.left.load(Ordering::Acquire) {
            true => Err(io::Error::other(
                "the command left the call at its bound, ahead of the call's next step",
            )),
            false => Ok(()),
        }
    }
}

#[derive(Debug)]
pub(super) enum Unfinished {
    Unstarted(io::Error),
    Late,
    Stopped,
    Lost,
}

pub(super) fn until<T>(
    cutoff: Instant,
    ended: &dyn Fn() -> bool,
    mut step: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    let mut pause = FIRST_PAUSE;
    loop {
        if let Some(value) = step()? {
            return Ok(Some(value));
        }
        let left = cutoff.saturating_duration_since(Instant::now());
        if left.is_zero() || ended() {
            return Ok(None);
        }
        thread::sleep(pause.min(left));
        pause = pause.saturating_mul(2).min(POLL);
    }
}

pub(super) fn within<T: Send + 'static>(
    cutoff: Instant,
    stop: &dyn Fn() -> bool,
    heard: Option<&'static Interrupt>,
    work: impl FnOnce(&Watch) -> T + Send + 'static,
) -> Result<T, Unfinished> {
    let left = Arc::new(AtomicBool::new(false));
    let watch = Watch {
        cutoff,
        heard,
        left: Arc::clone(&left),
    };
    let worker = thread::Builder::new()
        .spawn(move || work(&watch))
        .map_err(Unfinished::Unstarted)?;
    let finished = || Ok(worker.is_finished().then_some(()));
    let waited = until(cutoff, stop, finished);
    if let Ok(Some(())) = waited {
        return worker.join().map_err(|_| Unfinished::Lost);
    }
    left.store(true, Ordering::Release);
    Err(match waited {
        Err(error) => Unfinished::Unstarted(error),
        Ok(_) if stop() => Unfinished::Stopped,
        Ok(_) => Unfinished::Late,
    })
}

pub(super) fn unfinished(what: &str, cause: Unfinished) -> String {
    match cause {
        Unfinished::Unstarted(error) => format!("{what}: no thread runs it: {error}"),
        Unfinished::Late => format!(
            "{what} did not return by the bound the command holds it to, and the command left \
             the call running"
        ),
        Unfinished::Stopped => format!("{what} did not return ahead of a recorded signal"),
        Unfinished::Lost => format!("{what}: its thread ended with no answer"),
    }
}

#[cfg(test)]
#[path = "bounded_tests.rs"]
mod tests;
