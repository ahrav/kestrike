//! A start that holds no device: the wait of a start whose read of its records ahead of its claim named a
//! cause (`kestrike::host::unattached`), what it says while it waits, and the words of its end.
//!
//! Invariants this file keeps:
//!
//! - NOTHING-HELD: the wait stands behind the owner lock, the marks' admission and the store client's open, and
//!   ahead of the lay of the start's mark, of the owner stage's claim and of the bring-up. So a start that
//!   waits lays no mark, claims no device, attaches no controller and brings up no port, and a start that a
//!   signal ends inside its wait leaves the owner lock's file and nothing else. It issues role reads alone,
//!   through the start's one client, one each [`PARK_US`].
//! - SAID-EACH-PERIOD: as the wait begins and ahead of each of its periods it offers the status pipe, where
//!   the run was given one, the incarnation's `Starting` status with the label the start was given, with no
//!   tenure and no entry: one frame a write, whole or not at all. That status is no health and no claim. A
//!   host agent renews its silence clock at an incarnation's first status alone where the phase is `Starting`
//!   (`renews` in `kestrike::host::agent`), so it reads the process as it reads one that holds no tenure, and
//!   a report seals no entry of a status that carries none. A status has no field that names a cause without
//!   an entry, so the cause stands in the run's lines and in no report: one line on standard error and one on
//!   standard output as the wait begins, which a supervisor's record keeps, and the run's last line.
//! - ENDS-AS-A-RUN: the wait's exit is read into the run's end by the one rule of every incarnation's end
//!   (`start::closed`): stopped on a stop request, status 0; a rerun where the records come to give the host
//!   a live entry or a tenure, or where a read fails on a withdrawn client, status 3; and the end of the
//!   store cycle where the client's tally names one or the process kept a panic, status 9
//!   (CYCLE-ENDS-THE-RUN of `tenure`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use kestrike::failover::poll::Holder;
use kestrike::failover::report::{Ended as Label, Phase};
use kestrike::host::cycle::CycleEnd;
use kestrike::host::link::{Run, Status};
use kestrike::host::unattached::{self, Unattached};
use kestrike::host::{HostGate, panic_note};
use kestrike::net::ownership::Shard;
use kestrike::storage::store::{Client, Store, WatermarkLog};

use super::exits::End;
use super::start::closed;
use super::tenure::{Cycle, Outcome, PARK_US, SLICE_US};

/// What a start that holds no device waits over: the gate and the records' names of its role reads, the cause
/// its read ahead of the claim named, the run and the label of the volume's last end for its status, and the
/// process's stop flag.
pub(crate) struct Waiting<'w> {
    pub(crate) gate: &'w HostGate,
    pub(crate) shard: Shard,
    pub(crate) holder: &'w Holder,
    pub(crate) cause: Unattached,
    pub(crate) run: Run,
    pub(crate) ended: Option<Label>,
    pub(crate) stop: &'w AtomicBool,
}

impl Waiting<'_> {
    /// The status the wait offers each period (SAID-EACH-PERIOD).
    pub(crate) fn status(&self) -> Status {
        Status {
            ended: self.ended,
            ..Status::idle(self.shard, self.holder.volume, self.run, Phase::Starting)
        }
    }

    /// The line the wait says once, as it begins, on each of the run's two streams.
    pub(crate) fn begun(&self) -> String {
        format!(
            "waiting: the start holds no device: {}; it reads its records each second and ends where they \
             give it a live entry or a tenure",
            self.cause
        )
    }

    /// Waits over `client` until the wait's one exit (NOTHING-HELD) and returns the run's end and last line
    /// (ENDS-AS-A-RUN). `said` takes the status of each period; `sleep` waits out a slice of a period, at
    /// most [`SLICE_US`] long, so a stop request ends a period within one slice.
    pub(crate) fn wait<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        mut said: impl FnMut(&Status),
        sleep: impl Fn(Duration),
    ) -> (End, String) {
        let panics = panic_note::mark(panic_note::owner().unwrap_or(0));
        let status = self.status();
        let period = || {
            said(&status);
            let mut left = PARK_US;
            while left > 0 && !self.stop.load(Ordering::Acquire) {
                let slice = left.min(SLICE_US);
                sleep(Duration::from_micros(slice));
                left -= slice;
            }
        };
        let names = (self.shard, self.holder);
        let exit = unattached::wait(self.gate, names, client, self.stop, period);
        let tallied = Some(CycleEnd::of(&client.outcomes()));
        let cycle = Cycle::read(None, tallied, &exit, None, panics.struck());
        let outcome = Outcome::Ended {
            exit,
            left: None,
            cycle,
            install: None,
            late: None,
            own: Some(self.cause),
        };
        closed(outcome)
    }
}
