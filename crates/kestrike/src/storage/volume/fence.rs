//! Before its first medium command, the attach requires [`Fenced`] from the fresh Report, restart Report #2, takeover Report #2, the Report at the Register, Acquire and Report gate, or the attached driver's single-reach statement.
//!
//! GATE-BEFORE-MEDIUM: before [`Fenced`] exists the volume submits only reservation commands. [`Fenced::restarted`] is the fencing boundary of the same-host restart sequence (`failover::restart`): it reads that sequence's Report #2, which follows the ready wait and the self Preempt-and-Abort, and a volume whose authority carries it passes the gate with no gate command. [`Fenced::fresh`] is the fencing boundary of the fresh first acquisition (`failover::fresh`): it reads that path's fresh Report, which follows the acknowledged `E` bump, the own Register and the own type-2 Acquire, and passes the gate the same way. [`Fenced::restarted`] is also the admission capability of the same-volume takeover (`failover::takeover`): it reads the Report that follows the acknowledged takeover compare-and-swap and the Preempt-and-Abort of the superseded holder's key, the predecessor's or a holder whose tenure the predecessor's line of takeovers superseded, and passes the gate the same way. [`Fenced::sole_registrant`] is the Register, Acquire and Report gate's constructor; that gate runs under a [`Machine::gated`](crate::failover::serving::Machine::gated) machine, which holds the tenure's token for the attach's own pair before the boundary, and a Report timeout or a clock fault before its Report renews a window ends the attach `Unfenced(AuthorityLost)`. It reads the Report this attach took after its own Register and its own type-2 Acquire succeeded, and mints only when the Report's registrant count is conclusive, the Report shows a type-2 reservation, exactly one record carries the own host ID, and that record's (host ID, key) pair is the one holder and the one registrant.
//!
//! SINGLE-REACH: when the driver states single reach and no reservation limits at the gate step, the gate passes a pending [`Fenced`] value only on [`Basis::Record`], ends `Unfenced(Unsupported)` for a [`Basis::Report`] value of the driver's pair, or uses the statement to mint [`Fenced::single_reach`] for the held serving token's pair.
//!
//! GENERATION-WAIT: Only a single-reach tenure that opens in generation 2 or later with [`Labeled::Unlabeled`] requires a generation wait. For such a tenure, the gate samples the serving clock before taking or minting a fence. If the sample is unavailable, that gate step defers crossing and preserves the phase, pending fence and last close. Under a held token with no pending fence, the deadline pass that reads the same clock fault ends the attach `Unfenced(AuthorityLost)`. On crossing, the gate records `now.saturating_add(GENERATION_WAIT_US)` as the serving machine's last close. Only a naming shard-record read sent after that close can open the window. The bootstrap waits for the window to open before submitting device commands.
//!
//! WINDOW-WAIT: A tenure that can stand inside another host's serving window on a volume that several hosts reach answers no get and acknowledges no fill and no invalidation until that window has passed by its own count. The host that ran the tenure's sequence states it on the authority (`ServingAuthority::displacing`): for a takeover, whose preempt names another host's key; for a restart whose volume record records, for another host, a pair that pins no live attach, or whose generation above 1 names no checkpoint; and for a first acquisition above generation 1, which stands behind a flip. For such an authority the gate's reservation arm takes a close before it passes the pending value: the serving clock's reading that the host took behind the completion of the sequence's preempt, or this step's own reading where the authority carries none, plus the least time that the tenure's own serving window does not reach (`window_outlasted_us`: the window counted on a clock `CLOCK_RATE_PPM` slow against that time counted on a clock as fast). Where the gate needs its own reading and the sample is unavailable, that gate step defers the crossing and preserves the phase and the pending value. The crossing records the close on the authority, and `authority_ready` steps the serving machine's read readiness only once the owner's latest deadline sample has reached the close. Until then the machine is `Recovering`: its Report window admits the bootstrap's commands, and it admits no get, no fill and no reply. The bootstrap runs inside the wait: the preempt removed the displaced registration, so a later command of that registration ends with a reservation conflict, and what an earlier command of it left is judged as ADMISSION-CAPABILITY states, with the wait as without it. The close counts the tenure's own window: an owner whose window is longer than its successor's is not covered by the wait, so the zone's owners state one `window_us`. No reading is stored, so a restart inside a wait takes a reading of its own. GENERATION-WAIT records its close in the serving machine, where it holds the bootstrap as well, since no reservation ends a former owner's commands on a device that one host reaches; this close holds the read readiness alone.
//!
//! ADMISSION-CAPABILITY: a [`Fenced`] value licenses the volume's medium work under its tenure. A Report establishes admission by showing the own pair holding after the sequence's reservation commands complete. [`Fenced::single_reach`] relies solely on the attached driver's statement of single reach for the own pair at the gate step. The reservation is a deposition observable and stops the ordinary new writes of a preempted registration. The Report shows the registrant set at one instant and the controller's view of completed commands, so the recovery order after the boundary, the record checks and the preservation mechanism carry the residual of an earlier registration's effect that is already past the controller.
//!
//! `pass_gate` admits medium commands only after the serving machine crosses its fencing boundary into `Recovering`. If the machine rejects the crossing, the medium gate stays shut. With debug assertions enabled, `pass_gate` panics; otherwise it ends the attach with `Unfenced(AuthorityLost)`.
//!
//! Passing the gate opens the driver's medium commands ([`Disk::admit_medium`]), moves the readiness word from `Detached` to `Loading` and admits the root probes, the named-slot reads, the root writes and payload reads. Payload writes need the bootstrap to reach `Open`, which follows the gate: [`WritableFill::receive`](crate::storage::WritableFill::receive) refuses `Bootstrapping` until the metadata opens, for fills reserved before the attach as well, and the readiness word refuses new fills until `Live`.
//!
//! The gate's Report is the serving machine's pending Report, so the Report deadline, the window renewal of an own-holder Report and the withdrawal on retirement evidence apply to it; the gate's verdict applies before the machine's event. On an open, unlost volume, a serving machine that withdraws, closes or reaches its window's end while the gate runs ends the attach `Unfenced(AuthorityLost)`, also after the owner's withdrawal close effects stopped metadata, and so does the gate's Report when it completes under such a machine. A close or the volume's loss during the gate keeps the outcome `Bootstrapping`. After a readiness withdrawal by [`Storage::withdraw`](super::super::Storage::withdraw) under a serving machine that still holds authority, an outstanding gate command still takes its verdict: a refused or failed command ends the attach `Unfenced`, and a passing Report sets the gate while the readiness word stays `Withheld`, so no medium command follows.
//!
//! GATE-COMMAND-DEADLINE: the gate reads the serving clock before it submits a Register or an Acquire, and an accepted submit makes that reading the owner's latest sample. Each tick applies its terminals before its metadata step checks the deadline. If the command is still pending and the owner's latest deadline sample exceeds that reading by more than `limits.preempt_timeout()`, the attach ends `Unfenced(CommandFailed)` for that step. The overdue command is the gate's last command. The medium gate stays shut when the command completes later (GATE-BEFORE-MEDIUM).
//!
//! The Register, Acquire and Report gate judges the registrant set one Report shows. It drains no earlier incarnation's commands, and it admits an earlier incarnation registered under the same host ID and key as this attach. A Register or Acquire that a registration of another key refuses ends `CommandFailed`; another pair in a successful Report ends `ForeignHolder` or `ForeignRegistrant`.

pub use super::super::device::{Basis, Fenced};
use super::super::device::{
    Classification, CommandToken, DeviceStatus, Disk, KEY_DATA_BYTES, ReportError,
    ReservationCommand, Terminal,
};
use super::super::os::Platform;
use super::super::readiness::Event;
use super::super::recovery::{Labeled, MetadataOutcome};
use super::attach::Volume;
use super::authority::Unsent;
use super::metadata::Phase;
use super::tick::{busy, lost};
use crate::failover::bounds::Bounds;
use crate::failover::evidence::{NotSole, Pair, Report};
use crate::failover::serving::State;
use crate::failover::single_reach::GENERATION_WAIT_US;
use crate::failover::zone_loop::config::window_outlasted_us;

/// The gate's verdict on its Report for the own pair `own`: `succeeded` says whether the Report's status classified as success over its transfer length, and `parsed` holds the parse of its bytes, `Err(Some)` for a parse error or the refusal the table recorded in place of withheld bytes, or `Err(None)` when the driver reports no reservation limits or the table holds neither the bytes nor a refusal.
pub(super) fn judge(
    succeeded: bool,
    parsed: &Result<Report<'_>, Option<ReportError>>,
    own: Pair,
    bounds: &Bounds,
) -> Result<Fenced, GateRefusal> {
    if !succeeded {
        return Err(GateRefusal::CommandFailed(GateStep::Report));
    }
    match parsed {
        Ok(report) => Fenced::sole_registrant(report, own, bounds),
        Err(Some(error)) => Err(error.refusal().into()),
        Err(None) => Err(GateRefusal::ReportUnreadable),
    }
}

#[cfg(test)]
thread_local! {
    /// With a pending value or a serving token, the test gate accepts a driver that states neither reservation limits nor single reach when the flag is set (the default). Clearing the flag makes the gate return `Unsupported` for that driver.
    pub(crate) static UNGATED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// `Ungated` restores the previous [`UNGATED`] value on drop, an assertion's unwinding included.
#[cfg(test)]
pub(crate) struct Ungated(bool, std::marker::PhantomData<*const ()>);

#[cfg(test)]
impl Drop for Ungated {
    fn drop(&mut self) {
        UNGATED.set(self.0);
    }
}

/// Clears the test-only ungated pass on this thread until the returned guard drops.
#[cfg(test)]
#[must_use]
pub(crate) fn gated() -> Ungated {
    Ungated(UNGATED.replace(false), std::marker::PhantomData)
}

#[cfg(test)]
thread_local! {
    /// WINDOW-WAIT in a test build: the gate records the close of a tenure that states a displaced host while the
    /// flag is set, and it is set by default, so a case runs the wait as the product does, whose gate reads no
    /// flag. A harness that builds an owner and scripts its tenure from the first turn clears the flag for its
    /// thread ([`window_wait_left_out`]). What that hides: behind such a harness a tenure answers at once where
    /// the product's waits, so no case behind it holds anything of the wait or of what a wait delays, and the
    /// harness says so where it clears the flag.
    pub(crate) static WINDOW_WAITS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// `WaitLeftOut` restores the previous [`WINDOW_WAITS`] value on drop, an assertion's unwinding included.
#[cfg(test)]
pub(crate) struct WaitLeftOut(bool, std::marker::PhantomData<*const ()>);

#[cfg(test)]
impl Drop for WaitLeftOut {
    fn drop(&mut self) {
        WINDOW_WAITS.set(self.0);
    }
}

/// Leaves the window wait out on this thread until the returned guard drops. It is for the one function of a
/// harness that builds an owner whose script takes its tenure from the first turn; no case calls it for itself.
#[cfg(test)]
#[must_use]
pub(crate) fn window_wait_left_out() -> WaitLeftOut {
    WaitLeftOut(WINDOW_WAITS.replace(false), std::marker::PhantomData)
}

/// Why the attach refused at its gate, with no medium command issued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateRefusal {
    /// At the deciding gate step the driver states both reservation limits and single reach, or states neither; or a
    /// pending [`Basis::Report`] value belongs to the driver's pair and the driver states single reach only.
    Unsupported,
    /// The table refused the Register, the Acquire or the Report for a reason other than a full queue or the device's loss, or the command completed without success; a Report whose status deposes the serving machine ends `AuthorityLost` instead.
    /// `CommandFailed` also covers a Register or an Acquire that stays pending past `preempt_timeout`.
    CommandFailed(GateStep),
    /// The serving machine withdrew, closed or reached its window's end while the gate ran, or rejected the boundary crossing of a passing gate.
    AuthorityLost,
    /// `ReportUnreadable` covers missing Report data, bytes withheld for truncated or inconclusive headers, parse failures, and registrant counts that exceed bounds or disagree with entries. A reservation-type parse failure of a type NVMe defines other than Exclusive Access (1, 3 to 6) maps to `ReservationType`, and one of any other type value to `ReportUnreadable`; withheld `DuplicateOwnHostId` or `OwnHostIdKey` refusals map to `DuplicateOwnRecord`; a `DuplicateKey` or `Identity` parse failure maps to `ForeignRegistrant`.
    ReportUnreadable,
    /// The Report shows no reservation (type 0), or a reservation of another type NVMe defines (1, 3 to 6), after the
    /// Acquire.
    ReservationType,
    /// A pair other than this volume's own holds the reservation.
    ForeignHolder,
    /// A pair other than this volume's own is registered.
    ForeignRegistrant,
    /// A record other than the own record carries this volume's own host ID: a second record, or the one such record under another key.
    DuplicateOwnRecord,
    /// The gate's Report ends [`NotSole::NotHolder`], or a single-reach driver's statement names a pair other than the pending value's or the serving token's, or the gate's value and a held serving token name different pairs at the crossing.
    NotHolder,
}

impl From<NotSole> for GateRefusal {
    fn from(refusal: NotSole) -> Self {
        match refusal {
            NotSole::Unreadable | NotSole::Excess => Self::ReportUnreadable,
            NotSole::ReservationType => Self::ReservationType,
            NotSole::DuplicateOwnRecord => Self::DuplicateOwnRecord,
            NotSole::ForeignHolder => Self::ForeignHolder,
            NotSole::ForeignRegistrant => Self::ForeignRegistrant,
            NotSole::NotHolder => Self::NotHolder,
        }
    }
}

/// `ReachArm` records the single-reach decision for one gate step.
enum ReachArm {
    Unstated,
    Wait,
    Pending,
    Minted(Fenced),
    /// The pending value or the serving token names a pair other than the stating driver's own.
    Foreign,
    /// The pending value names the driver's own pair on [`Basis::Report`]; the gate refuses it as
    /// `GateRefusal::Unsupported`.
    Unrenewable,
}

/// One reservation command of the gate's sequence, in issue order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateStep {
    Register,
    Acquire,
    Report,
}

impl super::authority::ServingAuthority {
    pub(crate) fn generation_wait_us(&self) -> u64 {
        match self.label == Labeled::Unlabeled && self.session.generation().get() > 1 {
            true => GENERATION_WAIT_US,
            false => 0,
        }
    }

    /// WINDOW-WAIT: the least time on this owner's clock that its own serving window, counted on another owner's
    /// clock, does not reach.
    pub(crate) fn window_wait_us(&self) -> u64 {
        window_outlasted_us(self.bounds.window())
    }
}

impl<P: Platform, D: Disk> Volume<'_, '_, P, D> {
    /// An authority carrying [`Fenced::restarted`] immediately satisfies the attach gate on a reservation-capable driver. Before that arm passes a pending value it takes the close of an authority that states a displaced host (WINDOW-WAIT); where it needs a reading of its own and the sample is unavailable, it leaves the step for a later tick.
    ///
    /// A full table or device queue, an unavailable clock sample or exhausted ordinals return zero and leave the step for a later tick; a refusal for the device's loss loses the volume; any other refusal ends the attach `Unfenced(CommandFailed)`. A driver that states reservation limits and single reach, or neither, ends `Unfenced(Unsupported)`; while [`UNGATED`] holds, test builds instead pass a driver that states neither under a pending value, or under a held token through [`Fenced::assumed_for`] that token's pair, so simulated-device fixtures without reservation commands run the bootstrap after the gate. On a driver that states single reach alone, the gate passes a pending value on [`Basis::Record`], ends `Unfenced(Unsupported)` for a pending [`Basis::Report`] value of the driver's pair, or mints [`Fenced::single_reach`] for the held token's pair, with no gate command; a pending value or token of a pair other than the driver's ends `Unfenced(NotHolder)`. A driver that states reservation limits ends `Unfenced(Unsupported)` for a pending [`Basis::Record`] value unless a held token of another pair ends it `Unfenced(NotHolder)` first. On every arm, a pending value under a held token of another pair ends `Unfenced(NotHolder)`, unless [`pass_gate`](Self::pass_gate) reads a device loss ahead of its pair check: the bootstrap then stops with its outcome at `Bootstrapping`.
    pub(super) fn gate_step(&mut self) -> u32 {
        let Phase::Gate {
            step,
            pending: None,
        } = self.metadata.phase
        else {
            return 0;
        };
        if self.table.reservation_limits().is_none() {
            let waits = self.waits_out_predecessor();
            let now = waits.then(|| self.authority.reading()).flatten();
            let closed_until = now.map(|now| now.saturating_add(GENERATION_WAIT_US));
            match self.single_reach_arm() {
                ReachArm::Pending | ReachArm::Minted(_) if waits && now.is_none() => return 0,
                ReachArm::Unstated => {}
                ReachArm::Wait => return 0,
                ReachArm::Pending => {
                    let fenced = self.authority.pending_fence.take();
                    self.pass_gate(fenced.expect("the arm read a pending value"), closed_until);
                    return 0;
                }
                ReachArm::Minted(fenced) => {
                    self.pass_gate(fenced, closed_until);
                    return 0;
                }
                ReachArm::Foreign => {
                    self.end(MetadataOutcome::Unfenced(GateRefusal::NotHolder));
                    return 0;
                }
                ReachArm::Unrenewable => {
                    self.end(MetadataOutcome::Unfenced(GateRefusal::Unsupported));
                    return 0;
                }
            }
            #[cfg(test)]
            if UNGATED.get() {
                if let Some(fenced) = self.authority.pending_fence.take() {
                    self.pass_gate(fenced, None);
                } else if let Some(token) = self.serving_token() {
                    let own = Pair {
                        exhid: token.exhid,
                        key: token.key,
                    };
                    self.pass_gate(Fenced::assumed_for(own), None);
                }
                return 0;
            }
            self.end(MetadataOutcome::Unfenced(GateRefusal::Unsupported));
            return 0;
        }
        if self.table.single_reach().is_some() {
            self.end(MetadataOutcome::Unfenced(GateRefusal::Unsupported));
            return 0;
        }
        if self.authority.pending_fence.is_some() {
            // WINDOW-WAIT: the close counts from the reading behind the displacing preempt or, with none, from this
            // step's own reading; a failed sample leaves the step for a later tick with the pending value kept.
            let displaced = self.authority.displaced;
            #[cfg(test)]
            let displaced = displaced.filter(|_| WINDOW_WAITS.get());
            let closes = match displaced.map(|since| since.or_else(|| self.authority.reading())) {
                Some(None) => return 0,
                Some(Some(since)) => Some(since.saturating_add(self.authority.window_wait_us())),
                None => None,
            };
            let fenced = self.authority.pending_fence.take();
            let fenced = fenced.expect("the step read a pending value");
            if fenced.basis() != Basis::Report && !self.held_by_another(&fenced) {
                self.end(MetadataOutcome::Unfenced(GateRefusal::Unsupported));
                return 0;
            }
            self.authority.closed_until = closes;
            self.pass_gate(fenced, None);
            return 0;
        }
        let Some(token) = self.serving_token() else {
            return 0;
        };
        let submitted = match step {
            GateStep::Register => {
                self.submit_timed(ReservationCommand::Register { new: token.key })
            }
            GateStep::Acquire => {
                self.submit_timed(ReservationCommand::Acquire { current: token.key })
            }
            GateStep::Report => self.submit_report(),
        };
        let submitted = match submitted {
            Ok(submitted) => submitted,
            Err(Unsent::Deferred) => return 0,
            Err(Unsent::Refused(refusal)) if busy(refusal) => return 0,
            Err(Unsent::Refused(refusal)) if lost(refusal) => {
                self.lost = true;
                self.halt_metadata();
                return 0;
            }
            Err(Unsent::Refused(_)) => {
                self.end(MetadataOutcome::Unfenced(GateRefusal::CommandFailed(step)));
                return 0;
            }
        };
        self.metadata.phase = Phase::Gate {
            step,
            pending: Some(submitted),
        };
        self.metadata.gate_since = self.authority.now;
        1
    }

    /// Returns whether the crossing records a close ahead of the clock (GENERATION-WAIT).
    fn waits_out_predecessor(&self) -> bool {
        self.authority.generation_wait_us() > 0
    }

    fn single_reach_arm(&self) -> ReachArm {
        let Some(reach) = self.table.single_reach() else {
            return ReachArm::Unstated;
        };
        let held = self.serving_token().map(|token| Pair {
            exhid: token.exhid,
            key: token.key,
        });
        if let Some(pending) = &self.authority.pending_fence {
            let own = reach.own();
            return match pending.own() == own && held.is_none_or(|held| held == own) {
                false => ReachArm::Foreign,
                true if pending.basis() == Basis::Record => ReachArm::Pending,
                true => ReachArm::Unrenewable,
            };
        }
        match held {
            Some(held) => {
                Fenced::single_reach(&reach, held).map_or(ReachArm::Foreign, ReachArm::Minted)
            }
            None => ReachArm::Wait,
        }
    }

    fn held_by_another(&self, fenced: &Fenced) -> bool {
        let own = fenced.own();
        self.serving_token()
            .is_some_and(|token| (token.exhid, token.key) != (own.exhid, own.key))
    }

    /// Successful submission records the pre-submit clock reading in `authority.now`, which `gate_step` copies to `gate_since`; a submission error skips that update.
    fn submit_timed(&mut self, command: ReservationCommand) -> Result<CommandToken, Unsent> {
        let now = self.authority.reading().ok_or(Unsent::Deferred)?;
        let token = self.submit_ordered(|_| command)?;
        self.authority.now = now;
        Ok(token)
    }

    /// The refusal that ends the gate at this tick: `AuthorityLost` when the serving machine lost authority while the gate runs, else `CommandFailed` for a pending `Register` or `Acquire` whose submit sample the owner's latest deadline sample exceeds by more than `limits.preempt_timeout()`.
    pub(super) fn gate_refusal(&self) -> Option<GateRefusal> {
        let Phase::Gate { step, pending } = self.metadata.phase else {
            return None;
        };
        if self.gate_authority_lost() {
            return Some(GateRefusal::AuthorityLost);
        }
        if pending.is_none() || step == GateStep::Report {
            return None;
        }
        let limits = self.table.reservation_limits()?;
        (self.authority.now.saturating_sub(self.metadata.gate_since) > limits.preempt_timeout())
            .then_some(GateRefusal::CommandFailed(step))
    }

    /// Whether a gate step runs at this tick; `metadata_ready` and `metadata_step` both read this predicate. Before the fencing boundary, a step runs under a pending value or a serving token and decides the gate. With neither value, a step runs for a driver that states both reservation limits and single reach, or states neither, and ends that driver's gate `Unfenced(Unsupported)`; a driver that states exactly one of the two waits. In a test build with the ungated pass set, its default, the step for a driver that states neither leaves the gate waiting while the authority holds neither value.
    pub(super) fn gate_admitted(&self) -> bool {
        self.authority_state() == State::PreBoundary
            && (self.authority.pending_fence.is_some()
                || self.serving_token().is_some()
                || (self.table.reservation_limits().is_none()
                    == self.table.single_reach().is_none()))
    }

    pub(crate) fn window_basis(&self) -> Option<Basis> {
        self.authority.machine.basis()
    }

    pub(crate) fn report_period(&self) -> u64 {
        self.authority.bounds.report_period()
    }

    /// `serving_now` returns a fresh serving-clock sample for deadline checks.
    pub(crate) fn serving_now(&mut self) -> u64 {
        self.authority_deadlines();
        self.authority_effects();
        self.authority.now
    }

    pub(crate) fn record_window_open(&mut self) -> bool {
        let now = self.serving_now();
        self.metadata_admitted(crate::failover::serving::MetadataKind::CheckpointRoot, now)
    }

    /// The Report window's start, its end and its last close, read with no clock sample.
    pub(crate) fn serving_window(&self) -> (Option<u64>, Option<u64>, Option<u64>) {
        let machine = &self.authority.machine;
        (
            machine.window_start(),
            machine.window_end(),
            machine.expired_at(),
        )
    }

    /// WINDOW-WAIT: while reads stand closed behind the close the gate recorded, the microseconds from the owner's
    /// latest deadline sample to that close. `None` once reads opened, and for a tenure that waits for no window.
    /// Read with no clock sample.
    pub(crate) fn window_wait_left(&self) -> Option<u64> {
        let a = &self.authority;
        let waits = a.machine.state() == State::Recovering;
        let close = a.closed_until.filter(|close| waits && a.now < *close)?;
        Some(close - a.now)
    }

    /// The refusal the authority recorded, which its report states in the place of its read gate's denial. Read
    /// with no clock sample.
    pub(crate) fn authority_refusal(&self) -> Option<super::authority::AuthorityRefusal> {
        self.authority.refusal
    }

    /// The inputs of the availability withhold, which the authority's report judges at its clock reading. Read
    /// with no clock sample.
    pub(crate) fn withhold_inputs(&self) -> crate::failover::withhold::Withhold {
        *self.authority.machine.withhold()
    }

    /// Whether the serving machine withdrew, closed or reached its window's end while the gate runs. A gated machine
    /// gains a window when its gate's Report renews one; before that, any expiry, a Report timeout or a clock fault,
    /// counts as the window's end.
    pub(super) fn gate_authority_lost(&self) -> bool {
        if !matches!(self.metadata.phase, Phase::Gate { .. }) {
            return false;
        }
        let a = &self.authority;
        let window_over = match a.machine.window_end() {
            Some(end) => a.now >= end,
            None => a.pending_fence.is_none() && a.machine.expired_at().is_some(),
        };
        matches!(self.authority_state(), State::Withdrawn | State::Closed) || window_over
    }

    /// Whether `command` is the gate's outstanding Report.
    pub(super) fn gate_awaits(&self, command: CommandToken) -> bool {
        matches!(
            self.metadata.phase,
            Phase::Gate {
                step: GateStep::Report,
                pending: Some(pending),
            } if pending == command
        )
    }

    /// Applies `terminal` when it ends the gate's outstanding Register or Acquire, and returns whether it did. The serving machine owns the Report's terminal, so a Report terminal that reaches here, one whose Report timed out, counts as stale.
    pub(super) fn gate_terminal(&mut self, terminal: &Terminal<'_>) -> bool {
        let Phase::Gate {
            step,
            pending: Some(pending),
        } = self.metadata.phase
        else {
            return false;
        };
        let Terminal::Reservation { token, status, .. } = *terminal else {
            return false;
        };
        if token != pending {
            return false;
        }
        let next = match step {
            GateStep::Register => GateStep::Acquire,
            GateStep::Acquire => GateStep::Report,
            GateStep::Report => return false,
        };
        if !status.is_some_and(|status| succeeded(status, KEY_DATA_BYTES)) {
            self.end(MetadataOutcome::Unfenced(GateRefusal::CommandFailed(step)));
            return true;
        }
        self.metadata.phase = Phase::Gate {
            step: next,
            pending: None,
        };
        true
    }

    /// Passes the gate under `verdict`'s value, or ends the attach `Unfenced` with its refusal.
    pub(super) fn gate_judged(&mut self, verdict: Result<Fenced, GateRefusal>) {
        match verdict {
            Ok(fenced) => self.pass_gate(fenced, None),
            Err(refusal) => self.end(MetadataOutcome::Unfenced(refusal)),
        }
    }

    /// `pass_gate` first reads the driver's latched loss: a lost volume stops its bootstrap ahead of the crossing and keeps the driver's medium gate shut. If `fenced.own()` and a held serving token differ in `exhid` or `key`, `pass_gate` ends the attach with `Unfenced(NotHolder)` before attempting the crossing. The driver admits medium commands only after the serving machine crosses its fencing boundary into `Recovering` under `fenced`. The bootstrap then probes slot A, and the readiness word becomes `Loading`. If the machine rejects the crossing, the driver keeps its medium gate shut: `pass_gate` panics with debug assertions enabled; otherwise, it records [`AuthorityRefusal::Boundary`](super::authority::AuthorityRefusal::Boundary) and ends the attach with `Unfenced(AuthorityLost)`.
    ///
    /// When `closed_until` is `Some`, a successful crossing records it as the machine's last close (GENERATION-WAIT).
    fn pass_gate(&mut self, fenced: Fenced, closed_until: Option<u64>) {
        debug_assert!(
            self.metadata.fenced.is_none() && matches!(self.metadata.phase, Phase::Gate { .. }),
            "the gate passes once, from its own phase"
        );
        if self.observe_driver_loss() {
            return;
        }
        if self.held_by_another(&fenced) {
            self.end(MetadataOutcome::Unfenced(GateRefusal::NotHolder));
            return;
        }
        let crossed = self.authority.machine.cross_boundary(&fenced);
        debug_assert!(
            matches!(
                crossed,
                crate::failover::serving::Outcome::Moved {
                    to: State::Recovering,
                    ..
                }
            ),
            "a passing gate moves a PreBoundary machine to Recovering: {crossed:?}"
        );
        if matches!(crossed, crate::failover::serving::Outcome::Rejected(_)) {
            self.authority.refusal = Some(super::authority::AuthorityRefusal::Boundary);
            self.authority_effects();
            self.end(MetadataOutcome::Unfenced(GateRefusal::AuthorityLost));
            return;
        }
        if let Some(until) = closed_until {
            let machine = &mut self.authority.machine;
            machine.step(crate::failover::serving::Event::Expire { now: until });
        }
        self.table.admit_medium(&fenced);
        self.authority_effects();
        self.metadata.fenced = Some(fenced);
        self.metadata.phase = Phase::ProbeA;
        let _ = self.storage.readiness.apply(Event::Attach);
    }
}

/// Whether a reservation command's status reports success over its transfer length `requested`, as the command table classifies it.
pub(super) fn succeeded(status: DeviceStatus, requested: u32) -> bool {
    matches!(status.classify(requested), Classification::Success)
}

#[cfg(test)]
#[path = "fence_tests.rs"]
mod tests;
