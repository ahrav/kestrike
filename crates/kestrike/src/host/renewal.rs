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

use crate::failover::records::{LabelState, ShardRecord};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, Event, State};
use crate::net::ownership::Shard;
use crate::net::{Datagrams, Owner};
use crate::storage::store::{Client, Key, Naming, Read, Store, StoreError, WatermarkLog};
use crate::storage::{Basis, Disk, FormatId, Platform, Session, Volume};

trait ShardRead {
    fn read_shard(&mut self, shard: Shard, sent_at: u64) -> Result<Read<ShardRecord>, StoreError>;
    fn current(&mut self, shard: Shard) -> Result<Read<ShardRecord>, StoreError>;
    fn label(
        &mut self,
        read: &Read<ShardRecord>,
        label: (Target, FormatId),
        state: LabelState,
    ) -> Result<Read<ShardRecord>, StoreError>;
}

impl<S: Store, L: WatermarkLog> ShardRead for Client<S, L> {
    fn read_shard(&mut self, shard: Shard, sent_at: u64) -> Result<Read<ShardRecord>, StoreError> {
        self.read_sent(Key::Shard(shard), sent_at)
    }

    fn current(&mut self, shard: Shard) -> Result<Read<ShardRecord>, StoreError> {
        self.read(Key::Shard(shard))
    }

    fn label(
        &mut self,
        read: &Read<ShardRecord>,
        (target, id): (Target, FormatId),
        state: LabelState,
    ) -> Result<Read<ShardRecord>, StoreError> {
        match state {
            LabelState::Pending => self.label_pending(read, target, id),
            LabelState::Committed => self.label_commit(read, target, id),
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
    enrolled: Option<Read<ShardRecord>>,
    own: bool,
}

impl<'c> Renewal<'c> {
    /// A shard record must name the tenure session's active volume to renew the window.
    pub fn new<S: Store, L: WatermarkLog>(client: &'c mut Client<S, L>) -> Self {
        Self {
            client,
            sent_at: None,
            enrolled: None,
            own: false,
        }
    }

    pub(crate) fn enroll(&mut self, read: Option<Read<ShardRecord>>) {
        self.enrolled = read;
        self.own = false;
    }

    pub(crate) fn enrolled(&self) -> Option<&Read<ShardRecord>> {
        self.enrolled.as_ref()
    }

    /// `enrolled_own` uses `Read<ShardRecord>` equality to compare the enrolled read with the shard record this
    /// handle's client reads. When `enrolled` is `Some` and `own` is `false`, each call reads the shard through the
    /// client; `enrolled_own` caches a match until the next `enroll` call. `enrolled_own` returns `false` when
    /// `enrolled` is `None` or when the reads differ and `names` accepts the client record. When the reads differ and
    /// `names` rejects the client record, `enrolled_own` returns `true` and leaves `own` false. The next call with the
    /// same enrollment reads the shard again.
    ///
    /// # Errors
    ///
    /// A failed client read propagates, and the next call with the same enrollment reads again.
    pub(crate) fn enrolled_own(
        &mut self,
        names: impl FnOnce(&ShardRecord) -> bool,
    ) -> Result<bool, StoreError> {
        let Some(read) = self.enrolled.as_ref() else {
            return Ok(false);
        };
        if self.own {
            return Ok(true);
        }
        let current = self.client.current(read.value().shard)?;
        self.own = current == *read;
        Ok(self.own || !names(current.value()))
    }

    pub(crate) fn write_label(
        &mut self,
        target: Target,
        id: FormatId,
        state: LabelState,
    ) -> Result<(), StoreError> {
        let Some(read) = self.enrolled.as_ref() else {
            return Err(StoreError::Absent);
        };
        let written = self.client.label(read, (target, id), state)?;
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
    let session = volume.tenure();
    let (shard, target, active) = (session.shard(), session.target(), session.active());
    let record = ShardRecord {
        shard,
        generation: target.generation,
        owner: target.owner,
        attempts: target.attempts,
        active,
        ..crate::storage::store_tests::record()
    };
    let store = crate::storage::store::sim::Shared::new();
    let mut client = crate::storage::store_tests::client(&store);
    client.create_shard(record).expect("the naming record");
    crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
        reach: crate::failover::records::Reach::Instance,
        spare: None,
        standby: None,
        ..record
    });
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
