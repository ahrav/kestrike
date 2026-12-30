//! When a bring-up stops before `Live`, [`decide`] evaluates the load's [`Account`]. On [`Verdict::Drop`],
//! [`fall_back`] calls [`Client::drop_checkpoint`] at most once, with the refused checkpoint its caller hands it,
//! and calls no writer for a caller that hands none. Ahead of that call it keeps the load's refusal, its cause
//! and its own tenure through its caller's writer of the record of a cleared checkpoint ([`KeepDrop`]). It
//! sends the clear only behind a record that it made and that the writer answered `Ok` for: where the writer
//! fails, and where the load gives no record, it sends no clear and holds ([`Held::Record`]). A clear whose
//! record is not kept would lose its reason for the next owner process, and an earlier record could stand in
//! for it.

use super::exit::Exit;
use super::gate::HostGate;
use super::serve::{Custody, Unbrought, named_read, take_named};
use crate::bind::DropRecord;
use crate::failover::records::{Label, LabelState, NamedCheckpoint, Reach, ShardRecord};
use crate::failover::report::{FellBack, RecoveryStatus};
use crate::failover::retire::Stale;
use crate::failover::serving::State;
use crate::net::{Datagrams, Owner};
use crate::storage::checkpoint::suffix_spent;
use crate::storage::store::{Client, Read, Store, StoreError, WatermarkLog};
use crate::storage::{Disk, FormatId, LoadCause, MetadataOutcome, Platform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Account {
    pub outcome: MetadataOutcome,
    pub cause: Option<LoadCause>,
    pub unread_units: u32,
    pub failed_read: bool,
    pub unread_blocks: u64,
    pub authority: State,
    pub identity: bool,
    pub covered: bool,
    pub cold_root: bool,
    pub spent: bool,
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
    Spent,
    /// No record of the clear was kept, so no clear was sent: the writer answered an error, or there was no
    /// record to keep, since the owner reports no refusal of its load or no cause the fallback drops behind.
    /// [`decide`] returns no such hold: it is the fallback's own, behind a verdict of drop.
    Record,
}

/// The writer a fallback keeps the record of its clear through, ahead of the clear.
pub type KeepDrop<'k> = &'k mut dyn FnMut(&DropRecord) -> std::io::Result<()>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Drop,
    Hold(Held),
}

pub fn decide(account: &Account) -> Verdict {
    let caused = account.cause.is_some_and(LoadCause::droppable);
    #[cfg(test)]
    let caused = caused || planted() == Some(Plant::ReadsVariant);
    let unread = account.unread_units != 0 || account.failed_read || account.unread_blocks != 0;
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
        (account.spent, Held::Spent),
    ];
    match held.iter().find(|(failed, _)| *failed) {
        Some((_, held)) => Verdict::Hold(*held),
        None => Verdict::Drop,
    }
}

/// `Decided::verdict` returns the verdict to every holder. Only code in this module or its descendants can assign
/// directly to the `verdict` field:
///
/// ```compile_fail,E0616
/// use kestrike::host::fallback::{Decided, Verdict};
/// fn assign(decided: &mut Decided) {
///     decided.verdict = Verdict::Drop;
/// }
/// ```
///
/// ```
/// use kestrike::host::fallback::{Decided, Verdict};
/// fn read(decided: &Decided) -> Verdict {
///     decided.verdict()
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decided {
    verdict: Verdict,
    read: Read<ShardRecord>,
}

impl Decided {
    pub fn verdict(&self) -> Verdict {
        self.verdict
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fallback {
    Dropped(Box<Read<ShardRecord>>),
    Held(Held),
    Kept,
    Refused(StoreError),
}

impl Fallback {
    fn uncommitted(&self) -> bool {
        match self {
            Self::Held(_) | Self::Kept => true,
            Self::Dropped(_) => false,
            Self::Refused(error) => !error.may_commit(),
        }
    }
}

pub fn identity(record: &ShardRecord, format: Option<FormatId>) -> bool {
    match (record.reach, record.label) {
        (Reach::Shared, _) => true,
        (_, Some(Label { state, id })) => state == LabelState::Committed && format == Some(id),
        (_, None) => false,
    }
}

/// `fall_back` takes the shard read stored in `unbrought`, so a second call on the same `unbrought` finds none.
/// It uses the verdict stored in [`Unbrought::verdict`] and calls no [`decide`]. A [`Verdict::Drop`] issues at most
/// one [`Client::drop_checkpoint`] call conditioned on that read's version. That call requires an owner in custody,
/// [`Exit::Held`] at the owner's tenure, and a stored read that names a checkpoint under the owner's shard, active
/// volume and `(g, owner, E)`; every other input, and an `unbrought` with no verdict, returns [`Fallback::Kept`]. A
/// drop whose `Client::drop_checkpoint` call returns `Ok` or `Err(StoreError::Log)` records the refusal, the cause
/// and the owner's tenure in `recovery` with [`RecoveryStatus::fell_back`] when the owner reports a load's refusal and
/// its cause. Both results follow a clear that the store acknowledged and the client adopted in memory, and
/// `Err(StoreError::Log)` reports that the client's log write failed after that adoption.
///
/// `keep_drop` is the caller's writer of the record of a cleared checkpoint. A drop that would be issued for a
/// caller's checkpoint calls it once, behind every guard of the drop and directly ahead of
/// `Client::drop_checkpoint`, with the same refusal, cause and tenure ([`DropRecord`]). The clear is sent only
/// behind its `Ok`, so a clear whose answer is unknown, or whose attempt unwinds behind the write, is one the
/// record states, where the status in memory notes nothing. Where the writer answers an error the fallback
/// makes no store request and returns [`Fallback::Held`] with [`Held::Record`]; the record keeps the
/// checkpoint it names, and the held final status goes out as behind every hold. The same holds where no
/// record can be made, with no call of the writer: the owner reports no refusal of its load, no cause, or a
/// cause the fallback does not drop behind. [`decide`] gives no verdict of drop beside such a load, so that
/// end guards the clear against a verdict that another rule gave.
///
/// `refused` is the caller's value: the checkpoint the bring-up's load was given, from a source other than the
/// stored read, and `None` for a load that was given none. The drop clears that checkpoint alone. Where `refused`
/// is `None`, a drop that would be issued calls no writer and returns [`Fallback::Refused`] with
/// [`Stale::Target`]. Where the stored read names another checkpoint than `refused`, the writer refuses the drop
/// ahead of its write, with [`Stale::Target`] on a client it admits. Neither refusal makes a store request, and
/// the record keeps the checkpoint it names.
pub fn fall_back<'a, P, D, T, S, L>(
    gate: &HostGate,
    unbrought: &mut Unbrought<'_, 'a, '_, P, D, T>,
    client: &mut Client<S, L>,
    refused: Option<NamedCheckpoint>,
    (recovery, keep_drop): (&mut RecoveryStatus, KeepDrop<'_>),
) -> Fallback
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
    S: Store,
    L: WatermarkLog,
{
    let (decided, withheld) = unbrought.attempt();
    let fallen = match &mut unbrought.custody {
        Custody::Owner(owner) => {
            let clearing = (client, recovery, keep_drop);
            fall_back_owner(gate, owner, &unbrought.exit, decided, refused, clearing)
        }
        Custody::Driver { .. } | Custody::Volume { .. } => Fallback::Kept,
    };
    if fallen.uncommitted() && withheld.is_some() {
        unbrought.unpublished = withheld;
    }
    fallen
}

/// `verdict` returns `Some(Decided)` exactly when custody holds an owner, the exit is [`Exit::Held`] with `recovery`
/// equal to `owner.tenure().target()`, and the owner's stored read names that tenure and contains a checkpoint.
pub(crate) fn verdict<'a, P, D, T>(
    unbrought: &mut Unbrought<'_, 'a, '_, P, D, T>,
) -> Option<Decided>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    let Custody::Owner(owner) = &mut unbrought.custody else {
        return None;
    };
    let (account, read) = accounted(owner, &unbrought.exit)?;
    #[cfg(test)]
    let account = match planted() {
        Some(Plant::CauseOfStatus) if unbrought.unpublished.is_some() => Account {
            cause: (unbrought.unpublished.as_ref())
                .and_then(|status| status.entry)
                .and_then(|entry| entry.load_cause),
            ..account
        },
        _ => account,
    };
    Some(Decided {
        verdict: judged(owner, &account),
        read,
    })
}

fn judged<'a, P, D, T>(owner: &mut Owner<'_, 'a, '_, P, D, T>, account: &Account) -> Verdict
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    match decide(account) {
        Verdict::Drop if owner.observe_loss() => Verdict::Hold(Held::Root),
        Verdict::Drop if owner.poisoned() => Verdict::Hold(Held::Authority),
        verdict => verdict,
    }
}

#[cfg(test)]
pub(crate) fn decided<'a, P, D, T>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    exit: &Exit,
) -> Option<Decided>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    let (account, read) = accounted(owner, exit)?;
    Some(Decided {
        verdict: judged(owner, &account),
        read,
    })
}

fn accounted<'a, P, D, T>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    exit: &Exit,
) -> Option<(Account, Read<ShardRecord>)>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    let read = named_read(owner)?;
    let session = owner.tenure();
    let record = read.value();
    let named = record.checkpoint.is_some() && read.names_tenure(session);
    if *exit
        != (Exit::Held {
            recovery: session.target(),
        })
        || !named
    {
        return None;
    }
    Some((account_of(owner, record), read.clone()))
}

fn account_of<'a, P, D, T>(owner: &Owner<'_, 'a, '_, P, D, T>, record: &ShardRecord) -> Account
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    let warm = owner.recovery_report().warm;
    Account {
        outcome: owner.volume_metadata_outcome(),
        cause: warm.cause,
        unread_units: warm.unread_units,
        failed_read: warm.failed_reads.any,
        unread_blocks: warm.suffix_missed,
        authority: owner.authority_state(),
        identity: identity(record, owner.volume_format_id()),
        covered: owner.covered(),
        cold_root: warm.cold_root,
        spent: suffix_spent(record, owner.tenure().get()),
    }
}

pub(crate) fn fall_back_owner<'a, P, D, T, S, L>(
    _gate: &HostGate,
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    exit: &Exit,
    decided: Option<Decided>,
    refused: Option<NamedCheckpoint>,
    (client, recovery, keep_drop): (&mut Client<S, L>, &mut RecoveryStatus, KeepDrop<'_>),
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
    if record.checkpoint.is_none() || !read.names_tenure(session) {
        return Fallback::Kept;
    }
    let verdict = (decided.filter(|decided| decided.read == *read)).map(|decided| decided.verdict);
    #[cfg(test)]
    let reread = (planted() == Some(Plant::FreshRead))
        .then(|| client.read::<ShardRecord>(crate::storage::store::Key::Shard(record.shard)))
        .and_then(Result::ok);
    #[cfg(test)]
    let read = reread.as_ref().unwrap_or(read);
    #[cfg(test)]
    let verdict = match planted() {
        Some(Plant::DecidesAgain) => Some(decide(&account_of(owner, record))),
        _ => verdict,
    };
    let withdrawn = matches!(owner.authority_state(), State::Withdrawn | State::Closed);
    match verdict {
        None => Fallback::Kept,
        Some(Verdict::Hold(held)) => Fallback::Held(held),
        Some(Verdict::Drop) if withdrawn => Fallback::Held(Held::Authority),
        Some(Verdict::Drop) if owner.closing() => Fallback::Held(Held::Authority),
        Some(Verdict::Drop) if !owner.covered() => Fallback::Held(Held::Coverage),
        Some(Verdict::Drop) if owner.observe_loss() => Fallback::Held(Held::Root),
        Some(Verdict::Drop) if owner.poisoned() => Fallback::Held(Held::Authority),
        Some(Verdict::Drop) => {
            // The caller's checkpoint and none read from `read`: the drop's writer refuses, ahead of its write,
            // a read that names another one, and a load that was given none refused none.
            let Some(refused) = refused else {
                return Fallback::Refused(StoreError::Stale(Stale::Target));
            };
            // A verdict of drop stands behind a refusal and a cause the fallback drops behind; a planted
            // verdict alone (`Plant::ReadsVariant`) stands beside neither, and makes no record.
            let refusal = owner.refused_load().and_then(|load| load.refusal);
            let cause = owner.recovery_report().warm.cause;
            let fell_back = (refusal.zip(cause))
                .filter(|(_, cause)| cause.droppable())
                .map(|(refusal, cause)| FellBack { refusal, cause });
            // The record is kept ahead of the clear, so a clear whose answer is lost or whose attempt unwinds
            // is one the next owner process reports. No clear is sent without a kept record, neither where
            // the writer fails nor where there is no record to keep: the clear would lose its reason, and an
            // earlier record could stand in for it.
            let record = fell_back.map(|fell_back| DropRecord {
                fell_back,
                tenure: target,
            });
            let kept = record.is_some_and(|record| keep_drop(&record).is_ok());
            if !kept {
                return Fallback::Held(Held::Record);
            }
            let dropped = client.drop_checkpoint(read, owner.tenure(), refused);
            // `StoreError::Log` follows the store's acknowledged commit of the clear: the client's log write failed.
            if matches!(dropped, Ok(_) | Err(StoreError::Log)) {
                let refusal = owner.refused_load().and_then(|load| load.refusal);
                let cause = owner.recovery_report().warm.cause;
                if let Some((refusal, cause)) = refusal.zip(cause) {
                    recovery.fell_back(refusal, cause, target);
                }
            }
            match dropped {
                Ok(dropped) => Fallback::Dropped(Box::new(dropped)),
                Err(error) => Fallback::Refused(error),
            }
        }
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    ReadsVariant,
    IgnoresUnread,
    RootIsWarmGate,
    FreshRead,
    CauseOfStatus,
    DecidesAgain,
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
#[path = "fallback_handover_tests.rs"]
mod handover_tests;
#[cfg(test)]
#[path = "fallback_reach_tests.rs"]
pub(crate) mod reach_tests;
#[cfg(test)]
#[path = "fallback_tests.rs"]
pub(crate) mod tests;
