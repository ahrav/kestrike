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

use crate::failover::records::{ShardRecord, VolumeId};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, Event, State};
use crate::net::ownership::Shard;
use crate::net::{Datagrams, Owner};
use crate::storage::store::{Client, Key, Read, Store, StoreError, WatermarkLog};
use crate::storage::{Basis, Disk, Platform, Session, Volume};

trait ShardRead {
    fn read_shard(&mut self, shard: Shard) -> Result<Read<ShardRecord>, StoreError>;
}

mod sealed {
    pub trait Sealed {}

    impl<'a, P: crate::storage::Platform, D: crate::storage::Disk, T: crate::net::Datagrams<'a>>
        Sealed for crate::net::Owner<'_, 'a, '_, P, D, T>
    {
    }

    impl<P: crate::storage::Platform, D: crate::storage::Disk> Sealed
        for crate::storage::Volume<'_, '_, P, D>
    {
    }
}

impl<S: Store, L: WatermarkLog> ShardRead for Client<S, L> {
    fn read_shard(&mut self, shard: Shard) -> Result<Read<ShardRecord>, StoreError> {
        self.read(Key::Shard(shard))
    }
}

/// [`Renewal`] uses [`Tenancy`] to step a tenure's serving authority.
pub trait Tenancy: sealed::Sealed {
    fn session(&self) -> &Session;
    fn basis(&self) -> Option<Basis>;
    fn state(&self) -> State;
    fn report_period(&self) -> u64;
    /// `last_sample` returns the authority's latest serving-clock sample.
    fn last_sample(&self) -> u64;
    /// `sample` returns a fresh serving-clock sample. [`Owner`] passes `now_us` to `serving_now`; [`Volume`] calls
    /// `serving_now()`.
    fn sample(&mut self, now_us: u64) -> u64;
    fn step(&mut self, event: Event, now_us: u64);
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
    fn last_sample(&self) -> u64 {
        self.serving_sample()
    }
    fn sample(&mut self, now_us: u64) -> u64 {
        self.serving_now(now_us)
    }
    fn step(&mut self, event: Event, now_us: u64) {
        self.authority_event(event, now_us);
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
    fn last_sample(&self) -> u64 {
        self.serving_sample()
    }
    fn sample(&mut self, _now_us: u64) -> u64 {
        self.serving_now()
    }
    fn step(&mut self, event: Event, _now_us: u64) {
        self.authority_event(event);
    }
}

/// `sent_at` records the serving-clock sample taken before the latest shard read. One handle serves one tenure: a
/// fresh handle holds no `sent_at`, which makes the first read due at once after the tenure crosses the boundary.
pub struct Renewal<'c> {
    client: &'c mut dyn ShardRead,
    volume: VolumeId,
    sent_at: Option<u64>,
}

impl<'c> Renewal<'c> {
    /// `volume` identifies the tenure's attached active volume.
    pub fn new<S: Store, L: WatermarkLog>(client: &'c mut Client<S, L>, volume: VolumeId) -> Self {
        Self {
            client,
            volume,
            sent_at: None,
        }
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
    pub fn read(&mut self, tenancy: &mut impl Tenancy, now_us: u64) -> Result<(), StoreError> {
        if tenancy.basis() != Some(Basis::Record) {
            return Ok(());
        }
        let sent_at = tenancy.sample(now_us);
        self.sent_at = Some(sent_at);
        let (shard, target) = (tenancy.session().shard(), tenancy.session().target());
        let read = self.client.read_shard(shard);
        let event = match &read {
            Ok(read) if names(read.value(), shard, target, self.volume) => {
                #[cfg(test)]
                let sent_at = plant::answered(tenancy, sent_at, now_us);
                Event::Refresh { at: sent_at }
            }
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
    /// read at once, and each later one once the latest serving sample reaches the last `sent_at` plus the bounds'
    /// Report period.
    pub(crate) fn due(&self, tenancy: &impl Tenancy) -> bool {
        tenancy.basis() == Some(Basis::Record)
            && matches!(tenancy.state(), State::Recovering | State::Serving)
            && self.sent_at.is_none_or(|sent_at| {
                tenancy.last_sample() >= sent_at.saturating_add(tenancy.report_period())
            })
    }
}

fn names(record: &ShardRecord, shard: Shard, target: Target, volume: VolumeId) -> bool {
    #[cfg(test)]
    if plant::NAMES_ANY.get() {
        return true;
    }
    record.shard == shard && Target::of(record) == target && record.active == volume
}

/// The record window's planted breaks: while `NAMES_ANY` is set every returned record counts as naming the tenure,
/// and while `AT_ANSWER` is set a naming read renews from a serving sample taken after its answer.
#[cfg(test)]
pub(crate) mod plant {
    use std::cell::Cell;

    use super::Tenancy;

    thread_local! {
        pub(crate) static NAMES_ANY: Cell<bool> = const { Cell::new(false) };
        pub(crate) static AT_ANSWER: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn answered(tenancy: &mut impl Tenancy, sent_at: u64, now_us: u64) -> u64 {
        if AT_ANSWER.get() {
            tenancy.sample(now_us)
        } else {
            sent_at
        }
    }
}
