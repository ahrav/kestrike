//! - OWN-STOP-IS-A-FAULT: [`Turns::ended`] maps each [`Exit::Stopped`] to `Exit::Fault(CLOCK.to_owned())` if
//!   [`Turns::turn`] changed `stop` from `false` to `true` on the first failed reading.
//! - CYCLE-NEEDS-PROOF: [`Cycle::read`] returns [`Cycle::Whole`] exactly when `tallied` is `Some(None)`, `seen` is
//!   `None`, `panicked` is `false`, neither exit matches `Exit::Rerun(Rerun::Unwound)`, and `open` is no refused
//!   open whose cause is that exit. At the bound of held warm ends the exit of a bring-up that unwound is its
//!   park ([`Refusal::WarmLoad`](super::exit::Refusal::WarmLoad)), and the refused open's cause alone names the
//!   unwinding. The lab owner's program and the owner of a range read a cycle's end by this one function.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::cause::Cause;
use super::cycle::CycleEnd;
use super::exit::{Exit, Rerun};
use super::incarnation::Opening;
use crate::storage::ServingClock;

pub const STEP_US: u64 = 1_000;

pub const SLICE_US: u64 = 50_000;

pub const PARK_US: u64 = 1_000_000;

pub const CLOCK: &str = "clock: the boot clock gave no reading";

pub fn reading(clock: &mut dyn ServingClock) -> Option<u64> {
    clock.now_us().or_else(|| {
        clock.clear_suspend();
        clock.now_us()
    })
}

#[derive(Debug, Default)]
pub struct Turns {
    last: Cell<u64>,
    failed: Cell<bool>,
    own: Cell<bool>,
}

impl Turns {
    pub fn turn(&self, read: Option<u64>, stop: &AtomicBool, pause: impl FnOnce(Duration)) -> u64 {
        let now = match read.filter(|_| !self.failed.get()) {
            Some(now) => now.max(self.last.get()),
            None => {
                let stood = stop.swap(true, Ordering::AcqRel);
                if !self.failed.replace(true) && !stood {
                    self.own.set(true);
                }
                pause(Duration::from_micros(STEP_US));
                self.last.get().saturating_add(STEP_US)
            }
        };
        self.last.set(now);
        now
    }

    pub fn last(&self) -> u64 {
        self.last.get()
    }

    pub fn ended(&self, exit: Exit, left: Option<Exit>) -> (Exit, Option<Exit>) {
        let own = |ended: Exit| match ended {
            Exit::Stopped if self.own.get() => Exit::Fault(CLOCK.to_owned()),
            ended => ended,
        };
        (own(exit), left.map(own))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parking {
    Unstopped,
    Standby,
    Stopped,
}

pub fn park(
    parking: &Cell<Parking>,
    stop: &AtomicBool,
    parked: &Cell<u64>,
    bound_us: u64,
    pause: impl Fn(Duration),
) -> bool {
    if parking.get() != Parking::Stopped {
        parking.set(Parking::Standby);
        stop.store(true, Ordering::Release);
        return true;
    }
    let mut left = bound_us;
    loop {
        let slice = left.min(SLICE_US).min(PARK_US - parked.get());
        pause(Duration::from_micros(slice));
        left -= slice;
        let slept = parked.get() + slice;
        if slept >= PARK_US {
            parked.set(0);
            return true;
        }
        parked.set(slept);
        if left == 0 || stop.load(Ordering::Acquire) {
            return false;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cycle {
    Whole,
    Ended(CycleEnd),
    Unproven,
}

impl Cycle {
    pub fn read(
        seen: Option<CycleEnd>,
        tallied: Option<Option<CycleEnd>>,
        (exit, open): (&Exit, &Opening),
        left: Option<&Exit>,
        panicked: bool,
    ) -> Self {
        let unwound = |ended: &Exit| matches!(ended, Exit::Rerun(Rerun::Unwound));
        let bring_up = matches!(open, Opening::Refused(Cause::Exit(ended)) if unwound(ended));
        let ended = unwound(exit) || left.is_some_and(unwound) || bring_up;
        let unproven = tallied.is_none() || ended || panicked;
        match tallied.flatten().or(seen) {
            Some(end) => Self::Ended(end),
            None if unproven => Self::Unproven,
            None => Self::Whole,
        }
    }
}

#[cfg(test)]
#[path = "turns_tests.rs"]
mod tests;
