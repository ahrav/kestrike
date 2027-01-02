//! - OWN-STOP-IS-A-FAULT: [`Turns::ended`] maps each [`Exit::Stopped`] to `Exit::Fault(CLOCK.to_owned())` if
//!   [`Turns::turn`] changed `stop` from `false` to `true` on the first failed reading.
//! - STEPS-ARE-NO-READINGS: from the first failed reading on, [`Turns::turn`] answers [`TurnTime::Stepped`],
//!   whatever the clock reads later, and [`TurnTime::Read`] only for a reading of a clock that never failed. A
//!   wait and a turn go on at either value ([`TurnTime::value`]), so a step's value can end a wait; an act starts
//!   only on [`TurnTime::reading`], which holds none for a step of the failed clock.
//! - CYCLE-NEEDS-PROOF: [`Cycle::read`] returns [`Cycle::Whole`] exactly when `tallied` is `Some(None)`, `seen` is
//!   `None`, `panicked` is `false`, and neither exit matches `Exit::Rerun(Rerun::Unwound)`.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::cycle::CycleEnd;
use super::exit::{Exit, Rerun};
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

/// One answer of an incarnation's turn clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnTime {
    /// A reading of the clock, never below the answer before it.
    Read(u64),
    /// The clock gave no reading: the answer before it and one step more, which is a reading of nothing.
    Stepped(u64),
}

impl TurnTime {
    /// The time a wait or a turn goes on at, of either kind.
    pub fn value(self) -> u64 {
        match self {
            Self::Read(at) | Self::Stepped(at) => at,
        }
    }

    /// The clock's reading, or `None` for a step of a clock that gave none.
    pub fn reading(self) -> Option<u64> {
        match self {
            Self::Read(at) => Some(at),
            Self::Stepped(_) => None,
        }
    }
}

/// A clock that answers a plain time gave a reading at each call.
impl From<u64> for TurnTime {
    fn from(at: u64) -> Self {
        Self::Read(at)
    }
}

#[derive(Debug, Default)]
pub struct Turns {
    last: Cell<u64>,
    failed: Cell<bool>,
    own: Cell<bool>,
}

impl Turns {
    pub fn turn(
        &self,
        read: Option<u64>,
        stop: &AtomicBool,
        pause: impl FnOnce(Duration),
    ) -> TurnTime {
        let now = match read.filter(|_| !self.failed.get()) {
            Some(now) => TurnTime::Read(now.max(self.last.get())),
            None => {
                let stood = stop.swap(true, Ordering::AcqRel);
                if !self.failed.replace(true) && !stood {
                    self.own.set(true);
                }
                pause(Duration::from_micros(STEP_US));
                TurnTime::Stepped(self.last.get().saturating_add(STEP_US))
            }
        };
        self.last.set(now.value());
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
        (exit, left): (&Exit, Option<&Exit>),
        panicked: bool,
    ) -> Self {
        let unwound = |ended: &Exit| matches!(ended, Exit::Rerun(Rerun::Unwound));
        let unproven = tallied.is_none() || unwound(exit) || left.is_some_and(unwound) || panicked;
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
