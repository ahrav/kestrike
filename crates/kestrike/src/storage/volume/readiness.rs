//! The caller's surface of the readiness machine over an attached volume: `begin_replay` and `complete_replay` from the owner thread, and the storage's `withdraw` from any thread.
//!
//! ALLOCATION-READY: the RESET path has zero admitted bindings, so a matching subscription moves the volume from `Loaded` to `Live` at `begin_replay`; a warm bootstrap's restored bindings move it to `Replaying`, and `complete_replay` at the feed's tip reaches `Live`. Until `Live`, every fill reservation and builder promise refuses `Bootstrapping`.

use super::super::coverage::FeedContract;
use super::super::device::Disk;
use super::super::os::Platform;
use super::super::owner::Storage;
use super::super::readiness::{Event, ReadinessError, State};
use super::attach::Volume;
use super::report::{FillHold, HeldCause, RecoveryPhase};
use crate::failover::records::{Label, LabelState, ShardRecord};
use crate::failover::serving;
use crate::storage::store::Read;
use std::sync::atomic::Ordering;

impl<'s, 'a, P: Platform, D: Disk> Volume<'s, 'a, P, D> {
    /// `readiness` reads the volume's recovery readiness.
    pub fn readiness(&self) -> State {
        self.storage.readiness.state()
    }

    pub(crate) fn awaits_publish(&self) -> bool {
        self.storage.readiness.awaits_publish()
    }

    pub(crate) fn holds_every_fill(&self) -> bool {
        self.storage.readiness.holds_past_open()
    }

    pub(crate) fn holds_fills(&self) -> bool {
        let readiness = &self.storage.readiness;
        readiness.fill_hold().is_some() || readiness.awaits_publish()
    }

    pub fn fills_held(&self) -> Option<FillHold> {
        let left = self.left_units();
        let restored = self.recovery.report().held_units;
        let outside = (self.descriptor.geometry.payload_units()).saturating_sub(restored);
        let (cause, units) = match self.storage.readiness.fill_hold() {
            Some(true) => (HeldCause::Unit, outside),
            Some(false) => (HeldCause::Tail, outside),
            None if left > 0 => (HeldCause::LeftOut, left),
            None => return None,
        };
        Some(FillHold { cause, units })
    }

    pub(crate) fn replacing(&self) -> bool {
        self.storage.readiness.replacing()
    }

    pub(crate) fn replaced(&mut self) {
        self.storage.readiness.replace(false);
        self.storage.readiness.hold_fills(false);
        self.return_left();
    }

    pub(crate) fn returning(&self) -> bool {
        self.returning
    }

    pub(crate) fn lend_ahead(&mut self, ahead: bool) {
        self.ahead = ahead;
    }

    #[cfg(test)]
    pub(crate) fn lends_ahead(&self) -> bool {
        self.ahead
    }

    pub(crate) fn certify_to(&mut self, end: u64) {
        let words = &self.storage.returns;
        words.certain.fetch_max(end, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn certified_to(&self) -> u64 {
        let words = &self.storage.returns;
        words.certain.load(Ordering::Acquire)
    }

    pub(crate) fn certain(&self) -> bool {
        let words = &self.storage.returns;
        words.freed.load(Ordering::Acquire) <= words.certain.load(Ordering::Acquire)
    }

    pub(crate) fn may_send_ahead(&self) -> bool {
        self.ahead && self.certain()
    }

    pub(crate) fn sends_ahead(&mut self) -> bool {
        let ahead = self.may_send_ahead();
        self.report.lends += 1;
        self.report.lends_checked += u64::from(!ahead);
        ahead
    }

    /// `begin_replay` begins replay under a subscription to `feed` resuming after feed position `from`, zero before the first event. The volume recovers no feed position, so a subscription of another feed contract, or one resuming past zero, withholds the attempt; a matching one over zero admitted bindings reaches `Live`, and one over the warm bootstrap's restored bindings enters `Replaying`, which [`complete_replay`](Self::complete_replay) ends.
    ///
    /// # Errors
    ///
    /// `begin_replay` checks for latched device loss and for an ended serving authority before applying `BeginReplay`. Either yields `Ended(Withheld)` unless readiness is closed, in which case it yields `Ended(Closed)`. Otherwise, `begin_replay` returns `NotReady` while the load is incomplete, `AlreadyLive` after replay begins, or `Ended` when readiness is withheld or closed.
    /// Labeled volumes begin replay through [`begin_replay_under`](Self::begin_replay_under). For these volumes, `begin_replay` preserves the volume state and returns `Err(ReadinessError::NotReady)`.
    pub(crate) fn begin_replay(
        &mut self,
        feed: FeedContract,
        from: u64,
    ) -> Result<State, ReadinessError> {
        if !self.shared() {
            return Err(ReadinessError::NotReady);
        }
        self.replay_from(feed, from)
    }

    /// A committed label from `stated(read)` with `self.format_id() == Some(label.id)` admits the volume to the replay transitions described by [`begin_replay`](Self::begin_replay).
    pub(crate) fn begin_replay_under(
        &mut self,
        read: &Read<ShardRecord>,
        feed: FeedContract,
        from: u64,
    ) -> Result<State, ReadinessError> {
        let committed = self
            .stated(read)
            .filter(|label| label.state == LabelState::Committed);
        match committed {
            Some(Label { id, .. }) if self.format_id() == Some(id) => self.replay_from(feed, from),
            _ => self.begin_replay(feed, from),
        }
    }

    /// A replay step is a grant, so each asks here first: a lost device, and a serving authority that withdrew or
    /// closed, end the attempt ahead of the step.
    fn observe_ended(&mut self) {
        self.observe_loss_between_ticks();
        if matches!(
            self.authority_state(),
            serving::State::Withdrawn | serving::State::Closed
        ) {
            let _ = self.storage.readiness.apply(Event::Withdraw);
        }
    }

    fn replay_from(&mut self, feed: FeedContract, from: u64) -> Result<State, ReadinessError> {
        self.observe_ended();
        let rows = self.restored_rows();
        let matches = feed == self.storage.feed && from == 0;
        let began = self
            .storage
            .readiness
            .apply(Event::BeginReplay { matches, rows });
        if began.is_ok_and(|state| matches!(state, State::Replaying | State::Live)) {
            self.recovery.count(RecoveryPhase::Replay, (1, rows));
        }
        if began.is_ok() {
            self.authority_ready();
            self.observe_recovery();
        }
        began
    }

    /// The restored bindings replay accounts for: the warm bootstrap's.
    pub(super) fn restored_rows(&self) -> u64 {
        self.metadata.warm.as_ref().map_or(0, |warm| warm.rows())
    }

    /// `complete_replay` reports that replay reached the feed's tip under the subscription `begin_replay` began, which reaches `Live`.
    ///
    /// # Errors
    ///
    /// `complete_replay` checks for latched device loss and for an ended serving authority before applying `CompleteReplay`. Either yields `Ended(Withheld)` unless readiness is closed, in which case it yields `Ended(Closed)`.
    /// `NotReady` before replay began, `AlreadyLive` once live, `Ended` once withheld or closed.
    pub fn complete_replay(&mut self) -> Result<State, ReadinessError> {
        self.observe_ended();
        let completed = self.storage.readiness.apply(Event::CompleteReplay);
        if completed == Ok(State::Live) {
            self.authority_ready();
            self.recovery.count(RecoveryPhase::Replay, (1, 0));
            self.observe_recovery();
        }
        completed
    }
}

impl<P: Platform> Storage<P> {
    /// `feed_contract` is the feed whose subscription `begin_replay` matches.
    pub fn feed_contract(&self) -> FeedContract {
        self.feed
    }

    /// The caller holds no pool gate: the call waits for it.
    ///
    /// `withdraw` handles health loss or serving-authority withdrawal: one compare-and-swap moves the readiness to `Withheld`, then the call passes the pool gate once. The pass orders the reads of the word made under that gate, those of a fill reservation, a builder promise and each placement among them, and those alone: every pool-gate hold that read `Live` ended before `withdraw` returns, and every later one refuses. A shard gate's holds run outside that order: the shard hold of a placement completed in an earlier call reads the word under its shard gate, and a one-extent fill's shard hold leaves the word unread after its reservation's pool-gate read, so a shard hold that read `Live` before the compare-and-swap, and a one-extent fill past its pool-gate read, can complete, its place claim included, after `withdraw` returns. Granted leases keep their rights, no count changes and no in-flight fill is cancelled.
    /// `withdraw` returns the word's state after the gate pass, so a close that lands while the call waits reads `Closed`.
    ///
    /// Calling `withdraw` before the attach makes the volume start `Withheld`.
    pub fn withdraw(&self) -> State {
        let _ = self.readiness.apply(Event::Withdraw);
        if let Some(access) = self.live_pool().and_then(|pool| pool.lock()) {
            access.release();
        }
        self.readiness.state()
    }

    /// [`withdraw`](Self::withdraw) for a caller that must not wait: the compare-and-swap to `Withheld`, then one nonblocking attempt at the pool gate. `true` means the gate passed, a poisoned gate or an absent pool included, so every fill reservation that read `Live` under the gate completed; on `false` the caller retries.
    pub(crate) fn try_withdraw(&self) -> bool {
        let _ = self.readiness.apply(Event::Withdraw);
        match self.live_pool().map(|pool| pool.try_lock_quiet()) {
            Some(Ok(access)) => {
                access.release();
                true
            }
            Some(Err(super::super::gate::GateError::Contended)) => false,
            Some(Err(super::super::gate::GateError::Poisoned)) | None => true,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_pool_gate_held<R>(&self, during: impl FnOnce() -> R) -> R {
        let access = self
            .live_pool()
            .and_then(|pool| pool.try_lock_quiet().ok())
            .expect("an uncontended live pool gate");
        let result = during();
        access.release();
        result
    }
}
