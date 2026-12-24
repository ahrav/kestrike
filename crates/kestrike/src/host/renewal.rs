//! [`Renewal`] reads the shard record for a tenure whose fencing value states [`Basis::Record`] and steps the
//! tenure's serving machine according to the read result.
//!
//! RECORD-WINDOW: [`Renewal::read`] samples `sent_at` on the tenure's serving clock, then sends exactly one read of
//! the shard record. A record that names the tenure's generation, owner, attempt and active volume steps
//! `Event::Refresh` at `sent_at`, which opens or renews the window `[sent_at, sent_at + delta)`. Every other
//! returned record withdraws the machine by its `(generation, attempts)` pair against the tenure's: a lower pair
//! with `Cause::Regression` and an equal or higher pair with `Cause::Flipped`, both causes that withdraw alone. An
//! unavailable read steps `Event::ReadFailed` at `sent_at`, a client regression withdraws with
//! `Cause::Regression`, and every other read error closes the window at `sent_at`. Each answer steps the machine
//! at the `sent_at` of the read it answers, so a refresh answered at or after `sent_at + delta` sets an expiry at
//! or before the answer time.

use crate::failover::records::{LabelState, ShardRecord, VolumeId, VolumeRecord};
use crate::failover::serving::{Cause, Event, State};
use crate::net::ownership::Shard;
use crate::net::{Datagrams, Owner};
use crate::storage::store::{Client, Enrolled, Key, Naming, Read, Store, StoreError, WatermarkLog};
use crate::storage::{Basis, Disk, FormatId, Platform, Session, Volume};

trait ShardRead {
    fn read_shard(&mut self, shard: Shard, sent_at: u64) -> Result<Read<ShardRecord>, StoreError>;
    fn current(&mut self, shard: Shard) -> Result<Read<ShardRecord>, StoreError>;
    fn volume(&mut self, volume: VolumeId) -> Result<Read<VolumeRecord>, StoreError>;
    fn label(
        &mut self,
        enrolled: &Enrolled,
        label: (&Session, FormatId),
        state: LabelState,
    ) -> Result<Enrolled, StoreError>;
}

impl<S: Store, L: WatermarkLog> ShardRead for Client<S, L> {
    fn read_shard(&mut self, shard: Shard, sent_at: u64) -> Result<Read<ShardRecord>, StoreError> {
        self.read_sent(Key::Shard(shard), sent_at)
    }

    fn current(&mut self, shard: Shard) -> Result<Read<ShardRecord>, StoreError> {
        self.read(Key::Shard(shard))
    }

    fn volume(&mut self, volume: VolumeId) -> Result<Read<VolumeRecord>, StoreError> {
        self.read(Key::Volume(volume))
    }

    fn label(
        &mut self,
        enrolled: &Enrolled,
        (session, id): (&Session, FormatId),
        state: LabelState,
    ) -> Result<Enrolled, StoreError> {
        match state {
            LabelState::Pending => self.label_pending(enrolled, session, id),
            LabelState::Committed => self.label_commit(enrolled, session, id),
        }
    }
}

/// [`Renewal`] uses [`Tenancy`] to step a tenure's serving authority.
pub(crate) trait Tenancy {
    fn session(&self) -> &Session;
    fn basis(&self) -> Option<Basis>;
    fn state(&self) -> State;
    fn report_period(&self) -> u64;
    /// `sample` returns a fresh serving-clock sample. [`Owner`] passes `now_us` to `serving_now`; [`Volume`] calls
    /// `serving_now()`.
    fn sample(&mut self, now_us: u64) -> u64;
    fn step(&mut self, event: Event, now_us: u64);
    fn renew(&mut self, naming: Naming, now_us: u64);
}

pub(crate) trait Awaiting {
    fn await_records(&mut self, wait_us: u64);
    fn awaits(&self) -> bool;
    fn judge(&mut self, volume: Option<&VolumeRecord>, sent_at: u64, now_us: u64);
}

impl<'a, P: Platform, D: Disk, T: Datagrams<'a>> Awaiting for Owner<'_, 'a, '_, P, D, T> {
    fn await_records(&mut self, wait_us: u64) {
        self.await_holder_records(wait_us);
    }
    fn awaits(&self) -> bool {
        self.holder_awaited().is_some()
    }
    fn judge(&mut self, volume: Option<&VolumeRecord>, sent_at: u64, now_us: u64) {
        self.judge_holder(volume, sent_at, now_us);
    }
}

impl<'a, P: Platform, D: Disk, T: Datagrams<'a>> Tenancy for Owner<'_, 'a, '_, P, D, T> {
    fn session(&self) -> &Session {
        self.tenure()
    }
    fn basis(&self) -> Option<Basis> {
        self.window_basis()
    }
    fn state(&self) -> State {
        self.authority_state()
    }
    fn report_period(&self) -> u64 {
        Owner::report_period(self)
    }
    fn sample(&mut self, now_us: u64) -> u64 {
        self.serving_now(now_us)
    }
    fn step(&mut self, event: Event, now_us: u64) {
        self.authority_event(event, now_us);
    }
    fn renew(&mut self, naming: Naming, now_us: u64) {
        self.authority_renewal(naming, now_us);
    }
}

impl<P: Platform, D: Disk> Tenancy for Volume<'_, '_, P, D> {
    fn session(&self) -> &Session {
        self.tenure()
    }
    fn basis(&self) -> Option<Basis> {
        self.window_basis()
    }
    fn state(&self) -> State {
        self.authority_state()
    }
    fn report_period(&self) -> u64 {
        Volume::report_period(self)
    }
    fn sample(&mut self, _now_us: u64) -> u64 {
        self.serving_now()
    }
    fn step(&mut self, event: Event, _now_us: u64) {
        self.authority_event(event);
    }
    fn renew(&mut self, naming: Naming, _now_us: u64) {
        self.authority_renewal(naming);
    }
}

/// `sent_at` records the serving-clock sample taken before the latest shard read. One handle serves one tenure: a
/// fresh handle holds no `sent_at`, which makes the first read due at once after the tenure crosses the boundary.
/// `own` records a successful equality check of the enrolled read against the handle's client read, or a label
/// write through the handle.
pub struct Renewal<'c> {
    client: &'c mut dyn ShardRead,
    sent_at: Option<u64>,
    enrolled: Option<Enrolled>,
    own: bool,
    renews: bool,
    holder_wait: Option<u64>,
}

/// `Own` classifies the client's shard read relative to the handle's enrollment and the session's tenure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Own {
    /// The client's record equals the enrolled read.
    Matched,
    /// The client's record names a tenure other than the session's at a version other than the enrolled read's.
    Superseded,
    /// The client's record differs from the enrolled read and either names the session's tenure or carries the enrolled read's version, or the handle holds no enrolled read.
    Foreign,
}

impl<'c> Renewal<'c> {
    /// A shard record must name the tenure session's active volume to renew the window.
    pub fn new<S: Store, L: WatermarkLog>(client: &'c mut Client<S, L>) -> Self {
        Self {
            client,
            sent_at: None,
            enrolled: None,
            own: false,
            renews: true,
            holder_wait: None,
        }
    }

    pub fn judging<S: Store, L: WatermarkLog>(
        client: &'c mut Client<S, L>,
        store_deadline_us: u64,
    ) -> Self {
        Self {
            renews: false,
            holder_wait: Some(store_deadline_us),
            ..Self::new(client)
        }
    }

    pub(crate) fn renews(&self) -> bool {
        self.renews
    }

    pub(crate) fn await_holders(&self, owner: &mut impl Awaiting) {
        if let Some(wait_us) = self.holder_wait {
            owner.await_records(wait_us);
        }
    }

    pub(crate) fn judge_holder(&mut self, owner: &mut (impl Tenancy + Awaiting), now_us: u64) {
        if !owner.awaits() {
            return;
        }
        let sent_at = owner.sample(now_us);
        let read = self.client.volume(owner.session().active());
        owner.judge(read.as_ref().ok().map(Read::value), sent_at, now_us);
    }

    pub(crate) fn enroll(&mut self, enrollment: Option<super::recover::Enrollment>) {
        self.enrolled = enrollment.map(super::recover::Enrollment::into_enrolled);
        self.own = false;
    }

    pub(crate) fn enrolled(&self) -> Option<&Read<ShardRecord>> {
        self.enrolled.as_ref().map(Enrolled::read)
    }

    /// `enrolled_own` compares the enrolled and client reads using `Read<ShardRecord>` equality. With an enrolled
    /// read and `own == false`, each call reads the shard through the client. A match lets later calls reuse
    /// [`Own::Matched`] for the same enrollment.
    /// A client read that differs answers [`Own::Foreign`] when it names `session`'s tenure or carries the enrolled read's version, else [`Own::Superseded`]; the next call rechecks the shard.
    ///
    /// # Errors
    ///
    /// A failed client read propagates, and the next call with the same enrollment reads again.
    pub(crate) fn enrolled_own(&mut self, session: &Session) -> Result<Own, StoreError> {
        let Some(enrolled) = self.enrolled.as_ref() else {
            return Ok(Own::Foreign);
        };
        if self.own {
            return Ok(Own::Matched);
        }
        let read = enrolled.read();
        let current = self.client.current(read.value().shard)?;
        self.own = current == *read;
        Ok(if self.own {
            Own::Matched
        } else if current.names_tenure(session) || current.version() == read.version() {
            Own::Foreign
        } else {
            Own::Superseded
        })
    }

    pub(crate) fn enrolled_read(&mut self, session: &Session) -> Result<Own, StoreError> {
        self.own = false;
        self.enrolled_own(session)
    }

    pub(crate) fn write_label(
        &mut self,
        session: &Session,
        id: FormatId,
        state: LabelState,
    ) -> Result<(), StoreError> {
        let Some(enrolled) = self.enrolled.as_ref() else {
            return Err(StoreError::Absent);
        };
        let written = self.client.label(enrolled, (session, id), state)?;
        self.enrolled = Some(written);
        self.own = true;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn sent_at(&self) -> Option<u64> {
        self.sent_at
    }

    /// A naming answer renews the window from the pre-read serving-clock sample `sent_at`; `now_us` is the caller's
    /// turn time. `read` requires `tenancy.basis() == Some(Basis::Record)` to issue a shard read and step
    /// `tenancy`.
    /// `read` returns `Ok(())` for a naming answer even when `Volume::authority_renewal` detects a latched device loss and rejects the renewal.
    ///
    /// # Errors
    ///
    /// `read` returns the client error after applying the corresponding serving event: `StoreError::Unavailable`
    /// after `Event::ReadFailed`, `StoreError::Regression` after the withdrawal, and every other error after the
    /// window's close.
    pub(crate) fn read(
        &mut self,
        tenancy: &mut impl Tenancy,
        now_us: u64,
    ) -> Result<(), StoreError> {
        if tenancy.basis() != Some(Basis::Record) {
            return Ok(());
        }
        let sent_at = tenancy.sample(now_us);
        self.sent_at = Some(sent_at);
        let read = self.client.read_shard(tenancy.session().shard(), sent_at);
        #[cfg(test)]
        let read = plant::answered(tenancy, read, now_us);
        let naming = read
            .as_ref()
            .ok()
            .and_then(|read| read.naming(tenancy.session()));
        if let Some(naming) = naming {
            tenancy.renew(naming, now_us);
            return Ok(());
        }
        let target = tenancy.session().target();
        let event = match &read {
            Ok(read) => {
                let record = read.value();
                if (record.generation, record.attempts) < (target.generation, target.attempts) {
                    Event::Withdraw(Cause::Regression)
                } else {
                    Event::Withdraw(Cause::Flipped)
                }
            }
            Err(StoreError::Unavailable) => Event::ReadFailed { sent_at },
            Err(StoreError::Regression(_)) => Event::Withdraw(Cause::Regression),
            Err(_) => Event::Expire { now: sent_at },
        };
        tenancy.step(event, now_us);
        read.map(drop)
    }

    /// A read is due for a machine that crossed on [`Basis::Record`] and is in `Recovering` or `Serving`: the first
    /// read at once, and each later one once a fresh serving sample reaches the last `sent_at` plus the bounds'
    /// Report period.
    pub(crate) fn due(&self, tenancy: &mut impl Tenancy, now_us: u64) -> bool {
        tenancy.basis() == Some(Basis::Record)
            && matches!(tenancy.state(), State::Recovering | State::Serving)
            && self.sent_at.is_none_or(|sent_at| {
                sent_at
                    .checked_add(tenancy.report_period())
                    .is_some_and(|due| tenancy.sample(now_us) >= due)
            })
    }
}

#[cfg(test)]
pub(crate) fn read_naming<P: Platform, D: Disk>(volume: &mut Volume<'_, '_, P, D>) {
    let store = crate::storage::store_tests::naming_store(volume.tenure());
    let mut client = crate::storage::store_tests::client(&store);
    Renewal::new(&mut client)
        .read(volume, 0)
        .expect("a naming read");
}

#[cfg(test)]
pub(crate) mod plant {
    use std::cell::Cell;

    use super::Tenancy;
    use crate::failover::records::ShardRecord;
    use crate::storage::store::{Read, StoreError};

    thread_local! {
        pub(crate) static AT_ANSWER: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn answered(
        tenancy: &mut impl Tenancy,
        mut read: Result<Read<ShardRecord>, StoreError>,
        now_us: u64,
    ) -> Result<Read<ShardRecord>, StoreError> {
        if AT_ANSWER.get()
            && let Ok(read) = &mut read
        {
            crate::storage::store::plant::restamp(read, tenancy.sample(now_us));
        }
        read
    }
}
