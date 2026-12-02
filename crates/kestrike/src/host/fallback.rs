//! When a bring-up stops before `Live`, [`decide`] evaluates the load's [`Account`]. On [`Verdict::Drop`],
//! [`fall_back`] calls [`Client::drop_checkpoint`].

use super::exit::Exit;
use super::gate::HostGate;
use super::serve::{Custody, Unbrought, take_named};
use crate::failover::records::{Label, LabelState, Reach, ShardRecord};
use crate::failover::retire::Target;
use crate::failover::serving::State;
use crate::net::{Datagrams, Owner};
use crate::storage::store::{Client, Read, Store, StoreError, WatermarkLog};
use crate::storage::{Disk, FormatId, LoadCause, MetadataOutcome, Platform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Account {
    pub outcome: MetadataOutcome,
    pub cause: Option<LoadCause>,
    pub unread_units: u32,
    pub unread_blocks: u64,
    pub authority: State,
    pub identity: bool,
    pub covered: bool,
    pub cold_root: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Outcome,
    Cause,
    Unread,
    Authority,
    Identity,
    Coverage,
    Root,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Drop,
    Hold(Held),
}

pub fn decide(account: &Account) -> Verdict {
    let caused = matches!(account.cause, Some(LoadCause::Saved | LoadCause::Limit));
    #[cfg(test)]
    let caused = caused || planted() == Some(Plant::ReadsVariant);
    let unread = account.unread_units != 0 || account.unread_blocks != 0;
    #[cfg(test)]
    let unread = unread && planted() != Some(Plant::IgnoresUnread);
    let root = account.cold_root;
    #[cfg(test)]
    let root = root || planted() == Some(Plant::RootIsWarmGate);
    let held = [
        (
            !matches!(account.outcome, MetadataOutcome::Unloadable(_)),
            Held::Outcome,
        ),
        (!caused, Held::Cause),
        (unread, Held::Unread),
        (
            matches!(account.authority, State::Withdrawn | State::Closed),
            Held::Authority,
        ),
        (!account.identity, Held::Identity),
        (!account.covered, Held::Coverage),
        (!root, Held::Root),
    ];
    match held.iter().find(|(failed, _)| *failed) {
        Some((_, held)) => Verdict::Hold(*held),
        None => Verdict::Drop,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fallback {
    Dropped(Box<Read<ShardRecord>>),
    Held(Held),
    Kept,
    Refused(StoreError),
}

pub fn identity(record: &ShardRecord, format: Option<FormatId>) -> bool {
    match (record.reach, record.label) {
        (Reach::Shared, _) => true,
        (_, Some(Label { state, id })) => state == LabelState::Committed && format == Some(id),
        (_, None) => false,
    }
}

/// `fall_back` takes the shard read stored in `unbrought`, so a second call on the same `unbrought` finds none.
/// A [`Verdict::Drop`] from [`decide`] issues one [`Client::drop_checkpoint`] call conditioned on that read's
/// version. That call requires an owner in custody, [`Exit::Held`] at the owner's tenure, and a stored read that
/// names a checkpoint under the owner's shard, active volume and `(g, owner, E)`; every other input returns
/// [`Fallback::Kept`].
pub fn fall_back<'a, P, D, T, S, L>(
    gate: &HostGate,
    unbrought: &mut Unbrought<'_, 'a, '_, P, D, T>,
    client: &mut Client<S, L>,
) -> Fallback
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
    S: Store,
    L: WatermarkLog,
{
    let Custody::Owner(owner) = &mut unbrought.custody else {
        return Fallback::Kept;
    };
    fall_back_owner(gate, owner, &unbrought.exit, client)
}

pub(crate) fn fall_back_owner<'a, P, D, T, S, L>(
    _gate: &HostGate,
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    exit: &Exit,
    client: &mut Client<S, L>,
) -> Fallback
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
    S: Store,
    L: WatermarkLog,
{
    let read = take_named(owner);
    let session = owner.tenure();
    let target = session.target();
    if *exit != (Exit::Held { recovery: target }) {
        return Fallback::Kept;
    }
    let Some(read) = read.as_ref() else {
        return Fallback::Kept;
    };
    let record = read.value();
    let own = record.shard == session.shard() && record.active == session.active();
    let named = match record.checkpoint {
        Some(named) if own && Target::of(record) == target => named,
        _ => return Fallback::Kept,
    };
    let warm = owner.recovery_report().warm;
    let account = Account {
        outcome: owner.volume_metadata_outcome(),
        cause: warm.cause,
        unread_units: warm.unread_units,
        unread_blocks: warm.suffix_missed,
        authority: owner.authority_state(),
        identity: identity(record, owner.volume_format_id()),
        covered: owner.covered(),
        cold_root: warm.cold_root,
    };
    #[cfg(test)]
    let reread = (planted() == Some(Plant::FreshRead))
        .then(|| client.read::<ShardRecord>(crate::storage::store::Key::Shard(record.shard)))
        .and_then(Result::ok);
    #[cfg(test)]
    let read = reread.as_ref().unwrap_or(read);
    match decide(&account) {
        Verdict::Hold(held) => Fallback::Held(held),
        Verdict::Drop => match client.drop_checkpoint(read, target, named) {
            Ok(dropped) => Fallback::Dropped(Box::new(dropped)),
            Err(error) => Fallback::Refused(error),
        },
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    ReadsVariant,
    IgnoresUnread,
    RootIsWarmGate,
    FreshRead,
}

#[cfg(test)]
thread_local! {
    pub(crate) static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn planted() -> Option<Plant> {
    PLANT.with(std::cell::Cell::get)
}

#[cfg(test)]
#[path = "fallback_reach_tests.rs"]
pub(crate) mod reach_tests;
#[cfg(test)]
#[path = "fallback_tests.rs"]
pub(crate) mod tests;
