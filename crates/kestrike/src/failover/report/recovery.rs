//! The producer keeps one [`RecoveryStatus`] per volume for the writer's boot and copies
//! [`RecoveryStatus::recovery`] into the entry's recovery part. The host composition marks each recovery attempt's
//! start and end on it: [`recover`](crate::host::recover::recover) for the restart or fresh sequence it runs and
//! [`stand_by`](crate::host::recover::stand_by) for each takeover, so an attempt's kind is the sequence that ran.
//! [`begin`](crate::host::incarnation::begin) marks its own refusals over a single-reach record: the kind is the
//! role's sequence, which `begin` refused before it ran.
//!
//! A cold-fallback record enters a status by one call, [`RecoveryStatus::fell_back`], from two places: the
//! fallback notes its own clear behind the store's answer (`host::fallback`), and a caller whose incarnation
//! is one process notes, on the status it starts from, the record that an earlier owner process kept in the
//! state directory ahead of its clear (`OwnerLock::kept_status` of `bind`). [`RecoveryStatus::fallen_back_behind`]
//! is the one rule of a stale record for both: it gives the record only for an attach of the record's
//! generation and owner at a higher `E`, and the owner's entry reports it at a cold open alone. The
//! acknowledgment that retires a record holds for one status in memory; a later process that reads the kept
//! record notes it again.

use super::{
    Carried, Recovery, RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryOutcome, StoreClass,
};
use crate::failover::evidence::Pair;
use crate::failover::retire::Target;
use crate::failover::{fresh, restart, single_reach, takeover};
use crate::storage::page_coverage::{FenceRefused, Withdraw};
use crate::storage::store::{Refusal, StoreError, Version};
use crate::storage::{LoadCause, LoadRefusal};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryRefusal {
    check: RecoveryCheck,
    next: RecoveryNext,
    store: Option<StoreClass>,
    /// A restart's lineage arm refused at a device command after its acknowledged bump, its Register, its preempt or
    /// its Report #2, or before its bump at a full registrant table.
    lineage: bool,
    unsent: bool,
}

/// RecoveryStatus tracks one volume's attempt count since writer boot, the last attempt's kind, start time on the
/// owner's turn clock, and outcome, and any retained cold-fallback record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryStatus {
    attempts: u32,
    last: Option<Attempt>,
    /// The cold-fallback record, and whether [`RecoveryStatus::acknowledge`] took an owner's entry that reports it.
    fell_back: Option<(FellBack, bool)>,
    dropped: Option<Target>,
    refusals: u32,
    /// The waiting host's enrolled pair and the process's shard write-back stage for that pair.
    barrier: Option<(Pair, Barrier)>,
}

/// A waiting process tracks its shard write-back for its host's enrolled pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Barrier {
    Unread,
    Owed(Version),
    Settled,
    Refused,
}

/// The refusal and cause of a warm load whose checkpoint the cold fallback dropped. The cause is one the fallback
/// drops behind ([`LoadCause::droppable`]), so a record names no clock class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FellBack {
    pub refusal: LoadRefusal,
    pub cause: LoadCause,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Attempt {
    kind: RecoveryKind,
    started_us: u64,
    outcome: Outcome,
    /// [`RecoveryStatus::start_takeover`] records the nominated `(g, owner, E)` here, and [`RecoveryStatus::start`] records
    /// `None` for every kind.
    target: Option<Target>,
    connect_us: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Running,
    Completed,
    Refused(RecoveryRefusal),
}

impl RecoveryStatus {
    pub const NO_ATTEMPT: Self = Self {
        attempts: 0,
        last: None,
        fell_back: None,
        dropped: None,
        refusals: 0,
        barrier: None,
    };

    pub fn barrier(&self, pair: Pair) -> Barrier {
        match self.barrier {
            Some((held, stage)) if held == pair => stage,
            _ => Barrier::Unread,
        }
    }

    /// After `settle`, `barrier(pair)` returns `stage`, and `barrier` returns `Barrier::Unread` for every other pair.
    ///
    /// ```compile_fail,E0624
    /// use kestrike::failover::evidence::Pair;
    /// use kestrike::failover::report::{Barrier, RecoveryStatus};
    ///
    /// fn settle(status: &mut RecoveryStatus, pair: Pair) {
    ///     status.settle(pair, Barrier::Settled);
    /// }
    /// ```
    pub(crate) fn settle(&mut self, pair: Pair, stage: Barrier) {
        self.barrier = Some((pair, stage));
    }

    pub fn checked(&mut self, refused: bool) -> u32 {
        self.refusals = match refused {
            true => self.refusals.saturating_add(1),
            false => 0,
        };
        self.refusals
    }

    pub fn refusals(&self) -> u32 {
        self.refusals
    }

    /// A start while an attempt runs replaces that attempt, which stays counted. A start clears the cold-fallback
    /// record once [`RecoveryStatus::acknowledge`] took an entry that reports the record.
    pub fn start(&mut self, kind: RecoveryKind, now_us: u64) {
        self.begin(kind, None, now_us);
    }

    /// `start_takeover` starts a takeover attempt and records `target`, the nominated `(g, owner, E)`.
    pub fn start_takeover(&mut self, target: Target, now_us: u64) {
        self.begin(RecoveryKind::Takeover, Some(target), now_us);
    }

    fn begin(&mut self, kind: RecoveryKind, target: Option<Target>, now_us: u64) {
        if self.fell_back.is_some_and(|(_, reached)| reached) {
            self.fell_back = None;
            self.dropped = None;
        }
        self.attempts = self.attempts.saturating_add(1);
        self.last = Some(Attempt {
            kind,
            started_us: now_us,
            outcome: Outcome::Running,
            target,
            connect_us: None,
        });
    }

    /// `connected` records `waited_us` on the running attempt; `start` and `start_takeover` clear it.
    pub fn connected(&mut self, waited_us: u64) {
        if let Some(attempt) = self.last.as_mut()
            && attempt.outcome == Outcome::Running
        {
            attempt.connect_us = Some(waited_us);
        }
    }

    pub fn connect_us(&self) -> Option<u64> {
        self.last.and_then(|attempt| attempt.connect_us)
    }

    /// `takeover` returns the `Recovery` value for `now_us` and the recorded target while the last attempt is a
    /// takeover that [`RecoveryStatus::start_takeover`] started, and `None` otherwise.
    pub fn takeover(&self, now_us: u64) -> Option<(Recovery, Target)> {
        let attempt = self.last?;
        let target = attempt
            .target
            .filter(|_| attempt.kind == RecoveryKind::Takeover)?;
        Some((self.recovery(now_us), target))
    }

    /// `lineage` marks a running restart attempt as the lineage arm's, keeping its count and start: the host
    /// composition calls it once the tenure of a restart that went through that arm
    /// ([`restart::Restarted::lineage`]) is built, ahead of [`RecoveryStatus::complete`], and
    /// [`RecoveryStatus::refuse`] calls it for a refusal at the arm's full-table check, its Register, its preempt, its
    /// Report #2 command or a Report #2 the arm refused as unreadable, each before any fencing boundary. It changes no
    /// other attempt.
    pub fn lineage(&mut self) {
        if let Some(attempt) = self.last.as_mut().filter(|attempt| {
            attempt.outcome == Outcome::Running && attempt.kind == RecoveryKind::Restart
        }) {
            attempt.kind = RecoveryKind::Lineage;
        }
    }

    pub(crate) fn unresumed(&mut self) {
        if let Some(attempt) = self.last.as_mut().filter(|attempt| {
            attempt.outcome == Outcome::Running && attempt.kind == RecoveryKind::Fresh
        }) {
            attempt.kind = RecoveryKind::Restart;
        }
    }

    /// `complete` changes the status only when an attempt is running, ending that attempt.
    pub fn complete(&mut self) {
        self.end(Outcome::Completed);
    }

    /// `refuse` ends the running attempt with `refusal`, as [`RecoveryStatus::complete`] ends it. A running restart
    /// attempt that `refusal` refuses at a device command of the lineage arm, or at the arm's full-table check, reads
    /// kind `lineage`, so the attempt's `check = recorded-holder` names the arm's own hold: the planner's device-hold guard
    /// (`failover::zone_loop`) reads it as a device hold, and a restart's plain recorded-holder hold keeps kind
    /// `restart`.
    pub fn refuse(&mut self, refusal: RecoveryRefusal) {
        if refusal.lineage {
            self.lineage();
        }
        self.end(Outcome::Refused(refusal));
    }

    pub fn unsent(&self) -> bool {
        matches!(
            self.last.map(|attempt| attempt.outcome),
            Some(Outcome::Refused(refusal)) if refusal.unsent
        )
    }

    /// Whether the last attempt runs.
    pub fn running(&self) -> bool {
        self.last
            .is_some_and(|attempt| attempt.outcome == Outcome::Running)
    }

    /// Whether the last attempt holds a recovery slot: it runs, or it refused with a next step of hold or restart.
    pub fn holds_slot(&self) -> bool {
        self.last.is_some_and(|attempt| match attempt.outcome {
            Outcome::Running => true,
            Outcome::Refused(refusal) => match refusal.next {
                RecoveryNext::Hold | RecoveryNext::Restart => true,
                RecoveryNext::Stop | RecoveryNext::Flip => false,
            },
            Outcome::Completed => false,
        })
    }

    /// The cold-fallback record persists until the first start after [`RecoveryStatus::acknowledge`] takes an entry
    /// that reports the record.
    pub fn fell_back(&mut self, refusal: LoadRefusal, cause: LoadCause, dropped: Target) {
        if cause.droppable() {
            self.fell_back = Some((FellBack { refusal, cause }, false));
            self.dropped = Some(dropped);
        }
    }

    pub fn fallen_back(&self) -> Option<FellBack> {
        self.fell_back.map(|(fell_back, _)| fell_back)
    }

    pub fn fallen_back_behind(&self, attach: Target) -> Option<FellBack> {
        let behind = self.dropped.is_some_and(|dropped| {
            (dropped.generation, dropped.owner) == (attach.generation, attach.owner)
                && dropped.attempts < attach.attempts
        });
        self.fallen_back().filter(|_| behind)
    }

    /// `acknowledge` marks the cold-fallback record as reported when `carried.reported` matches the record for
    /// `carried.attach` ([`RecoveryStatus::fallen_back_behind`]). A [`Carried`] comes from the seal of a report that
    /// holds its entry ([`Writer::carried`](super::Writer::carried)), so the mark follows that seal.
    pub fn acknowledge(&mut self, carried: &Carried) {
        let reported = self.fallen_back_behind(carried.attach) == Some(carried.reported);
        if let Some((_, acknowledged)) = self.fell_back.as_mut() {
            *acknowledged |= reported;
        }
    }

    fn end(&mut self, outcome: Outcome) {
        if let Some(attempt) = self
            .last
            .as_mut()
            .filter(|attempt| attempt.outcome == Outcome::Running)
        {
            attempt.outcome = outcome;
        }
    }

    /// `started_us` returns the `now_us` value recorded when the last attempt began.
    pub fn started_us(&self) -> Option<u64> {
        self.last.map(|attempt| attempt.started_us)
    }

    /// The age is absent when `now_us` reads before the last attempt's start.
    pub fn recovery(&self, now_us: u64) -> Recovery {
        let Some(attempt) = self.last else {
            return Recovery {
                attempts: Some(self.attempts),
                ..Recovery::UNAVAILABLE
            };
        };
        let (outcome, refusal) = match attempt.outcome {
            Outcome::Running => (RecoveryOutcome::Running, None),
            Outcome::Completed => (RecoveryOutcome::Completed, None),
            Outcome::Refused(refusal) => (RecoveryOutcome::Refused, Some(refusal)),
        };
        Recovery {
            kind: Some(attempt.kind),
            outcome: Some(outcome),
            check: refusal.map(|r| r.check),
            next: refusal.map(|r| r.next),
            store: refusal.and_then(|r| r.store),
            attempts: Some(self.attempts),
            age_us: now_us.checked_sub(attempt.started_us),
        }
    }
}

fn unsent(store: Option<&StoreError>) -> bool {
    matches!(store, Some(StoreError::Refused(Refusal::Unsent)))
}

impl From<&restart::Refused> for RecoveryRefusal {
    fn from(refused: &restart::Refused) -> Self {
        let next = match (refused.flip, refused.recovery) {
            (Some(_), _) => RecoveryNext::Flip,
            (None, Some(_)) => RecoveryNext::Hold,
            (None, None) => RecoveryNext::Stop,
        };
        let (check, store) = restart_check(&refused.check);
        Self {
            check,
            next,
            store: store.map(StoreClass::from),
            unsent: unsent(store),
            lineage: lineage_device(&refused.check),
        }
    }
}

/// Whether `check` is the lineage arm's own hold: a device command of the arm that ended without success, the
/// Register, the preempt or Report #2, a Report #2 refused as unreadable
/// ([`NotSole::Unreadable`](crate::failover::evidence::NotSole::Unreadable)) included, since such a Report shows no
/// holder; or the full registrant table the arm refused to register into ([`restart::Lineage::Full`]), which lasts
/// until a registration leaves the table, so it pages as the device holds do. A failed shard reread, a superseded
/// tenure and a Report #2 refused on what it shows
/// ([`NotSole::observed`](crate::failover::evidence::NotSole::observed)) are no such hold.
fn lineage_device(check: &restart::Check) -> bool {
    use crate::failover::evidence::NotSole;
    use restart::{Check, Lineage};
    match check {
        Check::Lineage(Lineage::Register(_) | Lineage::Preempt(_) | Lineage::Full) => true,
        Check::Lineage(Lineage::Confirm(confirmed)) => {
            matches!(
                **confirmed,
                Check::SecondReport(_) | Check::NotSole(NotSole::Unreadable)
            )
        }
        _ => false,
    }
}

impl From<&takeover::Refused> for RecoveryRefusal {
    fn from(refused: &takeover::Refused) -> Self {
        let next = if refused.restarts() {
            RecoveryNext::Restart
        } else {
            RecoveryNext::Stop
        };
        let (check, store) = takeover_check(&refused.check);
        Self {
            check,
            next,
            store: store.map(StoreClass::from),
            unsent: unsent(store),
            lineage: false,
        }
    }
}

impl RecoveryRefusal {
    pub(crate) fn of_single_reach(refused: &single_reach::Refused, next: RecoveryNext) -> Self {
        let (check, store) = single_reach_check(&refused.check);
        Self {
            check,
            next,
            store: store.map(StoreClass::from),
            unsent: unsent(store),
            lineage: false,
        }
    }
}

fn single_reach_check(
    check: &single_reach::SingleReachCheck,
) -> (RecoveryCheck, Option<&StoreError>) {
    use RecoveryCheck as R;
    use single_reach::SingleReachCheck as C;
    match check {
        C::Records(error) => (R::Records, Some(error)),
        C::Deposed => (R::Deposed, None),
        C::Reach(_) | C::PastLimit(_) => (R::Records, None),
        C::Window(_) => (R::Window, None),
        C::Fresh => (R::Fresh, None),
        C::Restart => (R::Restart, None),
        C::Volume(_) | C::AttachPending => (R::Volume, None),
        C::Exhausted(_) => (R::Exhausted, None),
        C::SuffixOnly => (R::SuffixOnly, None),
        C::Origin => (R::Origin, None),
        C::Local(_) => (R::Local, None),
        C::EnrollRefused(_) => (R::EnrollRefused, None),
        C::Superseded => (R::Superseded, None),
        C::Persist(_) => (R::Persist, None),
        C::EnrollWrite(error) => (R::EnrollWrite, Some(error)),
        C::Driver(driver) => (driver_check(*driver), None),
        C::Attach(_) | C::Statement(_) | C::Mapped(_) | C::Unsupplied => (R::Driver, None),
        C::Ready(_) | C::Mint => (R::Ready, None),
        C::Bump(error) => (R::Bump, Some(error)),
        C::Confirm(error) | C::Reread(error) => (R::Confirm, Some(error)),
        C::Named | C::Unconfirmed => (R::Named, None),
        C::Coverage(refused) => (R::Coverage, fence_store(refused)),
        C::Hold(_) => (R::Hold, None),
        C::Release(_) => (R::Release, None),
    }
}

impl From<&fresh::Refused> for RecoveryRefusal {
    fn from(refused: &fresh::Refused) -> Self {
        let next = if refused.flip.is_some() {
            RecoveryNext::Flip
        } else if refused.check.restarts() {
            RecoveryNext::Restart
        } else {
            RecoveryNext::Stop
        };
        let (check, store) = fresh_check(&refused.check);
        Self {
            check,
            next,
            store: store.map(StoreClass::from),
            unsent: unsent(store),
            lineage: false,
        }
    }
}

fn withdraw_store(withdraw: &Withdraw) -> Option<&StoreError> {
    match withdraw {
        Withdraw::Store(error) => Some(error),
        Withdraw::NewerFence { .. }
        | Withdraw::Malformed { .. }
        | Withdraw::NoPage { .. }
        | Withdraw::Unpaired => None,
    }
}

fn fence_store(refused: &FenceRefused) -> Option<&StoreError> {
    match refused {
        FenceRefused::Fence(withdraw) => withdraw_store(withdraw),
        FenceRefused::Fencing(_) | FenceRefused::Unresolved { .. } => None,
    }
}

/// The label of a driver condition, in every sequence: an attach that refused for the recorded size reads a label
/// of its own, which tells it from the address, lock, binding and stale-record conditions that read `Driver` and
/// from a failed ready wait.
fn driver_check(driver: restart::Driver) -> RecoveryCheck {
    match driver {
        restart::Driver::GeometryMismatch => RecoveryCheck::GeometryMismatch,
        restart::Driver::LiveQueues
        | restart::Driver::KernelBinding
        | restart::Driver::StaleRecord => RecoveryCheck::Driver,
    }
}

fn restart_check(check: &restart::Check) -> (RecoveryCheck, Option<&StoreError>) {
    use RecoveryCheck as R;
    use restart::Check as C;
    match check {
        C::Records(error) => (R::Records, Some(error)),
        C::Deposed => (R::Deposed, None),
        C::Lineage(restart::Lineage::Reread(error)) => (R::RecordedHolder, Some(error)),
        C::Lineage(restart::Lineage::Confirm(check)) => (R::RecordedHolder, restart_check(check).1),
        C::RecordedHolder | C::Lineage(_) => (R::RecordedHolder, None),
        C::Unheld => (R::Unheld, None),
        C::Unfenced => (R::Unfenced, None),
        C::Fresh => (R::Fresh, None),
        C::Reach(_) | C::PastLimit(_) => (R::Records, None),
        C::Volume(_) => (R::Volume, None),
        C::Exhausted(_) => (R::Exhausted, None),
        C::SuffixOnly => (R::SuffixOnly, None),
        C::Named => (R::Named, None),
        C::Local(_) => (R::Local, None),
        C::Driver(driver) => (driver_check(*driver), None),
        C::Ready(_) => (R::Ready, None),
        C::HostId(_) => (R::HostId, None),
        C::FirstReport(_) => (R::FirstReport, None),
        C::NotHolding(_) => (R::NotHolding, None),
        C::Unobserved => (R::Unobserved, None),
        C::Bump(error) => (R::Bump, Some(error)),
        C::Preempt(_) => (R::Preempt, None),
        C::SecondReport(_) => (R::SecondReport, None),
        C::NotSole(_) => (R::NotSole, None),
        C::Coverage(refused) => (R::Coverage, fence_store(refused)),
        C::Confirm(error) => (R::Confirm, Some(error)),
    }
}

fn takeover_check(check: &takeover::Check) -> (RecoveryCheck, Option<&StoreError>) {
    use RecoveryCheck as R;
    use takeover::Check as C;
    match check {
        C::Records(error) => (R::Records, Some(error)),
        C::Stale => (R::Stale, None),
        C::Restart => (R::Restart, None),
        C::PastLimit(_) | C::Unvetted(_) => (R::Records, None),
        C::Exhausted(_) => (R::Exhausted, None),
        C::Volume(_) => (R::Volume, None),
        C::Predecessor => (R::Predecessor, None),
        C::Unfenced => (R::Unfenced, None),
        C::Local(_) => (R::Local, None),
        C::TakeOver(error) => (R::TakeOver, Some(error)),
        C::Driver(driver) => (driver_check(*driver), None),
        C::Ready(_) => (R::Ready, None),
        C::HostId(_) => (R::HostId, None),
        C::FirstReport(_) => (R::FirstReport, None),
        C::Unparsed(_) => (R::Unparsed, None),
        C::Holder(_) => (R::Holder, None),
        C::Register(_) => (R::Register, None),
        C::Preempt(_) => (R::Preempt, None),
        C::SecondReport(_) => (R::SecondReport, None),
        C::NotSole(_) => (R::NotSole, None),
        C::SecondUnparsed(_) => (R::SecondUnparsed, None),
        C::Superseded => (R::Superseded, None),
        C::Coverage(refused) => (R::Coverage, fence_store(refused)),
        C::SuffixOnly => (R::SuffixOnly, None),
        C::Named => (R::Named, None),
    }
}

fn fresh_check(check: &fresh::Check) -> (RecoveryCheck, Option<&StoreError>) {
    use RecoveryCheck as R;
    use fresh::Check as C;
    match check {
        C::Records(error) => (R::Records, Some(error)),
        C::Unobserved => (R::Unobserved, None),
        C::Deposed => (R::Deposed, None),
        C::Restart => (R::Restart, None),
        C::Reach(_) | C::PastLimit(_) => (R::Records, None),
        C::Volume(_) => (R::Volume, None),
        C::Origin => (R::Origin, None),
        C::Exhausted(_) => (R::Exhausted, None),
        C::Persist(_) => (R::Persist, None),
        C::EnrollWrite(error) => (R::EnrollWrite, Some(error)),
        C::EnrollRefused(_) => (R::EnrollRefused, None),
        C::Bump(error) => (R::Bump, Some(error)),
        C::Local(_) => (R::Local, None),
        C::HostId(_) => (R::HostId, None),
        C::Register(_) => (R::Register, None),
        C::Acquire(_) => (R::Acquire, None),
        C::Report(_) => (R::Report, None),
        C::NotSole(_) => (R::NotSole, None),
        C::Write(_) => (R::Write, None),
        C::Read(_) => (R::Read, None),
        C::Activation(_) => (R::Activation, None),
        C::Confirm(error) => (R::Confirm, Some(error)),
        C::Superseded => (R::Superseded, None),
        C::Named => (R::Named, None),
        // The page cap refused at the record checks reads the label of the fence's refusal of it.
        C::PageCap | C::Fencing(_) => (R::Fencing, None),
        C::Fence(withdraw) => (R::Fence, withdraw_store(withdraw)),
        C::UnresolvedPage { .. } => (R::UnresolvedPage, None),
        C::Retention { original, .. } => (R::Retention, fresh_check(original).1),
    }
}

impl From<&restart::Check> for RecoveryCheck {
    fn from(check: &restart::Check) -> Self {
        restart_check(check).0
    }
}

impl From<&takeover::Check> for RecoveryCheck {
    fn from(check: &takeover::Check) -> Self {
        takeover_check(check).0
    }
}

impl From<&fresh::Check> for RecoveryCheck {
    fn from(check: &fresh::Check) -> Self {
        fresh_check(check).0
    }
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
