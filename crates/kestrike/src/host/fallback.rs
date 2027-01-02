//! When a bring-up stops before `Live`, [`decide`] evaluates the load's [`Account`]. On [`Verdict::Drop`],
//! [`fall_back`] calls [`Client::drop_checkpoint`] at most once, with the refused checkpoint its caller hands it,
//! and calls no writer for a caller that hands none.
//!
//! HELD-WARM-PARK: [`fall_back`] bounds the warm bring-ups that end short of `Live` over one checkpoint. Such an
//! end, [`Exit::Held`] at the tenure or a turn that unwound, ends its process, and each rerun spends one epoch
//! and one fence of every coverage page before it loads the same checkpoint. Where the fallback asked the store
//! for no drop (`Fallback::unasked`: a hold, a kept end, or a drop its writer refused ahead of the request) and
//! the shard read the tenure named counts
//! [`HELD_WARM_ENDS`] attempts or more past its manifest (`ShardRecord::attempts_past_manifest`), [`fall_back`]
//! replaces the exit with [`Refusal::WarmLoad`] at the tenure, an exit that parks: the process releases its
//! custody, issues role reads alone and leaves as [`Exit::parks`] states, at a changed role, at a role read
//! that fails on a withdrawn client or unwinds, or at a stop request, and the process that follows it runs a
//! whole next start. A read of a retired role keeps the park (`serve::wait`). The park behind a turn that unwound
//! reads no role and ends at its stop request alone (UNPROVEN-PARK-READS-NOTHING in `incarnation`). A stop request
//! that ended the
//! bring-up itself stands at the park's first reading of it,
//! so that park ends stopped ahead of every role read. One count judges every
//! such end that returns its owner in custody: the decision reads the shard record and no field of the load's
//! account, and it adds no field and
//! no store write. Every other drop leaves the exit as the bring-up returned it, and so does an end under the
//! count: a drop that committed cleared the checkpoint, and behind one of unknown outcome, one the store refused
//! and one that was never sent the next start reads the record again and tries its own. A refusal of the store
//! shows that this write did not commit, and nothing of the checkpoint the record names behind it.
//!
//! The bound covers none of these: a process that dies inside its load returns no exit to judge, and its next
//! start counts that bump; an owner that serves and then dies at every start raises the same figure, where those
//! tenures leave no session of their own in the manifest, and parks
//! nowhere, since the count is judged at an end short of `Live` alone; a cold start, whose record names no
//! checkpoint, holds at every start with no bound; a start-up that holds or unwinds ahead of an owner returns a
//! driver or a volume in custody, which the count does not judge; an unwinding of the fallback or of the custody's
//! release ends the incarnation [`Rerun::Unwound`], also where the count had parked it; a caller's stop that fails
//! ahead of the park leaves an exit
//! that parks beside no park; tenures that served and left neither a checkpoint nor a suffix of their own session
//! raise the
//! figure, so the first warm end behind them can park with fewer than [`HELD_WARM_ENDS`] such ends in a row;
//! a record whose manifest names a session ahead of its `E`, which no writer leaves, counts from the newest
//! session it bounds or from its generation's start, so its park can come sooner and never later;
//! and a start that ends on a fault, a refused setup step among them, is no hold: it ends its process, the
//! supervisor reruns it, and its bump raises the figure all the same.

use super::exit::{Exit, Refusal, Rerun};
use super::gate::HostGate;
use super::serve::{Custody, Unbrought, named_read, take_named};
use crate::failover::records::{Label, LabelState, NamedCheckpoint, Reach, ShardRecord};
use crate::failover::report::RecoveryStatus;
use crate::failover::retire::{Stale, Target};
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Drop,
    Hold(Held),
}

/// The bound of HELD-WARM-PARK: a warm bring-up that ended short of `Live` with its checkpoint still named parks
/// where its shard record counts this many attempts or more past its manifest.
///
/// The figure is a ceiling on the held warm ends in a row: every committed bump and takeover write since the
/// manifest's newest tenure adds one, and a session ahead of `E` counts for no tenure
/// (`ShardRecord::attempts_past_manifest`). A history in which every start served and left its own session in the
/// checkpoint or in a suffix, whatever that suffix certifies, reaches 2, a
/// transfer's write and the target's bump, so the bound leaves the first four held warm ends of a plain restart
/// to the supervisor's reruns. Under the supervisor core's terms, `supervise::BACKOFF_US` doubling to
/// `supervise::BACKOFF_CAP_US`, the reruns behind a supervision's first four ends wait 1, 2, 4 and 8 s where each
/// of those starts ended inside the restart grace of its start: 15 s of
/// backoff beside four whole
/// starts, with the park behind the backoff's cap; behind later ends each waits 8 s. Behind a start that ran
/// longer than the restart grace the core starts the ladder anew, at 1 s, so the backoff beside the four starts
/// lies between 4 s and 15 s. A change of those terms
/// changes the span and leaves the
/// bound. The span is what a cause that passes has to clear in: a read the device failed, a recovery clock its
/// provider has not yet synchronised, a helper thread the host could not start. The bound rests on no figure
/// for how long any of them lasts: a cause that outlasts the span
/// parks the owner, and the park then ends as [`Exit::parks`] states: at the named standby's takeover or, where
/// the record names no standby, at an operator's stop of the process or at a role read that fails on a withdrawn
/// client or unwinds.
/// A refusal of the volume's own budget for the load's memory
/// repeats at every start of one build, configuration and checkpoint, so no span lets it pass.
pub const HELD_WARM_ENDS: u32 = 5;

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

    /// Whether the fallback asked the store for no drop: it held or kept the checkpoint, or the drop's writer
    /// refused it as [`Stale::Target`] ahead of its request.
    fn unasked(&self) -> bool {
        let stale = StoreError::Stale(Stale::Target);
        matches!(self, Self::Held(_) | Self::Kept) || *self == Self::Refused(stale)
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
/// `refused` is the caller's value: the checkpoint the bring-up's load was given, from a source other than the
/// stored read, and `None` for a load that was given none. The drop clears that checkpoint alone. Where `refused`
/// is `None`, a drop that would be issued calls no writer and returns [`Fallback::Refused`] with
/// [`Stale::Target`]. Where the stored read names another checkpoint than `refused`, the writer refuses the drop
/// ahead of its write, with [`Stale::Target`] on a client it admits. Neither refusal makes a store request, and
/// the record keeps the checkpoint it names.
///
/// Where the attempt asked the store for no drop (`Fallback::unasked`) and the owner's stored read counts the bound
/// of held warm ends (`counted`), `fall_back` replaces [`Unbrought::exit`] with [`Refusal::WarmLoad`] at the
/// owner's tenure (HELD-WARM-PARK). Every other call leaves the exit as it stood.
pub fn fall_back<'a, P, D, T, S, L>(
    gate: &HostGate,
    unbrought: &mut Unbrought<'_, 'a, '_, P, D, T>,
    client: &mut Client<S, L>,
    refused: Option<NamedCheckpoint>,
    recovery: &mut RecoveryStatus,
) -> Fallback
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
    S: Store,
    L: WatermarkLog,
{
    let (decided, withheld) = unbrought.attempt();
    let (fallen, counted) = match &mut unbrought.custody {
        Custody::Owner(owner) => {
            // The count is read ahead of the attempt, which takes the stored read.
            let counted = counted(owner, &unbrought.exit);
            let clearing = (client, recovery);
            let fallen = fall_back_owner(gate, owner, &unbrought.exit, decided, refused, clearing);
            (fallen, counted)
        }
        Custody::Driver { .. } | Custody::Volume { .. } => (Fallback::Kept, None),
    };
    if fallen.uncommitted() && withheld.is_some() {
        unbrought.unpublished = withheld;
    }
    #[cfg(test)]
    let counted = counted.filter(|_| planted() != Some(Plant::JudgesNoCount));
    if let Some(target) = counted.filter(|_| fallen.unasked()) {
        unbrought.exit = Exit::Refused(Refusal::WarmLoad(target));
    }
    fallen
}

/// The tenure whose warm bring-up HELD-WARM-PARK parks: `Some` exactly when the owner's stored read names a
/// checkpoint under the owner's shard, active volume and `(g, owner, E)`, `exit` is [`Exit::Held`] at that tenure
/// or [`Rerun::Unwound`], and the read's record counts [`HELD_WARM_ENDS`] attempts or more past its manifest. The
/// stored read is the one the tenure's sequence made behind its own bump or takeover write, so the figure is
/// judged at the tenure and never ahead of its bump.
fn counted<'a, P, D, T>(owner: &mut Owner<'_, 'a, '_, P, D, T>, exit: &Exit) -> Option<Target>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    let read = named_read(owner)?;
    let (session, record) = (owner.tenure(), read.value());
    let target = session.target();
    let short =
        matches!(exit, Exit::Rerun(Rerun::Unwound)) || *exit == (Exit::Held { recovery: target });
    let named = record.checkpoint.is_some() && read.names_tenure(session);
    let bound = HELD_WARM_ENDS;
    #[cfg(test)]
    let bound = bound - u32::from(planted() == Some(Plant::ParksOneEarly));
    (short && named && record.attempts_past_manifest() >= bound).then_some(target)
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
    (client, recovery): (&mut Client<S, L>, &mut RecoveryStatus),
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
            let dropped = refused
                .ok_or(StoreError::Stale(Stale::Target))
                .and_then(|refused| client.drop_checkpoint(read, owner.tenure(), refused));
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
    /// The fallback judges no count: every warm end short of `Live` ends its process.
    JudgesNoCount,
    /// The fallback parks one attempt under the bound.
    ParksOneEarly,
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
