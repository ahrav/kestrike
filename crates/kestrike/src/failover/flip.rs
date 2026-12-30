//! Computes the shard record each tenure writer writes, and the state a volume has under the shard record.
//!
//! [`flipped`] maps `(g, V_g, owner, E)` to `(g + 1, V_s, spare host, 0)`, clears the spare and the standby, and sets
//! `ck := none` with no cut and no ancestry, since the suffixes they name are of the displaced volume's journal.
//! The store client writes this computed record by an exact-version compare-and-swap on the read value, which
//! commits at most one flip of a generation (`OneActiveVolumePerShard`). The next generation starts its attempt counter at zero, so an activated
//! epoch value recurs across generations while every session `(g, a)` is distinct: no two attempts activate one
//! `(g, n)` (`NoEpochReuse` over store-derived sessions).
//!
//! [`bumped`] and [`taken_over`] keep `g` and raise `E` by one, the bump keeping the owner and the standby and the
//! takeover naming the standby owner and clearing the standby; [`bound`] is a single-reach bump that also records
//! the binding; [`designated`] names a standby and keeps every other field; [`label_pending`] and
//! [`label_committed`] keep `(g, owner, E)` and change only the label. So every tenure writer either keeps `(g, E)`
//! and the owner, or raises `(g, E)` in lexicographic order. Every write that changes `(g, owner, E)` therefore
//! advances `(g, E)`: the step
//! of `NoEpochReuse`. Each function refuses before the store client makes any request.
//!
//! [`dropped`] preserves `(g, owner, E)` while clearing the checkpoint, cut and ancestry, and requires the
//! replacement to satisfy [`cleared`].
//!
//! [`transferred`] returns a record that keeps `g`, raises `E` by one, makes the standby the owner and clears the
//! standby, as the takeover does.
//!
//! [`volume_state`] treats the shard record as the authority on which volume is active. The reconciler writes a
//! volume record's retired state after the flip commits, so a volume record showing active while the shard record
//! names another volume refuses (`RetiredVolumeNeverReturns`, the flip half).
//!
//! HOLD-UNDER-NAMED-SHARD: a volume has one owner, so [`volume_state`] refuses a volume record that names another
//! shard than the shard record's (`reconcile::foreign`), in every state and whether or not the shard record names
//! the volume. The rule holds at a read: a reader that judges the two records it read by `volume_state` refuses
//! such a pair at that read, whatever write left the shard record naming the volume. These readers do: the owner's
//! poll where it reads both records, the spare and fresh checks, step 1 of the restart, of the takeover and of the
//! single-reach sequences, each Report's reread of the restart and of the takeover, the host's role read and the
//! status a waiting host publishes (`host::recover`), the open of the owner's duties (`host::duties`), the owner's
//! view of its records (`net::owner_view`) and, through `serving`, the attach, readiness, enrollment and
//! designation steps of a standby in [`reconcile`](super::reconcile). The census reservation of `reconcile` and
//! the restart's volume read ahead of its lineage preempt ask `reconcile::foreign` of the record they read. The
//! steps of `reconcile` that end an attach entry, give the witness of its detach and mark it gone refuse such a
//! record, and the zone loop's attach step refuses it ahead of its request to the provider. Of those steps, the
//! ones that take a zone (`end_attach_bound`, `detachable`, `relisted`, and `release_attach` through its witness)
//! keep one exit, for the attach entry of the shard's own candidate. The shard that runs the exit can never
//! enroll that candidate there, and where the named shard's record does not name the volume active no step of
//! that shard ends the entry, so it would hold one of the volume's attach places for as long as the name stands.
//! Where the named shard's record names the volume active, that shard can enroll the host and its own stuck rule
//! can end the entry; the exit's pair test and the exact-version write of its end guard such an enrollment. The
//! exit takes an entry that binds its instance, of a host that holds no pair in the record, the host that the
//! zone's census lists on the shard's slot and not on the named shard's, where the named shard's record names
//! that host in no role, neither owner, standby nor holder of its spare (`Reconciler::entry_exits`). Over a
//! survey that shows the name the zone loop plans the end, the detach and the gone mark of that entry alone, by
//! the same three tests, keeps the shard's census slot until the entry reads gone, and plans no step of the
//! shard's enrollment. Beside
//! a shard read that returned no value, the owner's view reads the own volume's record under such a name as it
//! reads a retired one and the owner withdraws with no flip request; the owner's poll
//! (`Volume::owner_poll` in `storage`) takes no pair of such a record into the pairs its authority holds recorded.
//!
//! The rule has one exception, the range of a split volume that follows the volume's leading shard. The volume has
//! one record, which names the leading shard, so a follower's record never stands beside a volume record that names
//! the follower. A reader that holds the leading shard's record of the same view judges the volume under that
//! record ([`ruling`]), and only where it stands at the tenure the range was followed under, with this volume
//! active ([`Followee::names`]). These readers do: the owner's poll and its admission refresh, the open of the
//! owner's duties and the owner's view of its records. The opening of a range (`Restart::follow` in
//! [`restart`](super::restart)) judges the volume under the leading shard's record as well, held to the tenure of
//! the leading shard's own session. [`volume_state`] refuses a follower's record by itself, whichever shard the
//! volume record names and also where it names none, so each other reader refuses the volume.
//!
//! The rule adds no condition to a write or to a device command, and the writes differ in what they stand on. A
//! write of the volume record itself, as the reconciler's steps make it over the record they read
//! (`Client::replace`: an attach entry, an enrolled pair, an end, a gone mark), is an exact-version write over
//! the read its step judged, so a name that lands between that read and the write fails the write, and the
//! step's next read returns the name. Every other write stands on another record's version, and a device command
//! on none: a sequence's compare-and-swap, its bump, a designation and a planned transfer are conditioned on the
//! shard record's version, a census reservation on the census's, and a Register and a preempt on no record. So a
//! name that lands behind a sequence's last read of the volume record is read at that sequence's next read of
//! it, and for a serving owner at its next poll that reads both records or its view's next read of the own
//! volume's record. A reader judges the record its read returned, so a store that returns an older record
//! returns an older name.

use core::cmp::Ordering;

use super::reconcile::foreign;
use super::records::{
    ATTEMPTS_MAX, Ancestry, Follow, Host, Label, LabelState, NamedCheckpoint, Reach, ShardRecord,
    TenureBinding, Under, VolumeId, VolumeRecord, VolumeState,
};
use super::retire::Target;
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::{FormatId, Session};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlipRefusal {
    /// The record names no spare distinct from its active volume.
    NoSpare,
    /// `g + 1` is `2^32 - 1` or above, a generation no session activates; the shard admits no further generation.
    GenerationExhausted,
    /// A [`Reach::Shared`] shard changes generation by flipping to its spare.
    Shared,
    /// Each volume serves at most one shard generation (`RetiredVolumeNeverReturns`).
    Active,
    Follower,
}

/// The record a flip of `read` writes: the next generation, the spare as the active volume, the spare host as the
/// owner, `E = 0`, no spare, no named checkpoint, no cut, no ancestry and no standby. `B`, `C_page` and the namespace carry over
/// from `read`.
///
/// # Errors
///
/// [`FlipRefusal::NoSpare`] before [`FlipRefusal::GenerationExhausted`].
pub fn flipped(read: &ShardRecord) -> Result<ShardRecord, FlipRefusal> {
    if read.follows().is_some() {
        return Err(FlipRefusal::Follower);
    }
    let spare = read.spare.filter(|spare| spare.0 != read.active);
    let (active, owner) = spare.ok_or(FlipRefusal::NoSpare)?;
    let generation = next_generation(read).ok_or(FlipRefusal::GenerationExhausted)?;
    Ok(ShardRecord {
        generation,
        active,
        owner,
        attempts: 0,
        spare: None,
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        standby: None,
        ..*read
    })
}

/// `superseded` returns the next single-reach generation with `volume` as the active volume, `host` as the owner
/// and `attempts = 0`. `superseded` sets `cut` to `0` and `ancestry` to `Ancestry::default()`, and clears `spare`,
/// `checkpoint`, `standby`, `label`, and `binding`. The shard, `B`, `C_page`, the namespace and the reach carry
/// over from `read`.
///
/// # Errors
///
/// [`FlipRefusal::Shared`], then [`FlipRefusal::Active`], then [`FlipRefusal::GenerationExhausted`].
pub fn superseded(
    read: &ShardRecord,
    volume: VolumeId,
    host: Host,
) -> Result<ShardRecord, FlipRefusal> {
    if read.reach == Reach::Shared {
        return Err(FlipRefusal::Shared);
    }
    if volume == read.active {
        return Err(FlipRefusal::Active);
    }
    let generation = next_generation(read).ok_or(FlipRefusal::GenerationExhausted)?;
    let next = ShardRecord {
        generation,
        active: volume,
        owner: host,
        attempts: 0,
        spare: None,
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        standby: None,
        label: None,
        binding: None,
        ..*read
    };
    #[cfg(test)]
    let next = planted_over(read, next);
    Ok(next)
}

#[cfg(test)]
fn planted_over(read: &ShardRecord, next: ShardRecord) -> ShardRecord {
    use crate::failover::loss::tests::{Plant, planted};
    let kept = |plant| planted(plant).then_some(read);
    ShardRecord {
        checkpoint: kept(Plant::KeepsCheckpoint).map_or(next.checkpoint, |read| read.checkpoint),
        pages: next
            .pages
            .saturating_add(u16::from(planted(Plant::ChangesPages))),
        label: kept(Plant::KeepsLabel).map_or(next.label, |read| read.label),
        ..next
    }
}

/// `next_generation` returns `Some` when `read.generation.get() + 1 <= 2^32 - 2` and `None` otherwise.
pub(crate) fn next_generation(read: &ShardRecord) -> Option<ShardGeneration> {
    ShardGeneration::new(read.generation.get() + 1).filter(|next| follows(*next))
}

/// Whether `generation` is one that [`next_generation`] returns for some record: `2` through `2^32 - 2`, one past
/// a recorded generation and short of the last, which no flip and no successor write reaches.
pub(crate) fn follows(generation: ShardGeneration) -> bool {
    (2..u64::from(u32::MAX)).contains(&generation.get())
}

/// On refusal, [`bumped`], [`taken_over`], [`transferred`] and [`designated`] return `TenureRefusal` before the store
/// client issues a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TenureRefusal {
    /// `E` is at [`ATTEMPTS_MAX`] or above, so no attempt follows it at the record's generation; for a transfer, `E`
    /// leaves no room up to [`ATTEMPTS_MAX`] for both the transfer's attempt and the target's restart bump.
    AttemptsExhausted,
    /// The record holds another `(g, owner, E)` than the writer's target, names no standby or another standby than the
    /// takeover's successor or the transfer's target, holds `E = 0`, names the designated standby as owner, or, for a
    /// transfer, is of another shard than the transferring tenure's, names no checkpoint, or names its owner as the
    /// target.
    Target,
    Follower,
}

fn unfollowing(read: &ShardRecord) -> Result<(), TenureRefusal> {
    match read.follows() {
        Some(_) => Err(TenureRefusal::Follower),
        None => Ok(()),
    }
}

/// The tenure of the leading shard that a follower's record stands under: that shard, its `(g, owner, E)` and the
/// volume both records name active. A reader compares the leader's record of its view with it. It licenses no
/// follow: `Leading`, which only the leader's own session gives, does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Followee {
    pub(super) shard: Shard,
    pub(super) tenure: Target,
    pub(super) active: VolumeId,
}

impl Followee {
    /// `None` for a record that follows no shard, the leader's own among them.
    pub(crate) fn of(record: &ShardRecord) -> Option<Self> {
        let follow = record.follows()?;
        Some(Self {
            shard: follow.leader,
            tenure: Target {
                attempts: follow.under,
                ..Target::of(record)
            },
            active: record.active,
        })
    }

    pub(crate) fn led_by(session: &Session) -> Self {
        Self {
            shard: session.shard(),
            tenure: session.target(),
            active: session.active(),
        }
    }

    pub(crate) fn shard(&self) -> Shard {
        self.shard
    }

    /// Whether `leader` is the leading shard's record at this tenure, with this volume active.
    pub(crate) fn names(&self, leader: &ShardRecord) -> bool {
        (leader.shard, Target::of(leader), leader.active) == (self.shard, self.tenure, self.active)
    }

    fn under(&self) -> Under {
        Under {
            generation: self.tenure.generation,
            attempts: self.tenure.attempts,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowRefusal {
    Whole,
    Leader(Shard),
    Later(Under),
    Held,
    AttemptsExhausted,
}

pub fn followed(read: &ShardRecord, leader: &Followee) -> Result<ShardRecord, FollowRefusal> {
    let held = Followee::of(read).ok_or(FollowRefusal::Whole)?;
    if held.shard != leader.shard {
        return Err(FollowRefusal::Leader(held.shard));
    }
    let order = leader.under().cmp(&held.under());
    #[cfg(test)]
    let order = plant::ordered(order, leader.under(), held.under());
    let moved = leader.tenure.generation != held.tenure.generation;
    let others = match order {
        Ordering::Less => return Err(FollowRefusal::Later(held.under())),
        Ordering::Equal => held != *leader,
        Ordering::Greater => !moved && held.active != leader.active,
    };
    if others {
        return Err(FollowRefusal::Held);
    }
    if !moved && read.attempts >= ATTEMPTS_MAX {
        return Err(FollowRefusal::AttemptsExhausted);
    }
    let kept = match moved {
        true => ShardRecord {
            attempts: 0,
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..*read
        },
        false => *read,
    };
    Ok(ShardRecord {
        generation: leader.tenure.generation,
        active: leader.active,
        owner: leader.tenure.owner,
        attempts: kept.attempts + 1,
        follow: kept.follow.map(|follow| Follow {
            under: leader.tenure.attempts,
            ..follow
        }),
        ..kept
    })
}

/// The record a bump of `read` writes: `E` raised by one, the owner and the standby kept, every other field
/// `read`'s.
///
/// # Errors
///
/// [`TenureRefusal::AttemptsExhausted`] when `read`'s `E` is at [`ATTEMPTS_MAX`] or above.
pub fn bumped(read: &ShardRecord) -> Result<ShardRecord, TenureRefusal> {
    unfollowing(read)?;
    consumed(read, read.owner, read.standby)
}

/// A single-reach bump records the tenure's instance and execution incarnation in the same write that increments `E`.
///
/// # Errors
///
/// [`TenureRefusal::AttemptsExhausted`] when `read`'s `E` is at [`ATTEMPTS_MAX`] or above.
pub fn bound(read: &ShardRecord, binding: TenureBinding) -> Result<ShardRecord, TenureRefusal> {
    Ok(ShardRecord {
        binding: Some(binding),
        ..bumped(read)?
    })
}

/// The record the takeover by `successor` of `read` at `target` writes: `successor` as owner, `E` raised by one and
/// no standby, every other field `read`'s, so the retained volume keeps `g`, its identity, `ck` and the recovery
/// manifest.
///
/// # Errors
///
/// [`TenureRefusal::Target`] when `read` holds another `(g, owner, E)` than `target`, names no standby or another
/// standby than `successor`, or holds `E = 0`, before [`TenureRefusal::AttemptsExhausted`] when `E` is at
/// [`ATTEMPTS_MAX`] or above.
pub fn taken_over(
    read: &ShardRecord,
    target: Target,
    successor: Host,
) -> Result<ShardRecord, TenureRefusal> {
    unfollowing(read)?;
    if Target::of(read) != target || read.standby != Some(successor) || read.attempts == 0 {
        return Err(TenureRefusal::Target);
    }
    consumed(read, successor, None)
}

/// The planned transfer makes `target` the owner, raises `E` by one, clears the standby and keeps every other field
/// of `read`, including its generation and checkpoint.
///
/// TRANSFER-NAMES-STANDBY: `read` holds the transferring tenure `own` of `shard` with `E > 0`, names `target` as
/// standby and some other host as owner, names a checkpoint, and leaves `E` room for two attempts: the transfer's
/// and the target's own restart bump.
///
/// # Errors
///
/// [`TenureRefusal::Target`] when a check of the tenure, the standby or the checkpoint fails; otherwise
/// [`TenureRefusal::AttemptsExhausted`] when `E + 2` exceeds [`ATTEMPTS_MAX`].
pub fn transferred(
    read: &ShardRecord,
    (shard, own): (Shard, Target),
    target: Host,
) -> Result<ShardRecord, TenureRefusal> {
    unfollowing(read)?;
    if read.shard != shard
        || Target::of(read) != own
        || read.attempts == 0
        || read.standby != Some(target)
        || read.owner == target
        || read.checkpoint.is_none()
    {
        return Err(TenureRefusal::Target);
    }
    if read.attempts > ATTEMPTS_MAX.saturating_sub(2) {
        return Err(TenureRefusal::AttemptsExhausted);
    }
    consumed(read, target, None)
}

/// The record the designation of `standby` over `read` at `target` writes: `standby` as the standby, every other
/// field `read`'s, so the tenure `(g, owner, E)`, `ck` and the recovery manifest stay.
///
/// # Errors
///
/// [`TenureRefusal::Target`] when `read` holds another `(g, owner, E)` than `target`, holds `E = 0` or names
/// `standby` as owner.
pub fn designated(
    read: &ShardRecord,
    target: Target,
    standby: Host,
) -> Result<ShardRecord, TenureRefusal> {
    unfollowing(read)?;
    if Target::of(read) != target || read.attempts == 0 || read.owner == standby {
        return Err(TenureRefusal::Target);
    }
    Ok(ShardRecord {
        standby: Some(standby),
        ..*read
    })
}

/// `read` with `E` raised by one, `owner` as owner and `standby` as standby: the shared record of [`bumped`],
/// [`taken_over`] and [`transferred`].
fn consumed(
    read: &ShardRecord,
    owner: Host,
    standby: Option<Host>,
) -> Result<ShardRecord, TenureRefusal> {
    if read.attempts >= ATTEMPTS_MAX {
        return Err(TenureRefusal::AttemptsExhausted);
    }
    Ok(ShardRecord {
        owner,
        attempts: read.attempts + 1,
        standby,
        ..*read
    })
}

/// For tenure `target` of shard `shard`, the pending write sets `label` to `id` in state [`LabelState::Pending`] and
/// preserves every other field of `read`.
///
/// # Errors
///
/// [`TenureRefusal::Target`] when `read` is another shard's record, holds another `(g, owner, E)` than `target`, holds
/// `E = 0`, is of [`Reach::Shared`] or holds a committed label.
pub fn label_pending(
    read: &ShardRecord,
    (shard, target): (Shard, Target),
    id: FormatId,
) -> Result<ShardRecord, TenureRefusal> {
    let admitted = match read.label {
        None => true,
        Some(Label { state, .. }) => match state {
            LabelState::Pending => true,
            LabelState::Committed => false,
        },
    };
    if !labels(read, shard, target) || !admitted {
        return Err(TenureRefusal::Target);
    }
    Ok(ShardRecord {
        label: Some(Label {
            state: LabelState::Pending,
            id,
        }),
        ..*read
    })
}

/// For tenure `target` of shard `shard`, the commit sets `label` to `id` in state [`LabelState::Committed`] and
/// preserves every other field of `read`.
///
/// # Errors
///
/// [`TenureRefusal::Target`] when `read` is another shard's record, holds another `(g, owner, E)` than `target`, holds
/// `E = 0`, or has reach [`Reach::Shared`]. The commit requires a [`LabelState::Pending`] label with ID `id`; failure
/// to meet that requirement also returns [`TenureRefusal::Target`].
pub fn label_committed(
    read: &ShardRecord,
    (shard, target): (Shard, Target),
    id: FormatId,
) -> Result<ShardRecord, TenureRefusal> {
    let admitted = match read.label {
        None => false,
        Some(Label { state, id: held }) => match state {
            LabelState::Pending => held == id,
            LabelState::Committed => false,
        },
    };
    if !labels(read, shard, target) || !admitted {
        return Err(TenureRefusal::Target);
    }
    Ok(ShardRecord {
        label: Some(Label {
            state: LabelState::Committed,
            id,
        }),
        ..*read
    })
}

fn labels(read: &ShardRecord, shard: Shard, target: Target) -> bool {
    read.shard == shard
        && Target::of(read) == target
        && read.attempts != 0
        && read.reach != Reach::Shared
}

/// `cleared` returns `true` when `after` names no checkpoint, cut 0 and no suffix at `named`'s generation, `named`'s
/// capturing epoch is a nonzero even number `2E`, and `after` holds an `E` above that `E`.
///
/// A clear requires a capturing session value that [`Session::activate`] can return.
pub(crate) fn cleared(named: &NamedCheckpoint, after: &ShardRecord) -> bool {
    #[cfg(test)]
    if plant::planted(plant::Break::AdmitsUnnamed) {
        return after.checkpoint.is_none();
    }
    let (generation, epoch) = (named.session >> 32, u64::from(named.session as u32));
    after.checkpoint.is_none()
        && after.cut == 0
        && after.ancestry.as_slice().is_empty()
        && Session::is_activated(named.session)
        && generation == after.generation.get()
        && 2 * u64::from(after.attempts) > epoch
}

/// On success, `dropped` clears `read`'s checkpoint, cut and ancestry and preserves every other field.
///
/// # Errors
///
/// [`TenureRefusal::Target`] when `read` holds another `(g, owner, E)` than `target` or holds `E = 0`. Any
/// `read.checkpoint` value other than `Some(refused)` yields [`TenureRefusal::Target`], as does a replacement that
/// fails [`cleared`].
pub fn dropped(
    read: &ShardRecord,
    target: Target,
    refused: NamedCheckpoint,
) -> Result<ShardRecord, TenureRefusal> {
    #[cfg(test)]
    if plant::planted(plant::Break::KeepsCheckpoint) {
        return Ok(ShardRecord {
            ancestry: Ancestry::default(),
            ..*read
        });
    }
    let next = ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        ..*read
    };
    if Target::of(read) != target
        || read.attempts == 0
        || read.checkpoint != Some(refused)
        || !cleared(&refused, &next)
    {
        return Err(TenureRefusal::Target);
    }
    Ok(next)
}

/// A volume record that contradicts the shard record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeMismatch {
    /// The volume record shows active while the shard record names another active volume: the volume is retired.
    ActiveElsewhere,
    /// The shard record names the volume active while its record shows it retired or deleted.
    RetiredNamedActive,
    /// The volume record names another shard than the shard record's: the volume is that shard's, whatever its
    /// state and whether or not this shard record names it (HOLD-UNDER-NAMED-SHARD).
    ForeignShard,
}

/// The record under which [`volume_state`] judges the volume that `record` names active
/// (HOLD-UNDER-NAMED-SHARD): `record` itself, and for a follower `leader`, the leader's record of the same view,
/// where it stands at the tenure the follow was written under ([`Followee::names`]). `None` for a follower beside
/// any other record or none.
pub(crate) fn ruling<'a>(
    record: &'a ShardRecord,
    leader: Option<&'a ShardRecord>,
) -> Option<&'a ShardRecord> {
    match Followee::of(record) {
        None => Some(record),
        Some(followee) => leader.filter(|leader| followee.names(leader)),
    }
}

/// The state of `volume` under `shard`: active when the shard record names it, otherwise the volume record's state.
///
/// # Errors
///
/// A [`VolumeMismatch`] when the two records contradict each other; a caller refuses every command to the volume.
/// [`VolumeMismatch::ForeignShard`] comes ahead of the two others: a volume of another shard has no state under
/// this one.
pub fn volume_state(
    shard: &ShardRecord,
    volume: &VolumeRecord,
) -> Result<VolumeState, VolumeMismatch> {
    if shard.follows().is_some() || foreign(volume, shard.shard) {
        return Err(VolumeMismatch::ForeignShard);
    }
    let named = shard.active == volume.volume;
    match volume.state {
        VolumeState::Active if !named => Err(VolumeMismatch::ActiveElsewhere),
        VolumeState::Retired | VolumeState::Deleted if named => {
            Err(VolumeMismatch::RetiredNamedActive)
        }
        _ if named => Ok(VolumeState::Active),
        state => Ok(state),
    }
}

#[cfg(test)]
pub(crate) mod plant {
    use std::cell::Cell;

    use super::{Ordering, Under};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Break {
        KeepsCheckpoint,
        AdmitsUnnamed,
        ErasesAdopted,
        IgnoresPresence,
        FollowsBelow,
        ComparesUnderAlone,
        FollowsAnyEqual,
        AdoptsUnknown,
    }

    thread_local! {
        pub(crate) static BREAK: Cell<Option<Break>> = const { Cell::new(None) };
    }

    pub(crate) fn planted(plant: Break) -> bool {
        BREAK.with(Cell::get) == Some(plant)
    }

    pub(super) fn ordered(order: Ordering, own: Under, held: Under) -> Ordering {
        match (BREAK.with(Cell::get), order) {
            (Some(Break::FollowsBelow), Ordering::Less)
            | (Some(Break::FollowsAnyEqual), Ordering::Equal) => Ordering::Greater,
            (Some(Break::ComparesUnderAlone), _) => own.attempts.cmp(&held.attempts),
            _ => order,
        }
    }
}

#[cfg(test)]
#[path = "flip_drop_tests.rs"]
mod drop_tests;

#[cfg(test)]
#[path = "flip_follow_tests.rs"]
mod follow_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::store::sim::{MemLog, Shared};
    use crate::storage::store::{Client, Key, Refusal, StoreError};
    use crate::storage::store_tests::{client, record, seeded};

    fn single_reach_store(single: ShardRecord) -> Shared {
        let store = Shared::new();
        client(&store)
            .create_shard(ShardRecord {
                reach: crate::failover::records::Reach::Shared,
                ..single
            })
            .unwrap();
        crate::failover::takeover::tests::rewrite(&store, |_| single);
        store
    }

    /// HOLD-UNDER-NAMED-SHARD: `volume_state` refuses a volume record that names another shard in every state,
    /// for the volume the shard record names active, for its spare and for a volume it names in neither place, ahead
    /// of the two other mismatches.
    /// The same record with no shard named, as a shard's first volume has it, and with the shard record's own shard
    /// named reads as the two records alone decide: active where the shard record names it and its record is short
    /// of retired, `RetiredNamedActive` where it names a retired or deleted one, `ActiveElsewhere` for an active
    /// record it does not name, and otherwise the record's own state.
    #[test]
    fn a_volume_record_that_names_another_shard_is_refused_in_every_state_and_role() {
        use VolumeState::{Active, Deleted, Fresh, Provisioning, Retired};
        let shard = record();
        let another = Shard::new(shard.shard.get() + 1).unwrap();
        let spare = shard.spare.unwrap().0;
        let unnamed = VolumeId::new("vol-0c").unwrap();
        assert!(unnamed != shard.active && unnamed != spare);
        let rows = [
            (shard.active, Provisioning, Ok(Active)),
            (shard.active, Fresh, Ok(Active)),
            (shard.active, Active, Ok(Active)),
            (
                shard.active,
                Retired,
                Err(VolumeMismatch::RetiredNamedActive),
            ),
            (
                shard.active,
                Deleted,
                Err(VolumeMismatch::RetiredNamedActive),
            ),
            (spare, Provisioning, Ok(Provisioning)),
            (spare, Fresh, Ok(Fresh)),
            (spare, Active, Err(VolumeMismatch::ActiveElsewhere)),
            (spare, Retired, Ok(Retired)),
            (spare, Deleted, Ok(Deleted)),
            (unnamed, Provisioning, Ok(Provisioning)),
            (unnamed, Fresh, Ok(Fresh)),
            (unnamed, Active, Err(VolumeMismatch::ActiveElsewhere)),
            (unnamed, Retired, Ok(Retired)),
            (unnamed, Deleted, Ok(Deleted)),
        ];
        for (volume, state, by_the_two_records) in rows {
            let held = |named| VolumeRecord {
                volume,
                shard: named,
                ..crate::failover::poll_tests::volume(state, shard.owner)
            };
            for own in [None, Some(shard.shard)] {
                assert_eq!(
                    volume_state(&shard, &held(own)),
                    by_the_two_records,
                    "{volume:?} {state:?} naming {own:?}"
                );
            }
            assert_eq!(
                volume_state(&shard, &held(Some(another))),
                Err(VolumeMismatch::ForeignShard),
                "{volume:?} {state:?}"
            );
        }
    }

    /// Three reconcilers each read the shard record and then flip it, in every interleaving of the reads and flips:
    /// exactly one flip commits and every other refuses on its condition or finds no spare, so the shard has one
    /// active volume. A flip without a spare, with a spare equal to the active volume,
    /// or at `g = 2^32 - 2` or `2^32 - 1`, whose next generation no session activates, refuses before any write, and a
    /// flip at `g = 2^32 - 3` reaches `2^32 - 2`.
    #[test]
    fn concurrent_flips_one_winner() {
        let events = [0, 0, 1, 1, 2, 2];
        let mut orders = Vec::new();
        permutations(&events, &mut Vec::new(), &mut [false; 6], &mut orders);
        for order in &orders {
            let store = seeded();
            let mut clients: Vec<Client<Shared, MemLog>> = (0..3).map(|_| client(&store)).collect();
            let mut reads = [None, None, None];
            let mut wins = Vec::new();
            for &who in order {
                match reads[who].take() {
                    None => {
                        reads[who] = Some(
                            clients[who]
                                .read::<ShardRecord>(Key::Shard(record().shard))
                                .unwrap(),
                        )
                    }
                    Some(read) => match clients[who].flip(&read) {
                        Ok(_) => wins.push(read.value().generation),
                        Err(
                            StoreError::Refused(Refusal::Condition)
                            | StoreError::Flip(FlipRefusal::NoSpare),
                        ) => {}
                        Err(error) => panic!("{order:?}: {error:?}"),
                    },
                }
            }
            assert_eq!(
                wins.len(),
                1,
                "{order:?}: a flip leaves no spare to flip to again"
            );
        }
        assert_eq!(
            flipped(&ShardRecord {
                spare: None,
                ..record()
            }),
            Err(FlipRefusal::NoSpare)
        );
        let at = |g: u32| ShardRecord {
            generation: ShardGeneration::new(u64::from(g)).unwrap(),
            ..record()
        };
        assert_eq!(
            flipped(&at(u32::MAX - 2)).map(|next| next.generation.get()),
            Ok(u64::from(u32::MAX - 1))
        );
        for last in [at(u32::MAX - 1), at(u32::MAX)] {
            assert_eq!(flipped(&last), Err(FlipRefusal::GenerationExhausted));
        }
        let onto_itself = ShardRecord {
            spare: Some((record().active, record().owner)),
            ..record()
        };
        assert_eq!(flipped(&onto_itself), Err(FlipRefusal::NoSpare));
    }

    /// Each tenure writer refuses exactly on its rule: the bump and the takeover at `E = ATTEMPTS_MAX`, `ATTEMPTS_MAX + 1`
    /// and `u32::MAX`; the takeover for another `(g, owner, E)`, no standby, another standby than the successor or
    /// `E = 0`, each `Target` before `AttemptsExhausted`; the designation for another `(g, owner, E)`, `E = 0` or the
    /// owner as standby. The admitted bump and takeover return the whole record their rules name, and a designation at
    /// `E = ATTEMPTS_MAX` changes only the standby.
    #[test]
    fn each_tenure_writer_refuses_on_its_rule() {
        let (standby, another) = (Host::new(77).unwrap(), Host::new(78).unwrap());
        let read = ShardRecord {
            attempts: 2,
            standby: Some(standby),
            ..record()
        };
        let target = Target::of(&read);
        let other = Target {
            attempts: 3,
            ..target
        };
        let at = |attempts: u32| ShardRecord { attempts, ..read };
        for attempts in [ATTEMPTS_MAX, ATTEMPTS_MAX + 1, u32::MAX] {
            let exhausted = at(attempts);
            assert_eq!(
                bumped(&exhausted),
                Err(TenureRefusal::AttemptsExhausted),
                "{attempts}"
            );
            assert_eq!(
                taken_over(&exhausted, Target::of(&exhausted), standby),
                Err(TenureRefusal::AttemptsExhausted),
                "{attempts}"
            );
        }
        assert_eq!(
            bumped(&read),
            Ok(ShardRecord {
                attempts: 3,
                ..read
            })
        );
        let unnamed = ShardRecord {
            standby: None,
            ..read
        };
        let last = at(ATTEMPTS_MAX);
        let unnamed_last = ShardRecord {
            standby: None,
            ..last
        };
        for (moved, target, successor) in [
            (read, other, standby),
            (read, target, another),
            (unnamed, target, standby),
            (at(0), Target::of(&at(0)), standby),
            (last, other, standby),
            (last, Target::of(&last), another),
            (unnamed_last, Target::of(&unnamed_last), standby),
        ] {
            assert_eq!(
                taken_over(&moved, target, successor),
                Err(TenureRefusal::Target),
                "{moved:?} {target:?} {successor:?}"
            );
        }
        assert_eq!(
            taken_over(&read, target, standby),
            Ok(ShardRecord {
                owner: standby,
                attempts: 3,
                standby: None,
                ..read
            })
        );
        for (moved, target, named) in [
            (read, other, standby),
            (at(0), Target::of(&at(0)), standby),
            (read, target, read.owner),
        ] {
            assert_eq!(
                designated(&moved, target, named),
                Err(TenureRefusal::Target),
                "{moved:?} {target:?} {named:?}"
            );
        }
        for designating in [read, last] {
            assert_eq!(
                designated(&designating, Target::of(&designating), another),
                Ok(ShardRecord {
                    standby: Some(another),
                    ..designating
                })
            );
        }
    }

    #[test]
    fn each_label_write_refuses_on_one_guard_alone_and_changes_only_the_label() {
        let (own, other) = (FormatId([1; 16]), FormatId([2; 16]));
        let label = |state: LabelState, id: FormatId| Some(Label { state, id });
        let single = ShardRecord {
            attempts: 1,
            reach: Reach::Instance,
            spare: None,
            standby: None,
            checkpoint: Some(crate::failover::records::NamedCheckpoint {
                slot: 1,
                session: 2,
                capture: 3,
                units: 4,
            }),
            binding: Some(TenureBinding {
                instance: crate::failover::attachments::InstanceId::new("i-0123456789abcdef0")
                    .unwrap(),
                execution: crate::failover::records::Execution::new(*b"incarnat"),
            }),
            ..record()
        };
        let with = |label: Option<Label>| ShardRecord { label, ..single };
        let pending = with(label(LabelState::Pending, own));
        let at_zero = |record: ShardRecord| ShardRecord {
            attempts: 0,
            ..record
        };
        let shared = |record: ShardRecord| ShardRecord {
            reach: Reach::Shared,
            ..record
        };
        let another = Shard::new(8).unwrap();
        let own_of = |record: &ShardRecord| (record.shard, Target::of(record));
        for read in [with(None), pending, with(label(LabelState::Pending, other))] {
            assert_eq!(
                label_pending(&read, own_of(&read), own),
                Ok(with(label(LabelState::Pending, own))),
                "{read:?}: the pending write changes only the label"
            );
        }
        assert_eq!(
            label_committed(&pending, own_of(&pending), own),
            Ok(with(label(LabelState::Committed, own))),
            "the commit changes only the label"
        );
        let refused: [(&str, Result<ShardRecord, TenureRefusal>); 10] = [
            (
                "pending at E = 0",
                label_pending(&at_zero(single), own_of(&at_zero(single)), own),
            ),
            (
                "pending on a shared record",
                label_pending(&shared(single), own_of(&shared(single)), own),
            ),
            (
                "pending on another shard",
                label_pending(&single, (another, Target::of(&single)), own),
            ),
            (
                "pending over a committed label",
                label_pending(
                    &with(label(LabelState::Committed, own)),
                    own_of(&single),
                    own,
                ),
            ),
            (
                "commit at E = 0",
                label_committed(&at_zero(pending), own_of(&at_zero(pending)), own),
            ),
            (
                "commit on a shared record with a matching pending label",
                label_committed(&shared(pending), own_of(&shared(pending)), own),
            ),
            (
                "commit on another shard",
                label_committed(&pending, (another, Target::of(&pending)), own),
            ),
            (
                "commit over no label",
                label_committed(&single, own_of(&single), own),
            ),
            (
                "commit over another pending ID",
                label_committed(&pending, own_of(&pending), other),
            ),
            (
                "commit of the same ID over its committed label",
                label_committed(
                    &with(label(LabelState::Committed, own)),
                    own_of(&single),
                    own,
                ),
            ),
        ];
        for (case, result) in refused {
            assert_eq!(result, Err(TenureRefusal::Target), "{case}");
        }
        let tenure = Target::of(&pending);
        let elsewhere = [
            (
                "a later attempt",
                Target {
                    attempts: tenure.attempts + 1,
                    ..tenure
                },
            ),
            (
                "another owner",
                Target {
                    owner: Host::new(tenure.owner.get() + 1).unwrap(),
                    ..tenure
                },
            ),
            (
                "a later generation",
                Target {
                    generation: ShardGeneration::new(tenure.generation.get() + 1).unwrap(),
                    ..tenure
                },
            ),
        ];
        for (case, target) in elsewhere {
            assert_eq!(
                label_pending(&single, (single.shard, target), own),
                Err(TenureRefusal::Target),
                "pending for a tenure of {case}"
            );
            assert_eq!(
                label_committed(&pending, (pending.shard, target), own),
                Err(TenureRefusal::Target),
                "commit for a tenure of {case}"
            );
        }
    }

    #[test]
    fn a_bound_bump_commits_the_binding_on_its_read_version_alone() {
        use crate::failover::attachments::InstanceId;
        use crate::failover::records::{CodecError, Execution, Reach, Record};
        use crate::storage::store::{Outcome, Store, Write};
        use crate::storage::store_tests::other_namespace;
        let binding = TenureBinding {
            instance: InstanceId::new("i-0123456789abcdef0").unwrap(),
            execution: Execution::new(*b"incarnat"),
        };
        let successor = TenureBinding {
            instance: InstanceId::new("i-0fedcba9876543210").unwrap(),
            execution: Execution::new(*b"restart2"),
        };
        let shared = seeded();
        let mut writer = client(&shared);
        let key = Key::Shard(record().shard);
        let read = writer.read::<ShardRecord>(key).unwrap();
        let requests = shared.0.borrow().requests(&key);
        assert_eq!(
            writer.bump_bound(&read, binding).map(drop),
            Err(StoreError::Codec(CodecError::Field))
        );
        assert_eq!(
            shared.0.borrow().requests(&key),
            requests,
            "a Shared record refuses before any request"
        );
        for reach in [Reach::Instance, Reach::Attached] {
            let single = ShardRecord {
                reach,
                spare: None,
                attempts: 2,
                ..record()
            };
            let store = single_reach_store(single);
            let stored = |store: &Shared| {
                let item = store.0.borrow().current(&key).cloned().unwrap();
                (item.version, ShardRecord::decode(&item.value).unwrap())
            };
            let mut writer = client(&store);
            let read = writer.read::<ShardRecord>(key).unwrap();
            let mut other = client(&store);
            let stale = other.read::<ShardRecord>(key).unwrap();
            let commits = store.0.borrow().commit_count(&key);
            let bumped = writer.bump_bound(&read, binding).unwrap();
            assert_eq!(bumped.attempt(), 2);
            let first = ShardRecord {
                attempts: 3,
                binding: Some(binding),
                ..single
            };
            assert_eq!(*bumped.committed().value(), first);
            assert_eq!(store.0.borrow().commit_count(&key), commits + 1);
            let committed = (read.version().next().unwrap(), first);
            assert_eq!(stored(&store), committed);
            assert_eq!(
                bumped.committed().version(),
                committed.0,
                "{reach:?}: the witness holds the version the store committed"
            );
            assert_eq!(
                other.bump_bound(&stale, binding).map(drop),
                Err(StoreError::Refused(Refusal::Condition)),
                "a bound bump on another read version commits nothing"
            );
            assert_eq!(stored(&store), committed);
            let mut held = client(&store);
            let before = held.read::<ShardRecord>(key).unwrap();
            let item = store.0.borrow().current(&key).cloned().unwrap();
            let rewrite = Write::Exact {
                expect: item.version,
                value: item.value,
            };
            let moved = item.version.next().unwrap();
            assert_eq!(
                store.clone().write(&key, &rewrite),
                Outcome::Committed(moved)
            );
            assert_eq!(
                held.bump_bound(&before, successor).map(drop),
                Err(StoreError::Refused(Refusal::Condition)),
                "a version that moved with (g, owner, E) kept refuses"
            );
            assert_eq!(stored(&store), (moved, first));
            let again = held.read::<ShardRecord>(key).unwrap();
            let replaced = held.bump_bound(&again, successor).unwrap();
            let second = (
                moved.next().unwrap(),
                ShardRecord {
                    attempts: 4,
                    binding: Some(successor),
                    ..single
                },
            );
            assert_eq!(
                stored(&store),
                second,
                "a bound bump replaces an earlier tenure's binding"
            );
            assert_eq!(
                (
                    replaced.committed().version(),
                    *replaced.committed().value()
                ),
                second,
                "{reach:?}: the witness of a bump over a binding holds the committed record and version"
            );
            let rerun = TenureBinding {
                execution: Execution::new(*b"restart3"),
                ..successor
            };
            let bound_before = held.read::<ShardRecord>(key).unwrap();
            let rebound = held.bump_bound(&bound_before, rerun).unwrap();
            let third = (
                second.0.next().unwrap(),
                ShardRecord {
                    attempts: 5,
                    binding: Some(rerun),
                    ..single
                },
            );
            assert_eq!(
                stored(&store),
                third,
                "{reach:?}: a bump over a binding of the same instance records the new execution"
            );
            assert_eq!(
                (rebound.committed().version(), *rebound.committed().value()),
                third,
                "{reach:?}: the witness holds the new execution"
            );
            assert_eq!(
                bound(&second.1, rerun),
                Ok(third.1),
                "{reach:?}: the next record over a binding of the same instance holds the new execution"
            );
            let mut latest = client(&store);
            let older = latest.read::<ShardRecord>(key).unwrap();
            let mut mover = client(&store);
            let moving = mover.read::<ShardRecord>(key).unwrap();
            mover.bump_bound(&moving, binding).unwrap();
            let newer = latest.read::<ShardRecord>(key).unwrap();
            assert_eq!(newer.version(), older.version().next().unwrap());
            let standing = stored(&store);
            assert_eq!(
                latest.bump_bound(&older, successor).map(drop),
                Err(StoreError::Refused(Refusal::Condition)),
                "{reach:?}: a client that has read a newer version refuses a bump on its older read"
            );
            assert_eq!(stored(&store), standing, "{reach:?}");
            let mut sampling = client(&store);
            let sampled = sampling.read_sent::<ShardRecord>(key, 7).unwrap();
            let stamped = sampling.bump_bound(&sampled, successor).unwrap();
            let fourth = (
                sampled.version().next().unwrap(),
                ShardRecord {
                    attempts: sampled.value().attempts + 1,
                    binding: Some(successor),
                    ..*sampled.value()
                },
            );
            assert_eq!(
                (stamped.committed().version(), *stamped.committed().value()),
                fourth,
                "{reach:?}: a bump on a sampled read commits on that read's version"
            );
            assert_eq!(stored(&store), fourth, "{reach:?}");
            assert_eq!(
                sampling.bump_bound(&sampled, binding).map(drop),
                Err(StoreError::Refused(Refusal::Condition)),
                "{reach:?}: a sampled read whose version moved refuses"
            );
            assert_eq!(stored(&store), fourth, "{reach:?}");
            let exhausted = ShardRecord {
                attempts: ATTEMPTS_MAX,
                ..single
            };
            assert_eq!(
                bound(&exhausted, binding),
                Err(TenureRefusal::AttemptsExhausted)
            );
            let store = single_reach_store(exhausted);
            let mut writer = client(&store);
            let read = writer.read::<ShardRecord>(key).unwrap();
            let requests = store.0.borrow().requests(&key);
            assert_eq!(
                writer.bump_bound(&read, binding).map(drop),
                Err(StoreError::AttemptsExhausted)
            );
            assert_eq!(store.0.borrow().requests(&key), requests);
            store.0.borrow_mut().namespace = other_namespace();
            assert_eq!(
                writer.read::<ShardRecord>(key).map(drop),
                Err(StoreError::Namespace)
            );
            let requests = store.0.borrow().requests(&key);
            assert_eq!(
                writer.bump_bound(&read, binding).map(drop),
                Err(StoreError::Withdrawn)
            );
            assert_eq!(store.0.borrow().requests(&key), requests);
        }
    }

    #[test]
    fn a_bound_bump_whose_reply_is_lost_or_whose_commit_stands_at_another_version_yields_no_witness()
     {
        use crate::failover::attachments::InstanceId;
        use crate::failover::records::{Execution, Reach, Record};
        use crate::storage::store::sim::Arm;
        use crate::storage::store::{Outcome, Regression};
        let binding = TenureBinding {
            instance: InstanceId::new("i-0123456789abcdef0").unwrap(),
            execution: Execution::new(*b"incarnat"),
        };
        let forced = TenureBinding {
            instance: InstanceId::new("i-0fedcba9876543210").unwrap(),
            execution: Execution::new(*b"restart2"),
        };
        let key = Key::Shard(record().shard);
        let stored = |store: &Shared| {
            let item = store.0.borrow().current(&key).cloned().unwrap();
            (item.version, ShardRecord::decode(&item.value).unwrap())
        };
        for reach in [Reach::Instance, Reach::Attached] {
            let single = ShardRecord {
                reach,
                spare: None,
                attempts: 2,
                ..record()
            };
            let arms = [
                (Arm::Timeout { commit: false }, false),
                (Arm::Timeout { commit: true }, true),
                (Arm::Failure { commit: false }, false),
                (Arm::Failure { commit: true }, true),
                (Arm::Unavailable, false),
                (Arm::Hold, false),
            ];
            for (arm, commits) in arms {
                let store = single_reach_store(single);
                let mut writer = client(&store);
                let read = writer.read::<ShardRecord>(key).unwrap();
                store.schedule(arm);
                assert_eq!(
                    writer.bump_bound(&read, binding).map(drop),
                    Err(StoreError::Unknown),
                    "{reach:?} {arm:?}: a lost reply yields no witness"
                );
                let written = ShardRecord {
                    attempts: 3,
                    binding: Some(binding),
                    ..single
                };
                let next = read.version().next().unwrap();
                let expected = match commits {
                    true => (next, written),
                    false => (read.version(), single),
                };
                assert_eq!(stored(&store), expected, "{reach:?} {arm:?}");
                if arm == Arm::Hold {
                    assert_eq!(
                        store.release(),
                        [Outcome::Committed(next)],
                        "{reach:?}: the parked write commits at its release"
                    );
                    assert_eq!(
                        stored(&store),
                        (next, written),
                        "{reach:?}: the released write stands in the store"
                    );
                }
            }
            let store = single_reach_store(single);
            let mut writer = client(&store);
            let read = writer.read::<ShardRecord>(key).unwrap();
            store.schedule(Arm::Timeout { commit: true });
            assert_eq!(
                writer.bump_bound(&read, binding).map(drop),
                Err(StoreError::Unknown)
            );
            let held = (
                read.version().next().unwrap(),
                ShardRecord {
                    attempts: 3,
                    binding: Some(binding),
                    ..single
                },
            );
            let mut rerun = client(&store);
            let bound_read = rerun.read::<ShardRecord>(key).unwrap();
            assert_eq!((bound_read.version(), *bound_read.value()), held);
            store.schedule(Arm::Unavailable);
            assert_eq!(
                rerun.bump_bound(&bound_read, binding).map(drop),
                Err(StoreError::Unknown),
                "{reach:?}: a rerun over a record that holds the caller's binding yields no witness without its own acknowledged write"
            );
            assert_eq!(stored(&store), held, "{reach:?}");
            store.schedule(Arm::Timeout { commit: true });
            assert_eq!(
                rerun.bump_bound(&bound_read, binding).map(drop),
                Err(StoreError::Unknown),
                "{reach:?}: a rerun whose write commits with its reply lost yields no witness"
            );
            let rewritten = (
                held.0.next().unwrap(),
                ShardRecord {
                    attempts: 4,
                    ..held.1
                },
            );
            assert_eq!(
                stored(&store),
                rewritten,
                "{reach:?}: the rerun's write stands"
            );
            let rewritten_read = rerun.read::<ShardRecord>(key).unwrap();
            let again = rerun.bump_bound(&rewritten_read, binding).unwrap();
            let third = (
                rewritten.0.next().unwrap(),
                ShardRecord {
                    attempts: 5,
                    ..held.1
                },
            );
            assert_eq!(
                (again.committed().version(), *again.committed().value()),
                third,
                "{reach:?}: the rerun's witness holds its own write"
            );
            assert_eq!(stored(&store), third, "{reach:?}");
            let store = single_reach_store(single);
            let (mut first, mut second) = (client(&store), client(&store));
            let (read, stale) = (
                first.read::<ShardRecord>(key).unwrap(),
                second.read::<ShardRecord>(key).unwrap(),
            );
            first.bump_bound(&read, binding).unwrap();
            let seen = second.read::<ShardRecord>(key).unwrap();
            assert_eq!(
                seen.version(),
                read.version().next().unwrap(),
                "{reach:?}: the second client has read the first writer's commit"
            );
            store.schedule(Arm::DoubleWin);
            assert_eq!(
                second.bump_bound(&stale, forced).map(drop),
                Err(StoreError::Regression(Regression::Value(key))),
                "{reach:?}: a commit the store reports at another version than the read's yields no witness"
            );
            assert_eq!(
                stored(&store),
                (
                    read.version().next().unwrap().next().unwrap(),
                    ShardRecord {
                        attempts: 3,
                        binding: Some(forced),
                        ..single
                    }
                ),
                "{reach:?}: the forced write stands in the store behind the first writer's commit"
            );
            assert_eq!(
                second.read::<ShardRecord>(key).map(drop),
                Err(StoreError::Withdrawn),
                "{reach:?}"
            );
        }
    }

    /// A second writer's bound bump commits after the store acknowledged the first writer's and before the first
    /// writer's call returns. The first writer's witness holds the record and version of its own acknowledged write,
    /// and the stored record is the second writer's.
    #[test]
    fn a_bound_bump_witness_holds_its_acknowledged_write_when_a_second_writer_commits_behind_it() {
        use crate::failover::attachments::InstanceId;
        use crate::failover::records::{Execution, Reach, Record};
        use crate::storage::store::sim::{Point, hooked};
        let binding = TenureBinding {
            instance: InstanceId::new("i-0123456789abcdef0").unwrap(),
            execution: Execution::new(*b"incarnat"),
        };
        let successor = TenureBinding {
            instance: InstanceId::new("i-0fedcba9876543210").unwrap(),
            execution: Execution::new(*b"restart2"),
        };
        let key = Key::Shard(record().shard);
        for reach in [Reach::Instance, Reach::Attached] {
            let single = ShardRecord {
                reach,
                spare: None,
                attempts: 2,
                ..record()
            };
            for behind_binding in [successor, binding] {
                let store = single_reach_store(single);
                let behind = store.clone();
                let hook = hooked(&store, key, Point::AfterWrite, move || {
                    let mut second = client(&behind);
                    let read = second.read::<ShardRecord>(key).unwrap();
                    second.bump_bound(&read, behind_binding).unwrap();
                });
                let mut writer = Client::open(hook, MemLog::default()).unwrap();
                let read = writer.read::<ShardRecord>(key).unwrap();
                let bumped = writer.bump_bound(&read, binding).unwrap();
                let acknowledged = read.version().next().unwrap();
                assert_eq!(
                    (bumped.committed().version(), *bumped.committed().value()),
                    (
                        acknowledged,
                        ShardRecord {
                            attempts: 3,
                            binding: Some(binding),
                            ..single
                        }
                    ),
                    "{reach:?}: the witness holds the acknowledged write"
                );
                assert_eq!(bumped.attempt(), 2, "{reach:?}");
                let item = store.0.borrow().current(&key).cloned().unwrap();
                assert_eq!(
                    (item.version, ShardRecord::decode(&item.value).unwrap()),
                    (
                        acknowledged.next().unwrap(),
                        ShardRecord {
                            attempts: 4,
                            binding: Some(behind_binding),
                            ..single
                        }
                    ),
                    "{reach:?}: the second writer's commit stands behind the acknowledgment"
                );
            }
        }
    }

    #[test]
    fn a_bound_bump_whose_watermark_log_fails_behind_its_commit_returns_log_and_withdraws() {
        use crate::failover::attachments::InstanceId;
        use crate::failover::records::{Execution, Reach, Record};
        let binding = TenureBinding {
            instance: InstanceId::new("i-0123456789abcdef0").unwrap(),
            execution: Execution::new(*b"incarnat"),
        };
        let key = Key::Shard(record().shard);
        for reach in [Reach::Instance, Reach::Attached] {
            let single = ShardRecord {
                reach,
                spare: None,
                attempts: 2,
                ..record()
            };
            let store = single_reach_store(single);
            let log = MemLog::default();
            let mut writer = Client::open(store.clone(), log.clone()).unwrap();
            let read = writer.read::<ShardRecord>(key).unwrap();
            let held = log.held();
            log.fail.set(true);
            assert_eq!(
                writer.bump_bound(&read, binding).map(drop),
                Err(StoreError::Log),
                "{reach:?}: a commit whose watermark the log refuses yields no witness"
            );
            let item = store.0.borrow().current(&key).cloned().unwrap();
            assert_eq!(
                (item.version, ShardRecord::decode(&item.value).unwrap()),
                (
                    read.version().next().unwrap(),
                    ShardRecord {
                        attempts: 3,
                        binding: Some(binding),
                        ..single
                    }
                ),
                "{reach:?}: the write stands in the store"
            );
            assert!(
                log.held() == held,
                "{reach:?}: the log holds the watermark of the read"
            );
            log.fail.set(false);
            assert_eq!(
                writer.read::<ShardRecord>(key).map(drop),
                Err(StoreError::Withdrawn),
                "{reach:?}: the client reads nothing behind the failed log write"
            );
            assert_eq!(
                writer.bump_bound(&read, binding).map(drop),
                Err(StoreError::Withdrawn),
                "{reach:?}"
            );
            assert!(log.held() == held, "{reach:?}");
        }
    }

    /// Every distinct ordering of `events` in which each reconciler's first event, its read, precedes its second.
    fn permutations(
        events: &[usize],
        prefix: &mut Vec<usize>,
        used: &mut [bool; 6],
        out: &mut Vec<Vec<usize>>,
    ) {
        if prefix.len() == events.len() {
            out.push(prefix.clone());
            return;
        }
        let mut tried = Vec::new();
        for at in 0..events.len() {
            if used[at] || tried.contains(&events[at]) {
                continue;
            }
            tried.push(events[at]);
            used[at] = true;
            prefix.push(events[at]);
            permutations(events, prefix, used, out);
            prefix.pop();
            used[at] = false;
        }
    }
}
