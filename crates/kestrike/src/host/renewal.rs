//! [`Renewal`] reads the shard record for a tenure whose fencing value states [`Basis::Record`] and steps the
//! owner's serving machine according to the read result.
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
use crate::storage::{Basis, Disk, Platform};

trait ShardRead {
    fn read_shard(&mut self, shard: Shard) -> Result<Read<ShardRecord>, StoreError>;
}

impl<S: Store, L: WatermarkLog> ShardRead for Client<S, L> {
    fn read_shard(&mut self, shard: Shard) -> Result<Read<ShardRecord>, StoreError> {
        self.read(Key::Shard(shard))
    }
}

/// A store client and the active volume of one tenure, with the serving-clock sample of the last read sent.
pub struct Renewal<'c> {
    client: &'c mut dyn ShardRead,
    volume: VolumeId,
    sent_at: Option<u64>,
}

impl<'c> Renewal<'c> {
    pub fn new<S: Store, L: WatermarkLog>(client: &'c mut Client<S, L>, volume: VolumeId) -> Self {
        Self {
            client,
            volume,
            sent_at: None,
        }
    }

    pub fn sent_at(&self) -> Option<u64> {
        self.sent_at
    }

    /// Each call reads the shard record once and applies the result to `owner`'s serving machine, observing the
    /// authority at `now_us`, the caller's turn clock. `sent_at` is the owner's serving sample
    /// ([`Owner::serving_sample`]) taken before the read.
    ///
    /// # Errors
    ///
    /// `read` returns the client error after applying the corresponding serving event: `StoreError::Unavailable`
    /// after `Event::ReadFailed`, `StoreError::Regression` after the withdrawal, and every other error after the
    /// window's close.
    pub fn read<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now_us: u64,
    ) -> Result<(), StoreError> {
        let sent_at = owner.serving_sample();
        self.sent_at = Some(sent_at);
        let (shard, target) = (owner.tenure().shard(), owner.tenure().target());
        let read = self.client.read_shard(shard);
        let event = match &read {
            Ok(read) if names(read.value(), shard, target, self.volume) => {
                #[cfg(test)]
                let sent_at = plant::answered(owner, sent_at, now_us);
                Event::Refresh { at: sent_at }
            }
            Ok(read) => {
                let record = read.value();
                match (record.generation, record.attempts) < (target.generation, target.attempts) {
                    true => Event::Withdraw(Cause::Regression),
                    false => Event::Withdraw(Cause::Flipped),
                }
            }
            Err(StoreError::Unavailable) => Event::ReadFailed { sent_at },
            Err(StoreError::Regression(_)) => Event::Withdraw(Cause::Regression),
            Err(_) => Event::Expire { now: sent_at },
        };
        owner.authority_event(event, now_us);
        read.map(drop)
    }

    /// Whether a bring-up turn reads before its poll: `owner`'s machine crossed on [`Basis::Record`], is in
    /// `Recovering` or `Serving`, and either this handle sent no read or the owner's serving sample reads at least
    /// the last `sent_at` plus the bounds' Report period.
    pub(crate) fn due<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> bool {
        owner.window_basis() == Some(Basis::Record)
            && matches!(owner.authority_state(), State::Recovering | State::Serving)
            && self.sent_at.is_none_or(|sent_at| {
                owner.serving_sample() >= sent_at.saturating_add(owner.report_period())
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

    use crate::failover::serving::Event;
    use crate::net::{Datagrams, Owner};
    use crate::storage::{Disk, Platform};

    thread_local! {
        pub(crate) static NAMES_ANY: Cell<bool> = const { Cell::new(false) };
        pub(crate) static AT_ANSWER: Cell<bool> = const { Cell::new(false) };
    }

    /// Renewal uses `sent_at` by default. With `AT_ANSWER` set, renewal uses the serving sample taken after
    /// `Event::Terminal { lineage: 0 }`.
    pub(super) fn answered<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        sent_at: u64,
        now_us: u64,
    ) -> u64 {
        if !AT_ANSWER.get() {
            return sent_at;
        }
        owner.authority_event(Event::Terminal { lineage: 0 }, now_us);
        owner.serving_sample()
    }
}
