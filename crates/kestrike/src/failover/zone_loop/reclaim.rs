//! The loop reclaims attachments for hosts outside the shard record's owner and standby roles: it ends a live attach,
//! requests the detach of an ended attach whose recorded pair is gone, marks the ended entry gone after two settled
//! listings omit its instance, and requests the detach of a gone entry's instance that a listing shows again.
//!
//! - END-NAMED: when `Reconciler::end_attach_bound` returns a witness that is `named`, `end` returns
//!   `Wait(Moved)` with `EndedNamed`. The tick's loss evidence takes only the ends that advance, and the shard's later
//!   steps wait for the next survey.
//! - DETACH-LISTED: `detach` requests a detach only with a fresh witness for the surveyed entry, a `Detachable` from
//!   `Reconciler::detachable` for an ended entry or a `Relisted` from `Reconciler::relisted` for a gone one
//!   (DETACH-RELISTED), and a listing, read in the same step, that shows the witness's instance. The witness is
//!   the surveyed entry's where it holds that entry's sequence number and its instance: the step's settle time
//!   is kept by the surveyed instance, so a witness that binds another waits `Moved`. The loop sends a
//!   repeat request at least `detach_settle_us` after its previous detach request for the same volume and instance,
//!   an unknown reply included. A listing that holds an unreadable identifier and omits the instance gives
//!   `Wait(Unlisted)`. Both witnesses read the directory's peers, and a live or paired host whose directory rows
//!   name the instance blocks both witnesses regardless of ownership.
//!   A tick that exhausts its budget skips the marked owner's `Detach` step.
//! - RELEASE-SETTLED: `release_attach` keeps the first whole survey listing that omits the instance and is taken at
//!   least `detach_settle_us` after this loop's last attach or detach request for the entry returned, and calls
//!   `Reconciler::release_attach` with it and a second such listing at least `detach_settle_us` after the first.
//!   The request's return time is the time of the first survey after the call that made it (REQUEST-RETURNED in
//!   `actuate`), which follows the return however long the call ran. When this loop holds no request time for the
//!   entry, `tick_us` after its first survey serves as the return: a call of an earlier run of the process that
//!   began before that survey has returned or reached its deadline by then, so a restart preserves or postpones
//!   the earliest release time. A kept first listing takes the time of the next survey, and the second listing its
//!   own survey's. The step keeps a first listing, and writes, only behind a listing of the volume read in the same
//!   call that omits the instance and parses whole: the one an attach or detach step of the call read, or one the
//!   release reads itself. A failed read waits `Unlisted`; a listing that shows the instance drops the kept listing
//!   and waits `Moved`.
//! - FLIP-FENCE: [`ZoneLoop::fence`] keeps the first clean listing of a displaced volume with no time. The start of
//!   the next survey gives it that survey's time (`Fencing::stamp`, reached from `ZoneLoop::returned`), which the
//!   caller reads behind the return of the call that kept the listing, so behind both of its reads, however long
//!   the keeping survey ran between its clock sample and its volume listing. The fence settles at a step whose
//!   listings are clean and whose survey's time is `detach_settle_us` or more behind that time; a survey's time
//!   precedes its own reads, so the reads of the two listings stand `detach_settle_us` or more apart. A kept
//!   listing with no time settles nothing, and each rule that drops a fence's first listing drops it with or
//!   without its time. `Reconciler::flip_to` checks the two times it is handed (FLIP-FENCE in
//!   `failover::reconcile`).
//! - SIGHTING-RESETS: [`ZoneLoop::forget_sighted`] drops a kept listing at each survey whose listing row of the volume
//!   shows the entry's instance, and the attach and detach steps drop it when their own listing of the volume shows
//!   the instance; a release later in that call waits `Moved`, and the next qualifying absence starts the pair
//!   again. A refused survey still applies sightings from rows the source read before refusal
//!   (`VolumeSource::sighted`, [`ZoneLoop::forget_seen`]). A survey with zero complete volume listings drops every
//!   kept listing ([`ZoneLoop::none_listed`]). When a step reports `Unlisted` for a volume, the step drops that
//!   volume's kept listings ([`ZoneLoop::unread`]). An unread answer can hold the instance, so an intervening
//!   sighting or unread answer resets the two-listing count for release.
//! - LAST-MARK: A listing within the last `detach_settle_us` blocks a mark or a fence-awaited gone write if it shows a
//!   marked host's instance or an unbound instance. The volume record the write replaces determines marked hosts and
//!   bindings.
//! - ATTACH-OUTSIDE-DESIRED-STATE at the owner's release step: the mark's two listings hold only instances that an
//!   attach or ended entry of the surveyed volume record binds, as `Reconciler::mark_deposed` asks of them, an
//!   entry that binds none taking the instance the directory lists for its host.
//! - FOREIGN-END: at the owner's fenced `End`, an unrecorded attachment raises `Reason::Foreign` before the
//!   deposition check, and the owner's entry stays live.
//! - END-SETTLED: the fenced `End` of a live entry goes out on a listing that shows the standby's instance
//!   (`standby_shown` in `failover::reconcile`). On a listing that shows neither that instance nor the one the end
//!   binds, it goes out only as the later of two such listings whose reads stand `detach_settle_us` or more apart,
//!   by the rule of FLIP-FENCE, and the two speak of one end: one volume, one entry, one instance, one target
//!   and one standby. `end` keeps the first, the newest listing of its call, with no time; the start of
//!   the next survey dates it (`Kept::date`, reached from `ZoneLoop::returned`); and the end goes out at the
//!   first step whose survey's time is `detach_settle_us` or more behind that date. A survey's time precedes its
//!   own reads, so two listings of one call are never the pair. Until then the step waits `Settling` and returns
//!   its write. The first listing is a kept listing of the entry's instance, so SIGHTING-RESETS drops it at a
//!   listing that shows that instance, at an unread answer and at a row that is no instance ID; it holds the
//!   end's identity and its date and gathers no other instance that a listing shows. The loop holds it by the
//!   shard, the active volume and the entry's sequence number, with the instance the end would bind, the target
//!   and the standby; `end` takes it as the first of its pair where each of them is the step's own
//!   (`ZoneLoop::first_of`) and keeps a first listing anew where one differs. Each survey drops it that reads
//!   another volume, entry, instance, target or standby, and each at which the nomination does not stand
//!   ([`ZoneLoop::ends_nominated`], by `fence_ends` as the step asks it), as where the standby's report ended
//!   the nomination. The survey itself drops it, so one whose actuation is discarded or never asked counts as
//!   well. A survey that reads no records of the shard drops it where the standby's report, read at that survey,
//!   holds no nomination of the listing's shard, volume and target, and keeps it where that report is unread; a
//!   survey whose plan holds the end back for a loss flip keeps it. `end` reads the clock ahead of its keep, as
//!   ahead of its write: behind a nomination that ran out inside the tick the step waits `Moved`, keeps no first
//!   listing and drops the one it held, and past the tick's end it waits `Overrun` and keeps none.
//!   `Reconciler::end_deposed_over` judges on the record its write replaces. It takes the sequence number of the
//!   entry and the instance that the two listings spoke of, and refuses `Stale` a listing that shows neither
//!   instance where the caller names no such pair or one of another entry or instance than its write ends and
//!   binds.
//! - RECORD-AFTER-LISTING: `detach` asks its listing first and its witness behind it, and the witness's one read
//!   of the volume's record (`Reconciler::deposition_read`, `detachable_read`, `relisted_read`) judges the step.
//!   Where that record holds the host's own entries or pairs otherwise than the survey did, compared whole, the
//!   plan of that host is old: the step sends nothing and waits `Moved`, or alarms `Fence` where the fence's wait
//!   is overdue, and the next survey reads it. The entries of other hosts are judged by that record alone: the
//!   witness of DETACH-LISTED stands on it, and `unrecorded` for a fenced owner with no mark and the write-back
//!   of `confirm_ends` ask it, so one read, no earlier than the listing, judges the listing. A listing that
//!   shows an instance that no entry of that record binds, and not the owner's, sends nothing and raises no
//!   alarm at this step. Between that read and the detach request the step asks no further listing, reads the
//!   record no second time and waits for nothing: it writes the shard record back where the entry's end is
//!   unconfirmed (`confirm_ends`) and spends its call. The request carries no condition on the record, so it
//!   does not see a write that lands in that span. It names the volume and the witness's instance and takes no
//!   other attachment, and the mark and the gone mark behind it judge their own listings on their own later
//!   reads. Each other step that judges a listing of its call holds the same order by its writer or needs none:
//!   the ends, the mark and the gone mark write by an exact-version replace of the record that judged their
//!   listings; the loss flip's fence compares the versions its witness read ahead of each detach and of the
//!   flip (FLIP-FENCE); `leftovers` asks its listing only for the instance of a witness whose facts no later
//!   write takes back, a retired record outside both slots; the standby's attach reads the volume record that
//!   admits its request behind its listing (`ZoneLoop::attach`); the replacement's attach reads its record
//!   again behind its listing and sends only where the version stands (`ZoneLoop::replacement_unmoved`); the
//!   census slot's release counts a listing of its call that shows the instance, and an answer of its call that
//!   was not read, as the survey's (`relists` in `zone_loop::plan`); and a designation over a standing standby
//!   waits where a later listing of its call omits the host (`ZoneLoop::designate`).
//!
//! The loop keeps request times and listings in process memory. It drops a listing when its shard reads another active
//! volume or leaves the directory. A loop that starts anew holds none and starts each pair of listings again.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::attachments::{ControlPlane, InstanceId, Peer, Unlisted};
use crate::failover::loss::{FenceMark, Phase, Request};
use crate::failover::reconcile::{
    Deposition, Displacement, Judged, Leftovers, Listing, ReconcileError, Settle, StandbyGate,
    UNREAD, bound as bound_instance, end_binds, fence_waits, foreign as other_shard,
    mark_successor, reclaims, shows_marked, standby_awaited, standby_shown, unrecorded as foreign,
};
use crate::failover::records::{
    AttachmentEvent, EventKind, Host, MAX_EVENTS, ShardRecord, VolumeId, VolumeRecord,
};
use crate::failover::retire::Target;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::actuate::{
    Budget, Reason, Reclaim, Tick, Verdict, lane, listing, lost, records,
};
use crate::failover::zone_loop::config::ZoneBounds;
use crate::failover::zone_loop::evidence::{ListedVolumeState, loss_run};
use crate::failover::zone_loop::observe::{HostView, ShardRecords, ZoneView};
use crate::failover::zone_loop::plan::{
    Step, end_hold_due, exit_hold_due, fence_ends, flip_awaits, hold_due, last_stated, marked,
    owner_serves, peers, pending, stated, takes_mark, withdraws,
};
use crate::failover::zone_loop::sources::{Attacher, DetachReply, ListedVolume, Witness};
use crate::net::ownership::Shard;
use crate::storage::store::{Key, Store, StoreError, Version, WatermarkLog};

/// The first qualifying listing that omits an ended entry's bound instance: the time of the next survey, `None`
/// until that survey starts, the bound instance, and every identifier the listing returned. With `ends` it is the
/// first listing of a live entry's fenced end (END-SETTLED), and `instance` the one that end would bind.
///
/// `shown` maps each instance that a later listing of the volume returned to the start time of the first survey
/// after the most recent listing that contained it. The time is `None` until that survey starts.
#[derive(Debug, Clone)]
pub(crate) struct Kept {
    at: Option<u64>,
    instance: InstanceId,
    ids: Vec<String>,
    shown: BTreeMap<InstanceId, Option<u64>>,
    attempt: Option<(Target, Host)>,
    ends: bool,
}

/// `Clean` distinguishes kept listings of the same volume and entry sequence number by shard.
pub(crate) type Clean = BTreeMap<(Shard, VolumeId, u32), Kept>;

pub(crate) type Confirmed = BTreeSet<(Shard, VolumeId, u32)>;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Retry {
    pub(super) failed: u64,
    pub(super) listed_us: u64,
}

pub(crate) type Retried = BTreeMap<(Shard, VolumeId), Retry>;

/// A displaced host's entry under one tenure of its shard record: the shard, the target, the volume and the entry's
/// sequence number.
pub(crate) type Waiting = (Shard, Target, VolumeId, u32);

pub(crate) type Deposing = BTreeMap<Waiting, Sent>;

pub(crate) type Nominated = BTreeMap<Waiting, (u64, bool)>;

pub(super) const NO_ENTRY: u32 = u32::MAX;

fn waiting(record: &ShardRecord, seq: u32) -> Waiting {
    (record.shard, Target::of(record), record.active, seq)
}

fn unread(view: &ZoneView, shard: Shard) -> bool {
    let mut listed = view.shards.iter().filter(|held| held.shard == shard);
    listed.any(|held| !matches!(held.records, Ok(Some(_))))
}

/// The loop records `at_us` with `Budget::behind` after `detach` returns.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sent {
    pub(super) at_us: u64,
    pub(super) returned_us: Option<u64>,
    pub(super) undated: bool,
}

impl Sent {
    pub(super) fn returned_at(&mut self, now_us: u64) -> u64 {
        if std::mem::take(&mut self.undated) {
            self.at_us = self.at_us.max(now_us);
        }
        *self.returned_us.get_or_insert(now_us.max(self.at_us))
    }
}

/// The detach requests by volume and instance. [`ZoneLoop::actuate`] drops one once a survey falls
/// `detach_settle_us` after its return, which is later than the last call the repeat spacing withholds.
pub(crate) type Detached = BTreeMap<(VolumeId, InstanceId), Sent>;

/// The shard and the `now_us` of the loop's last detach request for each volume and instance whose `Detach` step
/// the plan holds, for each whose survey lists the shard and reads no records of it or no whole listing of
/// the volume, and, for `detach_settle_us + attach_stuck_us` after the request, for each whose shard the
/// directory omits (CALL-ROTATION in `zone_loop::actuate`). It outlasts the request's settle time, a listing
/// that fails to read and each survey that omits the shard less than `attach_stuck_us` after that settle
/// time, so a detach that is due again takes its turn by its last request.
pub(crate) type DetachTurns = BTreeMap<(VolumeId, InstanceId), (Shard, u64, Sent)>;

#[derive(Debug, Clone)]
pub(crate) struct Fencing {
    witness: Displacement,
    from_us: Option<u64>,
    last: Option<Sent>,
    /// The first clean listing: the time of the next survey, `None` until that survey starts, and every identifier
    /// the listing returned.
    kept: Option<(Option<u64>, Vec<String>)>,
    sent: BTreeMap<InstanceId, u64>,
    evidence: Option<Target>,
    bar_due: bool,
    origin: u64,
    inherited: bool,
    restarted: bool,
    pending: bool,
    earlier: Vec<InstanceId>,
    left: Vec<Host>,
}

impl Fencing {
    fn of(witness: &Displacement, made_us: u64, inherited: bool) -> Self {
        Self {
            witness: witness.clone(),
            from_us: None,
            last: None,
            kept: None,
            sent: BTreeMap::new(),
            evidence: None,
            bar_due: false,
            origin: made_us,
            inherited,
            restarted: false,
            pending: true,
            earlier: Vec::new(),
            left: Vec::new(),
        }
    }

    fn reach(&mut self, at: u64) {
        if self.last.is_none() {
            self.from_us.get_or_insert(at);
        }
    }

    fn fences(&self, witness: &Displacement) -> bool {
        self.witness.fences_as(witness)
    }

    fn renewed(&self, witness: &Displacement, made_us: u64, inherited: bool) -> Self {
        let attempt = |held: &Displacement| (held.request(), held.attempt(), held.volume());
        match attempt(&self.witness) == attempt(witness) {
            true => {
                let (earlier, left) = self.shed_by(witness);
                Self {
                    witness: witness.clone(),
                    kept: None,
                    earlier,
                    left,
                    ..self.clone()
                }
            }
            false => Self::of(witness, made_us, inherited),
        }
    }

    fn shed_by(&self, witness: &Displacement) -> (Vec<InstanceId>, Vec<Host>) {
        if self.witness.shard_version() != witness.shard_version() {
            return (Vec::new(), Vec::new());
        }
        let known = (self.earlier.iter().copied()).chain(self.witness.instances());
        let mut shed: Vec<InstanceId> = known
            .filter(|held| witness.bound(held.as_str()).is_none())
            .collect();
        shed.sort_unstable();
        shed.dedup();
        let hosts = (self.left.iter()).chain(self.witness.hosts()).copied();
        let mut left: Vec<Host> = hosts.filter(|&host| !witness.attached(host)).collect();
        left.sort_unstable();
        left.dedup();
        (shed, left)
    }

    fn outlived(&self, tick: &Tick<'_>) -> Vec<InstanceId> {
        let mut kept = self.earlier.clone();
        kept.extend(stated_by(tick, |host| self.left.contains(&host)));
        kept
    }

    /// Whether `fence_us` (`ZoneBounds::fence_us`) has elapsed at `at` since the fence's start, which is no earlier
    /// than `floor`.
    fn overdue(&self, floor: u64, fence_us: u64, at: u64) -> bool {
        let from = self.from_us.map(|from| from.max(floor));
        from.is_some_and(|from| at.saturating_sub(from) >= fence_us)
    }

    /// At a survey's start: raises a pending origin to a tick behind `now_us`, stamps the last request's return
    /// (REQUEST-RETURNED), from which a fence with no start counts its overdue bound, and gives a kept first listing
    /// that has no time `now_us`.
    pub(super) fn stamp(&mut self, now_us: u64, tick_us: u64) {
        if std::mem::take(&mut self.pending) {
            self.origin = self.origin.max(now_us.saturating_add(tick_us));
        }
        if let Some(last) = &mut self.last {
            let returned = last.returned_at(now_us);
            self.from_us.get_or_insert(returned);
        }
        if let Some((at, _)) = &mut self.kept {
            at.get_or_insert(now_us);
        }
    }

    /// The fence's displaced volume where `held`, a survey's records of its shard, names another active volume in
    /// its place: a flip displaced it, whichever reconciler wrote that flip.
    pub(super) fn superseded(&self, held: &ShardRecords) -> Option<VolumeId> {
        let volume = self.witness.volume();
        (held.record.active != volume).then_some(volume)
    }

    /// Whether `held`, a survey's records of the fence's shard, still holds its witness's flip: the witness's
    /// displaced volume active and a pending receipt of the witness's request and attempt that records the
    /// witness's spare as created, the comparison `Reconciler::flip_to` makes.
    pub(super) fn stands(&self, held: &ShardRecords) -> bool {
        let witness = &self.witness;
        let receipt =
            pending(held).map(|receipt| (receipt.request, receipt.attempt, receipt.phase));
        let created = Phase::Created(witness.spare().0);
        let attempt = (witness.request(), witness.attempt(), created);
        held.record.active == witness.volume() && receipt == Some(attempt)
    }

    pub(super) fn abandoned(&self, held: &ShardRecords) -> Option<(Request, VolumeId)> {
        let entry = (self.witness.request(), self.witness.volume());
        (!self.sent.is_empty() && serves(entry, held)).then_some(entry)
    }
}

pub(super) fn serves((request, volume): (Request, VolumeId), held: &ShardRecords) -> bool {
    let pending = pending(held).map(|receipt| receipt.request);
    held.record.active == volume && pending == Some(request)
}

pub(crate) type Fences = BTreeMap<Shard, Fencing>;

pub(crate) type Unfenced = BTreeMap<Shard, VolumeId>;

#[derive(Debug, Clone)]
pub(crate) struct Attempted {
    receipt: Option<Version>,
    fence: AttemptFence,
    next: u32,
    volume: VolumeId,
    read: u32,
    shed: AttemptFence,
    bound: BTreeMap<InstanceId, Bound>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttemptFence {
    Unnamed,
    Awaits,
    Ending,
    Over(u64),
}

#[derive(Debug, Clone, Copy)]
struct Bound {
    closed: Option<u32>,
    open: Option<u32>,
    fence: AttemptFence,
}

impl AttemptFence {
    fn dated(last: Option<Self>, now_us: u64) -> Self {
        match last {
            Some(Self::Ending) => Self::Over(now_us),
            Some(over @ Self::Over(_)) => over,
            Some(Self::Awaits | Self::Unnamed) | None => Self::Ending,
        }
    }

    fn reaches(self, surveyed_us: u64, settle_us: u64) -> bool {
        match self {
            Self::Unnamed | Self::Awaits => false,
            Self::Ending => true,
            Self::Over(at) => surveyed_us.saturating_sub(at) < settle_us,
        }
    }
}

fn attempted(held: &ShardRecords) -> bool {
    pending(held).is_some_and(|receipt| receipt.attempt > 1 || receipt.phase.volume().is_some())
}

pub(crate) type Attempts = BTreeMap<Shard, Attempted>;

pub(crate) type Abandoned = BTreeMap<Shard, (Request, VolumeId)>;

#[derive(Debug)]
pub(super) enum Fenced {
    Stop(Verdict),
    /// A listing shows an instance the witness binds beside a readable one it does not bind.
    Mixed,
    Contradicted {
        sighted: bool,
    },
    Listed {
        due: Vec<InstanceId>,
        overdue: bool,
        idle: Reason,
    },
    Settled {
        first: (u64, Vec<String>),
        second: (u64, Vec<String>),
        timing: Settle,
    },
}

pub(crate) type Fresh = BTreeMap<VolumeId, Vec<Vec<String>>>;

fn waited(records: &ShardRecords, host: Host) -> bool {
    let (record, volume) = (&records.record, &records.active);
    takes_mark(records, host)
        || other_shard(volume, record.shard)
        || fence_waits(volume, record.owner, host)
}

/// `volumes` tracks volumes whose records an in-flight write can still replace.
#[derive(Debug, Default)]
pub(crate) struct Doubts {
    pub(super) volumes: BTreeSet<VolumeId>,
    read: BTreeSet<Shard>,
}

/// Each mark pairs a host on a volume with the instance that host's ended entry binds.
pub(crate) type Marks = BTreeSet<(VolumeId, Host, InstanceId)>;

fn marks_of(held: &VolumeRecord) -> impl Iterator<Item = (VolumeId, Host, InstanceId)> + '_ {
    held.events.iter().filter_map(|event| {
        let (_, bound) = held.marked(event.host)?;
        Some((held.volume, event.host, bound))
    })
}

pub(super) fn seen(fresh: &Fresh, volume: VolumeId) -> impl Iterator<Item = &String> + Clone {
    fresh.get(&volume).into_iter().flatten().flatten()
}

fn accounted(witness: &Displacement, id: &str) -> bool {
    witness.bound(id).is_some() || witness.contradicted(id)
}

fn sighted_by(witness: &Displacement, stated: &[InstanceId], id: &str) -> bool {
    accounted(witness, id) || witness.stated(id) || stated.iter().any(|held| held.as_str() == id)
}

fn stated_by(tick: &Tick<'_>, displaced: impl Fn(Host) -> bool) -> Vec<InstanceId> {
    let stated = |view: &HostView| {
        let instance = view.stated.or(view.last_stated)?;
        displaced(view.entry.host).then_some(instance)
    };
    tick.view.hosts.iter().filter_map(stated).collect()
}

pub(super) fn rows_of(view: &ZoneView, volume: VolumeId) -> impl Iterator<Item = &String> + Clone {
    let listed = (view.volumes.iter().flatten())
        .filter(move |row| row.volume == volume)
        .flat_map(|row| &row.attachments);
    let refused = (view.sighted.iter()).filter(move |(at, _)| *at == volume);
    listed.chain(refused.flat_map(|(_, ids)| ids))
}

pub(super) fn relisted_steps(tick: &Tick<'_>) -> Vec<Step> {
    let mut steps = Vec::new();
    for view in &tick.ordered {
        let Ok(Some(held)) = &view.records else {
            continue;
        };
        let (shard, held) = (view.shard, &held.active);
        let volume = held.volume;
        let mut behind = tick
            .marks
            .iter()
            .copied()
            .filter(|&(of, ..)| of == volume)
            .peekable();
        let read = tick.fresh.contains_key(&volume) || behind.peek().is_some();
        if other_shard(held, shard) || !read {
            continue;
        }
        let marks: Marks = marks_of(held).chain(behind).collect();
        let rows = rows_of(tick.view, volume).chain(seen(&tick.fresh, volume));
        let shown = |&(.., bound): &(VolumeId, Host, InstanceId)| {
            rows.clone().any(|id| id == bound.as_str())
        };
        let hosts = marks.into_iter().filter(shown);
        steps.extend(hosts.map(|(_, host, _)| Step::Detach { shard, host }));
    }
    steps
}

pub(super) fn sighted<'a>(tick: &'a Tick<'_>, volume: VolumeId) -> impl Iterator<Item = &'a str> {
    let rows = (tick.view.volumes.as_ref().ok().into_iter().flatten())
        .filter(move |row| row.volume == volume);
    let unread = (rows.clone())
        .filter(|row| row.condition.state == ListedVolumeState::InUse && row.attachments.is_empty())
        .map(|_| "");
    let listed = rows.flat_map(|row| row.attachments.iter().map(String::as_str));
    let refused = (tick.view.sighted.iter())
        .filter(move |(at, _)| *at == volume)
        .flat_map(|(_, ids)| ids.iter().map(String::as_str));
    let fresh = seen(&tick.fresh, volume).map(String::as_str);
    fresh.chain(listed).chain(unread).chain(refused)
}

/// `sights` treats an unreadable entry as a sighting because the entry could represent the displaced owner's
/// relisting.
pub(super) fn sights(tick: &Tick<'_>, witness: &Displacement) -> bool {
    let stated = stated_by(tick, |host| witness.attached(host));
    let invalidates = |id: &str| InstanceId::new(id).is_none() || sighted_by(witness, &stated, id);
    sighted(tick, witness.volume()).any(invalidates)
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    /// SIGHTING-RESETS over a survey's whole listing, `rows`: [`Self::forget_seen`] of each row's attachment
    /// entries. For an `InUse` row with no attachment record, one empty entry represents an attachment with an
    /// unknown instance. If the listing omits a volume watched by a fence or a kept listing, [`Self::unread`] marks
    /// that volume unread (LISTED-VOLUME).
    pub(super) fn forget_sighted(&mut self, rows: &[ListedVolume]) {
        let unread = [String::new()];
        let seen = rows.iter().map(|row| {
            let held =
                row.condition.state == ListedVolumeState::InUse && row.attachments.is_empty();
            (
                row.volume,
                if held {
                    &unread[..]
                } else {
                    &row.attachments[..]
                },
            )
        });
        self.forget_seen(seen);
        let listed: BTreeSet<VolumeId> = rows.iter().map(|row| row.volume).collect();
        let kept = self.clean.keys().map(|&(_, volume, _)| volume);
        let fenced = self.fences.values().map(|fencing| fencing.witness.volume());
        let watched: BTreeSet<VolumeId> = kept.chain(fenced).collect();
        for volume in watched.difference(&listed) {
            self.unread(*volume);
        }
    }

    /// Within a volume, a matching attachment ID invalidates the corresponding `clean` entry, and an attachment ID
    /// that `InstanceId::new` rejects invalidates every `clean` entry for that volume. Any attachment ID of a fence's
    /// volume clears `fencing.kept`. `seen` comes from the survey's whole listing (`Self::forget_sighted`) or from the
    /// rows read before a refused listing (`VolumeSource::sighted`).
    pub(super) fn forget_seen<'a>(
        &mut self,
        seen: impl Iterator<Item = (VolumeId, &'a [String])> + Clone,
    ) {
        let of = |volume: VolumeId| (seen.clone()).filter(move |(at, _)| *at == volume);
        self.clean
            .retain(|(_, volume, _), kept| of(*volume).all(|(_, ids)| kept.stands(ids)));
        for fencing in self.fences.values_mut() {
            if of(fencing.witness.volume()).any(|(_, ids)| !ids.is_empty()) {
                fencing.kept = None;
            }
        }
    }

    /// A step's `Unlisted` result for `volume` discards the kept listings of `volume`'s entries and the first listing
    /// of each fence of `volume`.
    pub(super) fn unread(&mut self, volume: VolumeId) {
        self.unread_now.insert(volume);
        self.clean.retain(|(_, held, _), _| *held != volume);
        let fenced = self.fences.values_mut();
        let fenced = fenced.filter(|fencing| fencing.witness.volume() == volume);
        fenced.for_each(|fencing| fencing.kept = None);
    }

    /// A survey with zero complete volume listings discards every kept listing and the first listing of every fence.
    pub(super) fn none_listed(&mut self) {
        self.clean.clear();
        self.fences
            .values_mut()
            .for_each(|fencing| fencing.kept = None);
    }

    pub(super) fn keep_attempts(&mut self, view: &ZoneView, now_us: u64) {
        let tick_us = self.bounds.config().tick_us;
        let listed: BTreeSet<Shard> = view.shards.iter().map(|held| held.shard).collect();
        self.attempts.retain(|shard, _| listed.contains(shard));
        for held in &view.shards {
            let Ok(Some(records)) = &held.records else {
                continue;
            };
            let last = self.attempts.remove(&held.shard);
            let receipt = records.receipt_version;
            let fence = match attempted(records) {
                false => AttemptFence::Unnamed,
                true if flip_awaits(records) => AttemptFence::Awaits,
                true => {
                    let last = last.as_ref().filter(|last| last.receipt == receipt);
                    AttemptFence::dated(last.map(|last| last.fence), now_us)
                }
            };
            let stamped = last.as_ref().is_none_or(|last| last.fence != fence);
            let next = match last.as_ref().filter(|_| !stamped) {
                Some(last) => last.next,
                None => records.active.next,
            };
            let (shed, bound) = self.keep_bound(view, &records.active, last.as_ref(), now_us);
            let attempt = Attempted {
                receipt,
                fence,
                next,
                volume: records.active.volume,
                read: records.active.next,
                shed,
                bound,
            };
            self.attempts.insert(held.shard, attempt);
            let returned_us = match fence {
                AttemptFence::Ending => None,
                AttemptFence::Over(_) if stamped => Some(now_us.saturating_add(tick_us)),
                AttemptFence::Unnamed | AttemptFence::Awaits | AttemptFence::Over(_) => continue,
            };
            let volume = records.record.active;
            let ended = |event: &&AttachmentEvent| event.kind == EventKind::Ended;
            for entry in records.active.events.iter().filter(ended) {
                self.clean.remove(&(held.shard, volume, entry.seq));
                let dated = Sent {
                    at_us: now_us,
                    returned_us: None,
                    undated: false,
                };
                let requested = self.request(volume, entry.seq, held.shard, (now_us, dated));
                requested.returned_us = returned_us;
            }
        }
    }

    fn keep_bound(
        &self,
        view: &ZoneView,
        held: &VolumeRecord,
        last: Option<&Attempted>,
        now_us: u64,
    ) -> (AttemptFence, BTreeMap<InstanceId, Bound>) {
        let last = last.filter(|last| last.volume == held.volume);
        let read = last.map_or(0, |last| last.read);
        let unseen = (read..held.next).any(|seq| held.event(seq).is_none());
        let shed = match last.map_or(AttemptFence::Unnamed, |last| last.shed) {
            _ if unseen => AttemptFence::Ending,
            AttemptFence::Unnamed => AttemptFence::Unnamed,
            shed => AttemptFence::dated(Some(shed), now_us),
        };
        let rows: BTreeSet<&str> = rows_of(view, held.volume).map(String::as_str).collect();
        let whole = view.listing(held.volume).is_some();
        let seen = (last.into_iter()).flat_map(|last| last.bound.keys().copied());
        let bound = held.events.iter().filter_map(|event| event.instance);
        let instances: BTreeSet<InstanceId> = bound.chain(seen).collect();
        let kept = instances.into_iter().filter_map(|instance| {
            let newest = |gone: bool| {
                let mut events = held
                    .events
                    .iter()
                    .filter(|event| event.instance == Some(instance));
                let event = events.rfind(|event| (event.kind == EventKind::Gone) == gone)?;
                Some(event.seq)
            };
            let prior = last.and_then(|last| last.bound.get(&instance));
            let (open, gone) = (newest(false), newest(true));
            let ended = prior.and_then(|prior| prior.open.filter(|_| prior.open != open));
            let closed = gone.max(ended).max(prior.and_then(|prior| prior.closed));
            let shown = rows.contains(instance.as_str());
            let stands = |prior: &&Bound| {
                prior.closed == closed
                    && match open {
                        Some(_) => prior.open == open || (whole && !shown),
                        None => !shown,
                    }
            };
            let fence = match prior.filter(stands).map(|prior| prior.fence) {
                _ if closed.is_none() => AttemptFence::Unnamed,
                Some(AttemptFence::Ending) if open.is_none() && !whole => AttemptFence::Ending,
                fence => AttemptFence::dated(fence, now_us),
            };
            let kept = open.or(gone).is_some() || fence.reaches(now_us, self.settled_us());
            kept.then_some((
                instance,
                Bound {
                    closed,
                    open,
                    fence,
                },
            ))
        });
        (shed, kept.collect())
    }

    pub(super) fn detach_reaches(
        &self,
        tick: &Tick<'_>,
        shard: Shard,
        instance: InstanceId,
        entry: Option<u32>,
    ) -> bool {
        let Some(attempted) = self.attempts.get(&shard) else {
            return true;
        };
        let settle_us = self.settled_us();
        let reaches = |fence: AttemptFence| fence.reaches(tick.surveyed_us, settle_us);
        let bound = attempted.bound.get(&instance).map(|bound| bound.fence);
        let bound = bound.unwrap_or(AttemptFence::Unnamed);
        let own = match entry {
            Some(seq) => seq < attempted.next && reaches(attempted.fence),
            None if [bound, attempted.shed] == [AttemptFence::Unnamed; 2] => {
                attempted.fence == AttemptFence::Ending
            }
            None => reaches(attempted.shed) || reaches(attempted.fence),
        };
        own || reaches(bound)
    }

    pub(super) fn unnamed(&mut self, named: &BTreeSet<Shard>) {
        let dropped = (self.fences.iter()).filter(|(shard, _)| !named.contains(shard));
        let dropped: Vec<(Shard, VolumeId)> = dropped
            .map(|(shard, fencing)| (*shard, fencing.witness.volume()))
            .collect();
        self.unfenced.extend(dropped);
        self.fences.retain(|shard, _| named.contains(shard));
        self.clean.retain(|(shard, ..), _| named.contains(shard));
    }

    pub(super) fn saw(&mut self, fresh: &mut Fresh, volume: VolumeId, ids: &[String]) {
        self.clean
            .retain(|(_, held, _), kept| *held != volume || kept.stands(ids));
        if !ids.is_empty() {
            let fenced = self.fences.values_mut();
            let sighted = fenced.filter(|fencing| fencing.witness.volume() == volume);
            sighted.for_each(|fencing| fencing.kept = None);
        }
        fresh.entry(volume).or_default().push(ids.to_vec());
    }

    /// END-BINDS: the instance the end of `host`'s entry `seq` binds to it, `None` for an entry that binds its
    /// own. An entry that binds none ends with the instance the directory lists for its host, in the row the
    /// survey read. Across a chain of admitted directories, every row for a given host names the same instance
    /// (ONE-IDENTITY in `zone_loop::directory`). Where the directory lists no entry for the host, or an attach or ended entry of
    /// the surveyed record binds the instance it lists (`end_binds`), the end has no instance to bind. The plan
    /// decides that from the same directory and record, plans no `End` for such an entry (`Zone::ends`) and names
    /// its host in `Plan::refused` (`Zone::refused`). A step that is handed one all the same alarms `Binding` on
    /// its `End` of the host and writes nothing, and the entry stays live as it was.
    ///
    /// # Errors
    ///
    /// The step's verdict where it binds nothing and ends nothing.
    fn binding(
        view: &ZoneView,
        held: &VolumeRecord,
        host: Host,
        seq: u32,
    ) -> Result<Option<InstanceId>, Verdict> {
        if held
            .event(seq)
            .is_some_and(|event| event.instance.is_some())
        {
            return Ok(None);
        }
        let Some(row) = view.directory.host(host) else {
            return Err(Verdict::Alarm(Reason::Binding));
        };
        if end_binds(held, host, row.instance).is_none() {
            return Err(Verdict::Alarm(Reason::Binding));
        }
        Ok(Some(row.instance))
    }

    /// `newest` returns the last listing of `volume` that a step of this call read, or else the survey's listing. It
    /// returns `None` when `unread_now` holds `volume` or an identifier fails [`InstanceId::new`].
    pub(super) fn newest<'t>(&self, tick: &'t Tick<'_>, volume: VolumeId) -> Option<&'t [String]> {
        let read = tick.fresh.get(&volume).and_then(|read| read.last());
        let newest = match read {
            _ if self.unread_now.contains(&volume) => None,
            Some(read) => Some(&read[..]),
            None => listing(tick.view, volume),
        };
        newest.filter(|ids| ids.iter().all(|id| InstanceId::new(id).is_some()))
    }

    fn standby_view<'a>(tick: &Tick<'a>, record: &ShardRecord) -> Option<&'a HostView> {
        let mut views = tick.view.hosts.iter();
        views.find(|view| Some(view.entry.host) == record.standby)
    }

    /// END-SETTLED: the first listing that the loop holds for the fenced end of `entry`, where that listing
    /// speaks of the same end as the step does: the entry by the store's key of shard, volume and sequence
    /// number, `own`, the instance the end would bind, and `attempt`, the target and the standby.
    fn first_of(
        &self,
        entry: (Shard, VolumeId, u32),
        own: InstanceId,
        attempt: (Target, Host),
    ) -> Option<&Kept> {
        let kept = self.clean.get(&entry);
        kept.filter(|kept| kept.ends && kept.attempt == Some(attempt) && kept.instance == own)
    }

    /// END-SETTLED at a survey: drops the first listing of each fenced end that the survey reads as another
    /// end than the one the listing was kept for, or whose nomination does not stand at the survey. With the
    /// shard's records read, the listing stays where the record names the listing's volume, target and standby,
    /// the entry is its host's live one, the end would bind the listing's instance (the entry's own, or for an
    /// entry that binds none the directory's row as `end` takes it), and the nomination stands as `end` asks it
    /// at its step (`fence_ends` with no time behind the survey). A survey that reads no records of the listing's
    /// shard drops it where it read the listing's standby's report and that report holds no nomination of the
    /// listing's shard, volume and target (`withdraws`), and keeps it where that report is unread. A survey whose
    /// plan holds the end back for the loss flip keeps it, and a survey whose plan is not carried out judges as
    /// one that is.
    pub(super) fn ends_nominated(&mut self, view: &ZoneView, silent: &BTreeSet<Shard>) {
        let bounds = &self.bounds;
        self.clean.retain(|&(shard, volume, seq), kept| {
            let Some((target, standby)) = kept.attempt.filter(|_| kept.ends) else {
                return true;
            };
            let named = |seen: &&HostView| seen.entry.host == standby;
            let standby = view.hosts.iter().find(named);
            let Some(held) = records(view, shard) else {
                return !standby.is_some_and(|seen| withdraws(seen, (shard, volume, target)));
            };
            let record = &held.record;
            let named = standby.map(|seen| seen.entry.host);
            let same =
                record.active == volume && Target::of(record) == target && record.standby == named;
            let event = held.active.event(seq);
            let live = event.filter(|event| held.active.live(event.host) == Some(seq));
            let binds = |event: &AttachmentEvent| {
                let row = || view.directory.host(event.host).map(|row| row.instance);
                let lookup = || row().filter(|row| !bound_instance(&held.active, *row));
                event.instance.or_else(lookup) == Some(kept.instance)
            };
            let stands = |(event, standby): (&AttachmentEvent, &HostView)| {
                let silent = silent.contains(&shard);
                binds(event) && fence_ends(bounds, view, (standby, silent), held, event.host, 0)
            };
            same && live.zip(standby).is_some_and(stands)
        });
    }

    /// When `Self::binding` returns `Ok(Some(_))` and [`Self::shown`] returns `None`, `end` returns `Wait(Unlisted)`.
    /// `end` returns `Alarm(Binding)` where `Reconciler::end_attach_bound` returns `RowUnlisted`.
    pub(super) fn end(
        &mut self,
        gate: &StandbyGate,
        tick: &mut Tick<'_>,
        (shard, host): (Shard, Host),
        fenced: bool,
        budget: &mut Budget<'_>,
    ) -> (Verdict, Option<Reclaim>) {
        let Some(records) = records(tick.view, shard) else {
            return (Verdict::Wait(Reason::Unreported), None);
        };
        let volume = records.record.active;
        let Some(seq) = records.active.live(host) else {
            return (Verdict::Wait(Reason::Moved), None);
        };
        if fenced {
            let record = records.record;
            let standby = Self::standby_view(tick, &record);
            let held = &records.active;
            let bound = held.event(seq).and_then(|event| event.instance);
            let row = tick.view.directory.host(host).map(|row| row.instance);
            let lookup = match (bound, row) {
                (Some(_), _) => None,
                (None, Some(row)) if !bound_instance(held, row) => Some(row),
                (None, _) => return (Verdict::Alarm(Reason::Binding), None),
            };
            // At actuation, `nominated` adds `elapsed_us` (time since the survey) to the recovery attempt's
            // reported age.
            let silent = tick.silent.contains(&shard);
            let stands = |bounds: &ZoneBounds, at_us: u64| {
                let elapsed_us = at_us.checked_sub(tick.surveyed_us);
                let aged = |(view, elapsed_us)| {
                    fence_ends(bounds, tick.view, (view, silent), records, host, elapsed_us)
                };
                standby.zip(elapsed_us).is_some_and(aged)
            };
            if !stands(&self.bounds, tick.now_us) {
                self.clean.remove(&(shard, volume, seq));
                budget.return_write();
                return (Verdict::Wait(Reason::Moved), None);
            }
            let peers = tick.view.directory.peers();
            let surveyed = listing(tick.view, volume).unwrap_or(UNREAD);
            let sighted = seen(&tick.fresh, volume);
            if foreign(held, &peers, sighted.chain(surveyed)) {
                return (Verdict::Alarm(Reason::Foreign), None);
            }
            let Some(newest) = self.newest(tick, volume) else {
                return (Verdict::Wait(Reason::Unlisted), None);
            };
            // The fenced End requires `newest` to contain every identifier the survey or an earlier listing of
            // this call showed.
            let earlier = seen(&tick.fresh, volume).chain(surveyed);
            if earlier.into_iter().any(|id| !newest.contains(id)) {
                budget.return_write();
                return (Verdict::Wait(Reason::Moved), None);
            }
            let stated = stated(&tick.view.hosts);
            let held_by = last_stated(&tick.view.hosts);
            let witness = match self.deposed(gate, tick, &record, host, &peers, &held_by) {
                Ok((witness, _)) => witness,
                Err(verdict) => return (verdict, None),
            };
            // END-SETTLED: a listing that shows neither the standby's instance nor the one this end binds ends
            // the attach as the later of two such listings alone, which speak of this entry, this instance,
            // this target and this standby.
            let unshown = !standby_shown(held, witness.standby(), &peers, newest, &stated);
            let own = bound.or(lookup);
            let absent = own.filter(|own| newest.iter().all(|id| id != own.as_str()));
            let settled = match absent.filter(|_| unshown) {
                Some(own) => {
                    let attempt = (Target::of(&record), witness.standby());
                    let entry = (shard, volume, seq);
                    let settle_us = self.bounds.config().detach_settle_us;
                    let first = self.first_of(entry, own, attempt);
                    let dated = first.and_then(|first| first.at);
                    let waits =
                        dated.is_none_or(|at| tick.surveyed_us.saturating_sub(at) < settle_us);
                    if waits {
                        // The waiting step asks the nomination by the clock ahead of its keep, as the write
                        // asks it ahead of the write: a listing read behind a nomination that has run out is
                        // no first listing, and one kept earlier goes with it.
                        let kept = first.is_some();
                        let reason = match budget.in_tick() {
                            Ok(at_us) if stands(&self.bounds, at_us) => Reason::Settling,
                            Ok(_) => Reason::Moved,
                            Err(reason) => return (Verdict::Wait(reason), None),
                        };
                        if reason == Reason::Moved {
                            self.clean.remove(&entry);
                        } else if !kept {
                            let first = Kept {
                                at: None,
                                instance: own,
                                ids: newest.to_vec(),
                                shown: BTreeMap::new(),
                                attempt: Some(attempt),
                                ends: true,
                            };
                            self.clean.insert(entry, first);
                        }
                        budget.return_write();
                        return (Verdict::Wait(reason), None);
                    }
                    Some((seq, own))
                }
                None => None,
            };
            let mut refused = None;
            let mut last = || {
                refused = match budget.in_tick() {
                    Ok(at_us) if stands(&self.bounds, at_us) => None,
                    Ok(_) => Some(Reason::Moved),
                    Err(reason) => Some(reason),
                };
                refused.is_none()
            };
            let said = (&stated[..], &held_by[..]);
            let ended = (self.reconciler).end_deposed_over(
                gate,
                &witness,
                lookup,
                (&peers, newest, settled),
                said,
                &mut last,
            );
            if let Some(reason) = refused {
                if reason == Reason::Moved {
                    self.clean.remove(&(shard, volume, seq));
                    budget.return_write();
                }
                return (Verdict::Wait(reason), None);
            }
            let ended = ended.map_err(|error| match error {
                ReconcileError::RowMismatch => self.mismatched(),
                ReconcileError::RowUnlisted => {
                    self.telemetry.events.failed(error);
                    Verdict::Alarm(Reason::Binding)
                }
                error => self.doubted(volume, error),
            });
            return match ended {
                Ok(()) => {
                    self.clean.remove(&(shard, volume, seq));
                    self.confirmed.insert((shard, volume, seq));
                    if host != record.owner {
                        tick.ended.insert((shard, host));
                    }
                    (Verdict::Advance, Some(Reclaim::Ended))
                }
                Err(verdict) => (verdict, None),
            };
        }
        let lookup = match Self::binding(tick.view, &records.active, host, seq) {
            Ok(lookup) => lookup,
            Err(verdict) => return (verdict, None),
        };
        let (rows, listed, stated) = match lookup {
            None => (Vec::new(), Vec::new(), Vec::new()),
            Some(_) => {
                let Some(listed) = self.shown(tick, volume) else {
                    self.unread(volume);
                    return (Verdict::Wait(Reason::Unlisted), None);
                };
                let rows = peers(tick.view.directory.hosts().iter());
                let stated = stated(&tick.view.hosts);
                (rows, listed, stated)
            }
        };
        let served = owner_serves(tick.view, records);
        let judged = match (served, records.active.enrolled(host)) {
            (true, _) => Judged::Served(Target::of(&records.record)),
            (false, None) => Judged::Unpaired,
            (false, Some(_)) => Judged::Exempt,
        };
        let zone = self.bounds.config().zone;
        let ended = (self.reconciler).end_attach_bound(
            gate, zone, shard, volume, host, seq, &rows, &listed, &stated, judged,
        );
        if ended.is_ok() {
            self.confirmed.insert((shard, volume, seq));
        }
        match ended {
            Ok(ended) if ended.named() => (Verdict::Wait(Reason::Moved), Some(Reclaim::EndedNamed)),
            Ok(_) => {
                tick.ended.insert((shard, host));
                (Verdict::Advance, Some(Reclaim::Ended))
            }
            Err(ReconcileError::Conflict) => {
                self.telemetry.events.failed(ReconcileError::Conflict);
                let record = match self.reconciler.read::<ShardRecord>(Key::Shard(shard)) {
                    Ok(read) => *read.value(),
                    Err(error) => match self.failed(error.into()) {
                        Verdict::Alarm(reason) => return (Verdict::Alarm(reason), None),
                        _ => return (Verdict::Wait(Reason::Moved), None),
                    },
                };
                let refusal = if record.owner == host {
                    Some(Reclaim::RefusedOwner)
                } else if record.standby == Some(host) {
                    Some(Reclaim::RefusedStandby)
                } else {
                    None
                };
                (Verdict::Wait(Reason::Moved), refusal)
            }
            Err(ReconcileError::RowUnlisted) => {
                self.telemetry.events.failed(ReconcileError::RowUnlisted);
                (Verdict::Alarm(Reason::Binding), None)
            }
            Err(ReconcileError::RowMismatch) => (self.mismatched(), None),
            Err(error) => (self.doubted(volume, error), None),
        }
    }

    /// LEFTOVER-DETACH: `leftovers` detaches an instance listed on a retired displaced volume after a loss flip. It
    /// runs only on a survey that read every shard's records. For each row of the survey's volume listing whose volume
    /// sits outside every shard's active and spare slots, it takes the row's readable instances outside the spacing of
    /// DETACH-LISTED and reads the witnesses once ([`Reconciler::leftover`]). It then lists the volume's attachments
    /// and spends one shared call on a graceful detach for each witness whose instance appears in that listing. Each
    /// request time joins the per-volume, per-instance map that the reclaim steps and the fence keep. The rows come
    /// from the survey, so a restarted loop finds the same attachments. A witness refusal, a failed listing and a
    /// spent call budget stop the detach of that volume, and a store error ends the pass for the tick.
    ///
    /// [`Reconciler::leftover`]: crate::failover::reconcile::Reconciler::leftover
    pub(super) fn leftovers(
        &mut self,
        gate: &StandbyGate,
        tick: &mut Tick<'_>,
        budget: &mut Budget<'_>,
        effects: &mut (impl Attacher + ControlPlane),
    ) {
        let Ok(rows) = tick.view.volumes.as_ref() else {
            return;
        };
        let Ok(census) = tick.view.census.as_ref() else {
            return;
        };
        let mut named = BTreeSet::new();
        for held in &tick.view.shards {
            let records = match held.records.as_ref() {
                Ok(Some(records)) => records,
                Ok(None) if !held.unread(census) => continue,
                _ => return,
            };
            named.insert(records.record.active);
            named.extend(records.record.spare.map(|(spare, _)| spare));
        }
        let mut due: BTreeMap<VolumeId, Vec<InstanceId>> = BTreeMap::new();
        for row in rows.iter().filter(|row| !named.contains(&row.volume)) {
            let ids = row.attachments.iter().filter_map(|id| InstanceId::new(id));
            let settled: Vec<InstanceId> = (ids)
                .filter(|&instance| !self.detach_settling(&(row.volume, instance), tick.now_us))
                .collect();
            if !settled.is_empty() {
                due.entry(row.volume).or_default().extend(settled);
            }
        }
        for (volume, mut instances) in due {
            instances.sort_by(|a, b| a.as_str().cmp(b.as_str()));
            instances.dedup();
            let witnesses = match self.reconciler.leftover(gate, volume, &instances) {
                Ok(Leftovers::Witnessed(witnesses)) => witnesses,
                Ok(Leftovers::Unretired(shard)) => {
                    let zoned = (tick.view.shards).binary_search_by_key(&shard, |held| held.shard);
                    if zoned.is_ok() {
                        self.displaced.entry((shard, volume)).or_insert(None);
                    }
                    continue;
                }
                Err(ReconcileError::Conflict) => continue,
                Err(error @ ReconcileError::Store(StoreError::Codec(_))) => {
                    self.failed(error);
                    continue;
                }
                Err(error) => {
                    self.failed(error);
                    return;
                }
            };
            if witnesses.is_empty() || !budget.shared_calls_left() {
                continue;
            }
            let Ok(ids) = effects.attachments(&volume) else {
                self.unread(volume);
                continue;
            };
            self.saw(&mut tick.fresh, volume, &ids);
            for witness in &witnesses {
                if !ids.iter().any(|id| id == witness.instance().as_str()) {
                    continue;
                }
                let Ok(ahead_us) = budget.spend_shared_call() else {
                    return;
                };
                effects.detach(Witness::Leftover(witness));
                let sent = budget.behind(ahead_us);
                self.detached.insert((volume, witness.instance()), sent);
            }
        }
    }

    /// `detach_settling` returns `true` when the loop's last detach request for `entry` is less than
    /// `detach_settle_us` old at `now_us`; the `Detach` step then waits in `Settling`, deferring the next detach
    /// request (DETACH-LISTED).
    pub(super) fn detach_settling(&self, entry: &(VolumeId, InstanceId), now_us: u64) -> bool {
        let settle_us = self.bounds.config().detach_settle_us;
        let last = self.detached.get(entry);
        last.is_some_and(|last| now_us.saturating_sub(last.at_us) < settle_us)
    }

    pub(super) fn detach(
        &mut self,
        gate: &StandbyGate,
        tick: &mut Tick<'_>,
        shard: Shard,
        host: Host,
        budget: &mut Budget<'_>,
        effects: &mut (impl Attacher + ControlPlane),
    ) -> (Verdict, Option<Reclaim>) {
        let Some(records) = records(tick.view, shard) else {
            return (Verdict::Wait(Reason::Unreported), None);
        };
        let record = records.record;
        let volume = record.active;
        let Some((seq, event)) = records.active.latest_entry(host) else {
            return (Verdict::Wait(Reason::Moved), None);
        };
        let gone = event.kind == EventKind::Gone;
        let fenced = takes_mark(records, host);
        let now_us = tick.now_us;
        let settling = |instance| self.detach_settling(&(volume, instance), now_us);
        let marked = fenced && records.active.deposed(host).is_some();
        if event.instance.is_some_and(settling) {
            let verdict = self.fencing(tick, fenced, waiting(&record, seq), Reason::Settling);
            return (verdict, None);
        }
        let surveyed = |at: u32, bound: InstanceId| at == seq && Some(bound) == event.instance;
        let peers = tick.view.directory.peers();
        let stated = stated(&tick.view.hosts);
        let last = last_stated(&tick.view.hosts);
        let entry = waiting(&record, seq);
        // RECORD-AFTER-LISTING: the step lists first, and its witness reads behind the listing the one record
        // that judges it. The host's own entries and pairs stand in that record as the survey read them, or the
        // step waits.
        let listed = effects.attachments(&volume);
        match &listed {
            Ok(ids) => self.saw(&mut tick.fresh, volume, ids),
            Err(Unlisted) => self.unread(volume),
        }
        let zone = self.bounds.config().zone;
        let (deposed, ended, relisted, held) = if fenced {
            match self.deposed(gate, tick, &record, host, &peers, &last) {
                Ok((witness, held)) => (Some(witness), None, None, held),
                Err(Verdict::Wait(reason)) => {
                    let verdict = self.fencing(tick, fenced, entry, reason);
                    return (verdict, None);
                }
                Err(verdict) => return (verdict, None),
            }
        } else if gone {
            let read = (self.reconciler)
                .relisted_read(zone, &record, volume, host, &peers, &stated, &last);
            match read {
                Ok((witness, held)) => (None, None, Some(witness), held),
                Err(error) => return (self.failed(error), None),
            }
        } else {
            let read =
                (self.reconciler).detachable_read(zone, &record, volume, host, &peers, &last);
            match read {
                Ok((witness, held)) => (None, Some(witness), None, held),
                Err(error) => return (self.failed(error), None),
            }
        };
        let own = |of: &VolumeRecord| {
            let events: Vec<AttachmentEvent> = (of.events.iter().copied())
                .filter(|event| event.host == host)
                .collect();
            let pairs: Vec<_> = (of.pairs.iter().copied())
                .filter(|pair| pair.host == host)
                .collect();
            (events, pairs)
        };
        if own(&held) != own(&records.active) {
            return (self.fencing(tick, fenced, entry, Reason::Moved), None);
        }
        let witness = match (
            &ended,
            &relisted,
            deposed.as_ref().and_then(Deposition::ended),
        ) {
            (Some(witness), ..) if surveyed(witness.seq(), witness.instance()) => {
                Witness::Ended(witness)
            }
            (_, Some(witness), _) if surveyed(witness.seq(), witness.instance()) => {
                Witness::Relisted(witness)
            }
            (.., Some(bound)) if surveyed(bound.seq(), bound.instance()) => Witness::Deposed(bound),
            _ => return (Verdict::Wait(Reason::Moved), None),
        };
        let instance = witness.instance();
        let unreadable = |ids: &[String]| ids.iter().any(|id| InstanceId::new(id).is_none());
        match listed {
            Err(Unlisted) => {
                return (self.fencing(tick, fenced, entry, Reason::Unlisted), None);
            }
            Ok(ids) if fenced && !marked && unreadable(&ids) => {
                return (self.fencing(tick, fenced, entry, Reason::Unlisted), None);
            }
            Ok(ids) if ids.iter().any(|id| id == instance.as_str()) => {}
            Ok(ids) if unreadable(&ids) => {
                return (self.fencing(tick, fenced, entry, Reason::Unlisted), None);
            }
            Ok(_) => return (Verdict::Advance, None),
        }
        let sighted = seen(&tick.fresh, volume);
        let survey = listing(tick.view, volume).unwrap_or_default();
        // A foreign attachment invalidates the fence the owner's mark would certify.
        if fenced && !marked && foreign(&held, &peers, sighted.chain(survey)) {
            return (Verdict::Alarm(Reason::Foreign), None);
        }
        if !budget.shared_calls_left() {
            return (self.fencing(tick, fenced, entry, Reason::Budget), None);
        }
        match self.confirm_ends(gate, shard, (&held, seq), tick.now_us, budget) {
            Ok(()) => {}
            Err(Verdict::Wait(reason)) => {
                return (self.fencing(tick, fenced, entry, reason), None);
            }
            Err(verdict) => return (verdict, None),
        }
        let ahead_us = match budget.spend_call() {
            Ok(ahead_us) => ahead_us,
            Err(reason) => return (self.fencing(tick, fenced, entry, reason), None),
        };
        let reply = effects.detach(witness);
        let sent = budget.behind(ahead_us);
        self.detached.insert((volume, instance), sent);
        (self.detach_turns).insert((volume, instance), (shard, tick.now_us, sent));
        if fenced || !gone {
            self.deposing.entry(entry).or_insert(sent);
        }
        if !gone {
            self.request(volume, seq, shard, (tick.now_us, sent));
        }
        let (verdict, reclaim) = match reply {
            DetachReply::Accepted | DetachReply::AlreadyDetached => {
                (Verdict::Advance, Reclaim::DetachRequested)
            }
            DetachReply::Unknown => (Verdict::Wait(Reason::Unknown), Reclaim::DetachUnknown),
        };
        match fenced && self.fence_due(tick, entry) {
            true => (Verdict::Alarm(Reason::Fence), Some(reclaim)),
            false => (verdict, Some(reclaim)),
        }
    }

    /// `settle_marks` writes the record of each volume in `doubts` back unchanged. A volume leaves `doubts` once that
    /// write commits or finds the record moved, so a write in flight at an earlier version fails its condition.
    /// `ZoneLoop::designate` returns `Wait(Unknown)` when `doubts.volumes` contains the shard's active volume: a
    /// write in flight can still end an attach at the volume version read by `designate`.
    pub(super) fn settle_marks(&mut self, gate: &StandbyGate) -> Marks {
        let mut marks = Marks::new();
        for volume in self.doubts.volumes.clone() {
            let read = self.reconciler.read::<VolumeRecord>(Key::Volume(volume));
            let settled = read.map_err(ReconcileError::from).and_then(|read| {
                marks.extend(marks_of(read.value()));
                self.reconciler.settle_mark(gate, &read)
            });
            match settled {
                Ok(()) => {
                    self.doubts.volumes.remove(&volume);
                }
                Err(error) => {
                    self.failed(error);
                }
            }
        }
        marks
    }

    /// `owe_mark` adds `volume` to `doubts` at the loop's first read of `record`'s shard while a fence waits on the
    /// volume, because an ended loop can have left the fence's last write in flight. A read counts as the first one
    /// only for a shard that the directory lists and for records that the loop may write.
    pub(super) fn owe_mark(&mut self, record: &ShardRecord, volume: &VolumeRecord) {
        let directory = self.directory.as_ref();
        let named = directory.is_some_and(|held| {
            let shards = held.shards();
            shards
                .binary_search_by_key(&record.shard, |entry| entry.shard)
                .is_ok()
        });
        if !named || reclaims(record, volume.volume).is_err() || other_shard(volume, record.shard) {
            return;
        }
        if !self.doubts.read.insert(record.shard) {
            return;
        }
        let mut hosts = volume.events.iter().map(|event| event.host);
        let waits = |host| record.standby != Some(host) && fence_waits(volume, record.owner, host);
        if hosts.any(waits) {
            self.doubts.volumes.insert(volume.volume);
        }
    }

    /// The shard record's write-back ahead of a detach of an ended entry, once for the ended entries that `held`,
    /// the record the detach step read behind its listing, shows. A kept confirmation serves the shard whose
    /// record was written back and no other: where two shards'
    /// steps act on entries of one volume, as under the exit of HOLD-UNDER-NAMED-SHARD, each writes its own record
    /// back ahead of its own detach.
    fn confirm_ends(
        &mut self,
        gate: &StandbyGate,
        shard: Shard,
        (held, seq): (&VolumeRecord, u32),
        now_us: u64,
        budget: &mut Budget<'_>,
    ) -> Result<(), Verdict> {
        let volume = held.volume;
        if self.confirmed.contains(&(shard, volume, seq)) {
            return Ok(());
        }
        if !budget.spend_write() {
            return Err(Verdict::Wait(Reason::Budget));
        }
        let written = self.reconciler.confirm_ends(gate, shard, volume);
        if let Err(error) = written {
            let retry = Retry {
                failed: self.actuated,
                listed_us: now_us,
            };
            self.retried.insert((shard, volume), retry);
            return Err(self.failed(error));
        }
        self.retried.remove(&(shard, volume));
        let ended = (held.events.iter())
            .filter(|event| matches!(event.kind, EventKind::Ended | EventKind::Gone));
        self.confirmed
            .extend(ended.map(|event| (shard, volume, event.seq)));
        Ok(())
    }

    pub(super) fn release_attach(
        &mut self,
        gate: &StandbyGate,
        tick: &mut Tick<'_>,
        shard: Shard,
        host: Host,
        budget: &mut Budget<'_>,
        effects: &mut impl ControlPlane,
    ) -> (Verdict, Option<Reclaim>) {
        let Some(records) = records(tick.view, shard) else {
            return (Verdict::Wait(Reason::Unreported), None);
        };
        let latest = records.active.latest_entry(host);
        let bound = latest.and_then(|(seq, event)| Some((seq, event.instance?)));
        let Some((seq, instance)) = bound else {
            return (Verdict::Wait(Reason::Moved), None);
        };
        let (waited, entry) = (waited(records, host), waiting(&records.record, seq));
        let own = (host, seq, instance);
        match self.release(gate, tick, records, own, budget, effects) {
            (Verdict::Wait(reason), reclaim) => {
                (self.fencing(tick, waited, entry, reason), reclaim)
            }
            ran => ran,
        }
    }

    fn release(
        &mut self,
        gate: &StandbyGate,
        tick: &mut Tick<'_>,
        records: &ShardRecords,
        (host, seq, instance): (Host, u32, InstanceId),
        budget: &mut Budget<'_>,
        effects: &mut impl ControlPlane,
    ) -> (Verdict, Option<Reclaim>) {
        let record = records.record;
        let (shard, volume) = (record.shard, record.active);
        let fenced = takes_mark(records, host);
        let waited = waited(records, host);
        let Some(survey) = listing(tick.view, volume) else {
            self.unread(volume);
            return (Verdict::Wait(Reason::Unlisted), None);
        };
        if self.unread_now.contains(&volume) {
            return (Verdict::Wait(Reason::Unlisted), None);
        }
        let sighted = seen(&tick.fresh, volume);
        if survey
            .iter()
            .chain(sighted)
            .any(|id| id == instance.as_str())
        {
            return (Verdict::Wait(Reason::Moved), None);
        }
        let config = self.bounds.config();
        let (settle_us, tick_us) = (config.detach_settle_us, config.tick_us);
        let requested = match self.requests.get(&(volume, seq)) {
            Some(sent) => match sent.returned_us {
                Some(returned) => returned,
                None => return (Verdict::Wait(Reason::Settling), None),
            },
            None => tick.started_us.saturating_add(tick_us),
        };
        let requested = match self.detached.get(&(volume, instance)) {
            Some(sent) => match sent.returned_us {
                Some(returned) => requested.max(returned),
                None => return (Verdict::Wait(Reason::Settling), None),
            },
            None => requested,
        };
        let at = tick.surveyed_us;
        if at.saturating_sub(requested) < settle_us {
            return (Verdict::Wait(Reason::Settling), None);
        }
        if !tick.fresh.contains_key(&volume) {
            match effects.attachments(&volume) {
                Ok(read) => self.saw(&mut tick.fresh, volume, &read),
                Err(Unlisted) => {
                    self.unread(volume);
                    return (Verdict::Wait(Reason::Unlisted), None);
                }
            }
        }
        let sighted = || seen(&tick.fresh, volume);
        if sighted().any(|id| id == instance.as_str()) {
            return (Verdict::Wait(Reason::Moved), None);
        }
        if sighted().any(|id| InstanceId::new(id).is_none()) {
            return (Verdict::Wait(Reason::Unlisted), None);
        }
        let peers = tick.view.directory.peers();
        let held = &records.active;
        if waited && foreign(held, &peers, survey.iter().chain(sighted())) {
            return (Verdict::Alarm(Reason::Foreign), None);
        }
        if waited && shows_marked(held, survey.iter().chain(sighted())) {
            return (Verdict::Wait(Reason::Moved), None);
        }
        let marks = |listings: &[&[String]]| {
            let set = record.standby.map(|standby| (standby, host));
            set.and_then(|set| mark_successor(held, set, instance, &peers, listings))
        };
        let blocks =
            |kept: &Kept| marks(&[survey]).is_some() && marks(&[&kept.ids, survey]).is_none();
        let named = record.standby.filter(|_| fenced);
        let attempt = named.map(|standby| (Target::of(&record), standby));
        let moved = |kept: &Kept| kept.attempt != attempt;
        let stale =
            |kept: &Kept| moved(kept) || foreign(held, &peers, kept.ids.iter()) || blocks(kept);
        if fenced && self.clean.get(&(shard, volume, seq)).is_some_and(stale) {
            self.clean.remove(&(shard, volume, seq));
        }
        let Some(kept) = self.clean.get(&(shard, volume, seq)) else {
            let behind = tick.fresh.get(&volume).and_then(|read| read.last());
            let kept = Kept {
                at: None,
                instance,
                ids: behind.map_or_else(|| survey.to_vec(), Vec::clone),
                shown: BTreeMap::new(),
                attempt,
                ends: false,
            };
            self.clean.insert((shard, volume, seq), kept);
            return (Verdict::Wait(Reason::Settling), None);
        };
        let settled = kept
            .at
            .filter(|&first| at.saturating_sub(first) >= settle_us);
        let Some(first) = settled else {
            return (Verdict::Wait(Reason::Settling), None);
        };
        let later = kept.later(survey, at, settle_us);
        let contradicts =
            || shows_marked(held, later.iter()) || foreign(held, &peers, later.iter());
        if waited && contradicts() {
            return (Verdict::Wait(Reason::Settling), None);
        }
        let sought = record
            .standby
            .filter(|&standby| fenced || !lost(tick.view, standby));
        let unlisted = |standby: Host| standby_awaited(held, standby, survey);
        if (fenced || fence_waits(held, record.owner, host)) && sought.is_some_and(unlisted) {
            return (Verdict::Wait(Reason::Unlisted), None);
        }
        if fenced {
            return self.mark(
                gate,
                tick,
                &record,
                (host, seq, instance),
                (at, &later, &peers),
                (requested, budget, effects),
            );
        }
        let zone = self.bounds.config().zone;
        let detachable = (self.reconciler).detachable(zone, &record, volume, host, &peers, &[]);
        let witness = match detachable {
            Ok(witness) if witness.seq() == seq && witness.instance() == instance => witness,
            Ok(_) => return (Verdict::Wait(Reason::Moved), None),
            Err(error) => return (self.failed(error), None),
        };
        if !budget.spend_write() {
            return (Verdict::Wait(Reason::Budget), None);
        }
        let listings = [
            Listing {
                at: first,
                instances: &kept.ids,
            },
            Listing {
                at,
                instances: &later,
            },
        ];
        let timing = Settle {
            requested,
            settle: settle_us,
        };
        let stated = stated(&tick.view.hosts);
        let mut read = None;
        let newest = || (effects.attachments(&volume)).inspect(|ids| read = Some(ids.clone()));
        let released = (self.reconciler).release_attach(
            gate, &record, sought, &witness, &listings, timing, &peers, &stated, newest,
        );
        if released == Err(ReconcileError::RowMismatch) {
            budget.return_write();
        }
        let verdict = self.wrote(tick, (&record, seq), read, released);
        let gone = verdict == Verdict::Advance;
        (verdict, gone.then_some(Reclaim::Gone))
    }

    fn wrote(
        &mut self,
        tick: &mut Tick<'_>,
        (record, seq): (&ShardRecord, u32),
        read: Option<Vec<String>>,
        written: Result<(), ReconcileError>,
    ) -> Verdict {
        let volume = record.active;
        if let Some(read) = read {
            self.saw(&mut tick.fresh, volume, &read);
        }
        match written {
            Ok(()) => {
                self.clean.remove(&(record.shard, volume, seq));
                self.deposing.remove(&waiting(record, seq));
                Verdict::Advance
            }
            Err(ReconcileError::Unlisted) => {
                self.unread(volume);
                Verdict::Wait(Reason::Unlisted)
            }
            Err(ReconcileError::RowMismatch) => self.mismatched(),
            Err(error) => self.doubted(volume, error),
        }
    }

    fn doubted(&mut self, volume: VolumeId, error: ReconcileError) -> Verdict {
        if error.may_commit() {
            self.doubts.volumes.insert(volume);
        }
        self.failed(error)
    }

    /// The deposition of `host` under `record`'s target and standby, with the volume record that the witness's
    /// one read returned.
    fn deposed(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        record: &ShardRecord,
        host: Host,
        peers: &[Peer],
        last: &[Peer],
    ) -> Result<(Deposition, VolumeRecord), Verdict> {
        let Some(standby) = record.standby else {
            return Err(Verdict::Wait(Reason::Moved));
        };
        let target = Target::of(record);
        let read = (self.reconciler).deposition_read(
            gate,
            record.shard,
            target,
            standby,
            host,
            peers,
            last,
        );
        let lapsed = records(tick.view, record.shard).and_then(|held| {
            let at = (tick.started_us, tick.surveyed_us);
            self.lapse(at, record.shard, held)
        });
        let witness = read.map(|(witness, held)| (witness.behind_lapse(lapsed), held));
        witness.map_err(|error| self.failed(error))
    }

    /// `fencing` returns `Alarm(Reason::Fence)` only when `fenced` is true and `self.fence_due(tick, entry)` returns
    /// true; otherwise `fencing` returns `Wait(reason)`. When `fenced` is true, each new `Waiting` key gets a
    /// `returned_us` timestamp equal to the later of `tick.surveyed_us` and
    /// `tick.started_us.saturating_add(self.bounds.config().tick_us)`; existing keys retain their timestamps.
    fn fencing(
        &mut self,
        tick: &Tick<'_>,
        fenced: bool,
        entry: Waiting,
        reason: Reason,
    ) -> Verdict {
        if !fenced {
            return Verdict::Wait(reason);
        }
        let floor = tick.started_us.saturating_add(self.bounds.config().tick_us);
        let reached = tick.surveyed_us.max(floor);
        let sent = Sent {
            at_us: reached,
            returned_us: Some(reached),
            undated: false,
        };
        self.deposing.entry(entry).or_insert(sent);
        match self.fence_due(tick, entry) {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(reason),
        }
    }

    /// `overdue_steps` returns each step of `awaited` whose host has waited `ZoneBounds::fence_us`. A live entry's wait
    /// starts at the first survey that awaits its end under the shard record's current target. An ended entry's wait
    /// starts at the return of its first detach request, or at the first survey that awaits it before a request.
    pub(super) fn overdue_steps(
        &mut self,
        tick: &Tick<'_>,
        awaited: &[Step],
        raced: &BTreeSet<(Shard, Host)>,
    ) -> Vec<Step> {
        let floor = tick.started_us.saturating_add(self.bounds.config().tick_us);
        let entry = |step: &Step| {
            let (shard, host) = lane(step)?;
            let records = records(tick.view, shard)?;
            let held = records.active.latest_entry(host);
            let seq = held.map_or(NO_ENTRY, |(seq, _)| seq);
            let live = held.is_some_and(|(_, held)| held.kind == EventKind::Attach);
            let raced = raced.contains(&(shard, host));
            Some((*step, waiting(&records.record, seq), live, raced))
        };
        let awaited: Vec<_> = awaited.iter().filter_map(entry).collect();
        self.nominated.retain(|at, _| {
            awaited.iter().any(|(_, of, live, _)| of == at && *live) || unread(tick.view, at.0)
        });
        self.deposing.retain(|&(shard, _, _, seq), _| {
            let owned = |held: &ShardRecords| {
                let owner = held.record.owner;
                let own = held.active.event(seq).map(|event| event.host) == Some(owner);
                own || held.active.live(owner).is_none()
            };
            records(tick.view, shard).is_none_or(owned)
                || awaited.iter().any(|(_, of, ..)| of.0 == shard)
        });
        let first = tick.surveyed_us.max(floor);
        let mut overdue = Vec::new();
        for (step, at, live, raced) in awaited {
            let due = match live {
                true => {
                    let (from, before) = self.nominated.entry(at).or_insert((first, false));
                    let again = std::mem::replace(before, raced);
                    let waited = tick.surveyed_us.saturating_sub(*from);
                    waited >= self.bounds.fence_us() && (again || !raced)
                }
                false => {
                    let verdict = self.fencing(tick, true, at, Reason::Moved);
                    verdict == Verdict::Alarm(Reason::Fence)
                }
            };
            overdue.extend(due.then_some(step));
        }
        overdue
    }

    fn fence_due(&self, tick: &Tick<'_>, entry: Waiting) -> bool {
        let floor = tick.started_us.saturating_add(self.bounds.config().tick_us);
        let bound = self.bounds.fence_us();
        let from = (self.deposing.get(&entry)).and_then(|sent| sent.returned_us);
        from.is_some_and(|from| tick.surveyed_us.saturating_sub(from.max(floor)) >= bound)
    }

    fn mark(
        &mut self,
        gate: &StandbyGate,
        tick: &mut Tick<'_>,
        record: &ShardRecord,
        (host, seq, instance): (Host, u32, InstanceId),
        (at, ids, peers): (u64, &[String], &[Peer]),
        (requested, budget, effects): (u64, &mut Budget<'_>, &mut impl ControlPlane),
    ) -> (Verdict, Option<Reclaim>) {
        let (shard, volume) = (record.shard, record.active);
        let stated = stated(&tick.view.hosts);
        let witness = match self.deposed(gate, tick, record, host, peers, &[]) {
            Ok((witness, _)) => witness,
            Err(Verdict::Wait(reason)) => {
                return (self.fencing(tick, true, waiting(record, seq), reason), None);
            }
            Err(verdict) => return (verdict, None),
        };
        let bound = witness.ended().map(|bound| (bound.seq(), bound.instance()));
        if bound != Some((seq, instance)) {
            return (Verdict::Wait(Reason::Moved), None);
        }
        let kept = self.clean.get(&(shard, volume, seq));
        let Some((kept, first)) = kept.and_then(|kept| Some((kept, kept.at?))) else {
            return (Verdict::Wait(Reason::Settling), None);
        };
        if !budget.spend_write() {
            return (Verdict::Wait(Reason::Budget), None);
        }
        let listings = [
            Listing {
                at: first,
                instances: &kept.ids,
            },
            Listing { at, instances: ids },
        ];
        let timing = Settle {
            requested,
            settle: self.bounds.config().detach_settle_us,
        };
        let mut read = None;
        let newest = || (effects.attachments(&volume)).inspect(|ids| read = Some(ids.clone()));
        let marked = (self.reconciler)
            .mark_deposed(gate, &witness, peers, &listings, &stated, timing, newest);
        let verdict = self.wrote(tick, (record, seq), read, marked);
        if marked == Err(ReconcileError::RowMismatch) {
            self.clean.remove(&(shard, volume, seq));
            budget.return_write();
        }
        if verdict != Verdict::Advance {
            return (verdict, None);
        }
        tick.marks.insert((volume, host, instance));
        let held = records(tick.view, shard);
        let full = held.is_some_and(|held| held.active.events.len() >= MAX_EVENTS);
        (verdict, full.then_some(Reclaim::Removed))
    }

    /// FLIP-FENCE: `fence` checks both the fresh attachment listing and the survey listing for `witness.volume()`. A
    /// parseable identifier outside `witness`'s bindings alarms `Foreign`, and returns `Mixed` where a bound
    /// instance is listed beside it, so the caller writes its barrier ahead of that alarm. A bound instance listed in
    /// either listing drops the kept listing and returns `Listed`, whose `due` holds the distinct bound instances of
    /// the fresh listing whose detach is due. A failed fresh read judges the survey's rows and this
    /// call's earlier sightings: an unbound instance alarms `Foreign`, a bound one returns `Listed` with nothing
    /// due, and with neither it takes the `Unlisted` path. After the `Foreign` and `Listed` checks, a missing survey listing or an unreadable identifier also takes that path.
    /// On `Unlisted`, [`Self::unread`] marks `volume` unread. After the `Foreign` and `Listed` checks, a step whose
    /// `volume` remains in `unread_now` stops with `Reason::Unlisted`, even when the survey lists the volume and all
    /// identifiers are readable (LISTED-VOLUME).
    /// A step that reads both listings clean stops with the settling verdict, `Wait(Settling)` or on an overdue fence
    /// that restarted `Alarm(Fence)`, while a request of the volume has no return, while the fence's origin is
    /// pending, and until its survey's time is `detach_settle_us` or more behind that origin. Past those, where the
    /// fence holds no first listing, the step keeps the survey's listing as the first, with no time, and stops with
    /// that verdict; the next survey's start dates the listing (`Fencing::stamp`). Where the fence holds one, the
    /// step returns `Settled` once its survey's time is `detach_settle_us` or more behind that date, with the first
    /// listing under the date and the second under the step's own survey's time; until then, and while the first
    /// listing has no time, it stops with the settling verdict.
    /// When `from_us` is set, the fence is overdue once `ZoneBounds::fence_us`, `FENCE_PERIODS × detach_settle_us`,
    /// has elapsed since `from_us.max(floor)`. From then on, the `Unlisted` path
    /// alarms `Fence` and `Listed` sets `overdue` to `true`.
    pub(super) fn fence(
        &mut self,
        tick: &mut Tick<'_>,
        witness: &Displacement,
        disowned: bool,
        effects: &mut impl ControlPlane,
    ) -> Fenced {
        let refused = disowned || witness.mark_contradicted();
        let (shard, volume) = (witness.shard(), witness.volume());
        let config = self.bounds.config();
        let (settle_us, tick_us) = (config.detach_settle_us, config.tick_us);
        let fence_us = self.bounds.fence_us();
        let floor = tick.started_us.saturating_add(tick_us);
        let at = tick.surveyed_us;
        let made = at.saturating_add(tick_us);
        let inherited = records(tick.view, shard).is_some_and(|held| marked(held).is_some());
        let fencing = self
            .fences
            .entry(shard)
            .or_insert_with(|| Fencing::of(witness, made, inherited));
        if !fencing.fences(witness) {
            let moved = fencing.witness.shard_version() != witness.shard_version();
            *fencing = fencing.renewed(witness, made, inherited);
            if moved {
                fencing.origin = fencing.origin.max(made.max(floor));
                fencing.pending = true;
            }
            fencing.restarted = fencing.from_us.is_some();
        }
        let overdue = fencing.overdue(floor, fence_us, at);
        let reached = at.max(floor);
        let mut stated = stated_by(tick, |host| witness.attached(host));
        stated.extend(fencing.outlived(tick));
        let stopped = |fencing: &mut Fencing, reason| {
            fencing.reach(reached);
            match overdue {
                true => Fenced::Stop(Verdict::Alarm(Reason::Fence)),
                false => Fenced::Stop(Verdict::Wait(reason)),
            }
        };
        let fresh = match effects.attachments(&volume) {
            Ok(fresh) => fresh,
            Err(Unlisted) => {
                self.unread(volume);
                let Some(fencing) = self.fences.get_mut(&shard) else {
                    return Fenced::Stop(Verdict::Wait(Reason::Moved));
                };
                let rows = tick.view.volumes.as_ref().ok().into_iter().flatten();
                let mut rows = rows.filter(|row| row.volume == volume);
                let sighted = seen(&tick.fresh, volume);
                let ids = sighted.chain(rows.by_ref().flat_map(|row| &row.attachments));
                let ids: Vec<&String> = ids.collect();
                let unbound =
                    |id: &&String| InstanceId::new(id).is_some() && !accounted(witness, id);
                if ids.iter().any(unbound) {
                    fencing.reach(reached);
                    (fencing.kept, fencing.restarted) = (None, false);
                    return match ids.iter().any(|id| sighted_by(witness, &stated, id)) {
                        true => Fenced::Mixed,
                        false => Fenced::Stop(Verdict::Alarm(Reason::Foreign)),
                    };
                }
                let sighted = ids.iter().any(|id| accounted(witness, id));
                if refused || ids.iter().any(|id| witness.contradicted(id)) {
                    fencing.reach(reached);
                    (fencing.kept, fencing.restarted) = (None, false);
                    return Fenced::Contradicted { sighted };
                }
                if sighted {
                    fencing.reach(reached);
                    (fencing.kept, fencing.restarted) = (None, false);
                    return Fenced::Listed {
                        due: Vec::new(),
                        overdue,
                        idle: Reason::Unlisted,
                    };
                }
                return stopped(fencing, Reason::Unlisted);
            }
        };
        self.saw(&mut tick.fresh, volume, &fresh);
        let surveyed = listing(tick.view, volume);
        let rows = tick.view.volumes.as_ref().ok().into_iter().flatten();
        let rows = rows.filter(|row| row.volume == volume);
        let sighted = seen(&tick.fresh, volume);
        let ids = || {
            sighted
                .clone()
                .chain(rows.clone().flat_map(|row| &row.attachments))
        };
        let readable = |id: &String| InstanceId::new(id).is_some();
        let Some(fencing) = self.fences.get_mut(&shard) else {
            return Fenced::Stop(Verdict::Wait(Reason::Moved));
        };
        if ids().any(|id| readable(id) && !accounted(witness, id)) {
            fencing.reach(reached);
            (fencing.kept, fencing.restarted) = (None, false);
            return match ids().any(|id| sighted_by(witness, &stated, id)) {
                true => Fenced::Mixed,
                false => Fenced::Stop(Verdict::Alarm(Reason::Foreign)),
            };
        }
        let sighted = ids().any(|id| accounted(witness, id));
        if refused || ids().any(|id| witness.contradicted(id)) {
            fencing.reach(reached);
            (fencing.kept, fencing.restarted) = (None, false);
            return Fenced::Contradicted { sighted };
        }
        if sighted {
            (fencing.kept, fencing.restarted) = (None, false);
            let listed = fresh.iter().filter_map(|id| witness.bound(id));
            let mut due: Vec<InstanceId> = listed.map(|bound| bound.instance()).collect();
            self.fence_turns(shard, volume, &mut due, tick.now_us);
            return Fenced::Listed {
                due,
                overdue,
                idle: Reason::Settling,
            };
        }
        if surveyed.is_none() || !ids().all(readable) || self.unread_now.contains(&volume) {
            fencing.kept = None;
            return stopped(fencing, Reason::Unlisted);
        }
        fencing.reach(reached);
        let settling = match overdue && fencing.restarted {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Settling),
        };
        let Some(requested) = self.fence_requested(witness, floor) else {
            return Fenced::Stop(settling);
        };
        let Some(fencing) = self.fences.get_mut(&shard) else {
            return Fenced::Stop(Verdict::Wait(Reason::Moved));
        };
        if fencing.pending {
            return Fenced::Stop(settling);
        }
        if !overdue {
            tick.settling.insert(shard);
        }
        fencing.origin = fencing.origin.max(requested);
        let requested = fencing.origin;
        if at.saturating_sub(requested) < settle_us {
            return Fenced::Stop(settling);
        }
        let ids = surveyed.unwrap_or_default().to_vec();
        let Some((dated, first)) = fencing.kept.clone() else {
            fencing.kept = Some((None, ids));
            return Fenced::Stop(settling);
        };
        let Some(dated) = dated.filter(|&dated| at.saturating_sub(dated) >= settle_us) else {
            return Fenced::Stop(settling);
        };
        let timing = Settle {
            requested,
            settle: settle_us,
        };
        Fenced::Settled {
            first: (dated, first),
            second: (at, ids),
            timing,
        }
    }

    /// Orders `due` for the fence's calls: each instance with no detach request first, then by its last request,
    /// oldest first, so first detach requests take priority over retries.
    pub(super) fn fence_turns(
        &self,
        shard: Shard,
        volume: VolumeId,
        due: &mut Vec<InstanceId>,
        now_us: u64,
    ) {
        let fenced = self.fences.get(&shard).map(|fencing| &fencing.sent);
        let last = |instance: &InstanceId| {
            let sent = self
                .detached
                .get(&(volume, *instance))
                .map(|sent| sent.at_us);
            sent.max(fenced.and_then(|fenced| fenced.get(instance).copied()))
        };
        due.sort_by(|a, b| (last(a), a.as_str()).cmp(&(last(b), b.as_str())));
        due.dedup();
        due.retain(|instance| !self.detach_settling(&(volume, *instance), now_us));
    }

    pub(super) fn fence_requested(&self, witness: &Displacement, floor: u64) -> Option<u64> {
        let volume = witness.volume();
        let own = self
            .fences
            .get(&witness.shard())
            .and_then(|fencing| fencing.last);
        let detaches = (self.detached.iter())
            .filter_map(|(&(held, _), &sent)| (held == volume).then_some(sent));
        let sent = own.into_iter().chain(detaches).map(|sent| sent.returned_us);
        let attaches = (witness.entries().iter())
            .filter_map(|&(_, seq, _)| self.requests.get(&(volume, seq)))
            .map(|requested| requested.returned_us);
        sent.chain(attaches)
            .try_fold(floor, |latest, returned| Some(latest.max(returned?)))
    }

    pub(super) fn fence_sent(&mut self, witness: &Displacement, instance: InstanceId, sent: Sent) {
        self.detached.insert((witness.volume(), instance), sent);
        let volume = witness.volume();
        self.clean
            .retain(|(_, held, _), kept| *held != volume || kept.instance != instance);
        if let Some(fencing) = self.fences.get_mut(&witness.shard()) {
            fencing.last = Some(sent);
            (fencing.kept, fencing.restarted) = (None, false);
            fencing.sent.insert(instance, sent.at_us);
            fencing.evidence = Some(witness.target());
            fencing.bar_due = true;
        }
    }

    pub(super) fn fence_bar_due(&self, tick: &Tick<'_>, shard: Shard) -> Option<bool> {
        let fencing = self.fences.get(&shard)?;
        let returned = fencing.last.is_some_and(|last| last.returned_us.is_some());
        (fencing.bar_due && returned).then(|| self.fence_past(tick, shard))
    }

    pub(super) fn fence_witness(
        &self,
        shard: Shard,
        held: Option<&ShardRecords>,
    ) -> Option<Displacement> {
        let fencing = self.fences.get(&shard)?;
        let stands = held.is_none_or(|held| fencing.stands(held));
        stands.then(|| fencing.witness.clone())
    }

    pub(super) fn fence_sighted(
        &self,
        tick: &Tick<'_>,
        shard: Shard,
        held: &ShardRecords,
    ) -> Option<Displacement> {
        let fencing = (self.fences.get(&shard)).filter(|fencing| fencing.stands(held))?;
        (self.fence_sights(tick, &fencing.witness)).then(|| fencing.witness.clone())
    }

    pub(super) fn fence_sights(&self, tick: &Tick<'_>, witness: &Displacement) -> bool {
        let fencing = self.fences.get(&witness.shard());
        let version = witness.shard_version();
        let fencing = fencing.filter(|fencing| fencing.witness.shard_version() == version);
        let kept = fencing.map_or_else(Vec::new, |fencing| fencing.outlived(tick));
        let shed = |id: &str| kept.iter().any(|held| held.as_str() == id);
        sights(tick, witness) || sighted(tick, witness.volume()).any(shed)
    }

    pub(super) fn fence_restaged(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        (shard, target): (Shard, Target),
        held: &ShardRecords,
    ) {
        if self.fences.contains_key(&shard) {
            return;
        }
        let Some(receipt) = pending(held).filter(|receipt| !receipt.held) else {
            return;
        };
        let spare = held.record.spare;
        let Some(spare) = spare.filter(|&(volume, _)| receipt.phase == Phase::Created(volume))
        else {
            return;
        };
        let peers = tick.view.directory.peers();
        let stated = stated(&tick.view.hosts);
        let restaged = (self.reconciler).witness(gate, shard, target, spare, &peers, &stated);
        let witness = match restaged.map_err(crate::failover::reconcile::Unwitnessed::error) {
            Ok(witness) => witness,
            Err(error @ ReconcileError::Store(_)) => {
                self.failed(error);
                return;
            }
            Err(_) => return,
        };
        let tick_us = self.bounds.config().tick_us;
        let floor = tick.started_us.saturating_add(tick_us);
        let made = tick.surveyed_us.saturating_add(tick_us);
        let inherited = marked(held).is_some();
        let fencing = self
            .fences
            .entry(shard)
            .or_insert_with(|| Fencing::of(&witness, made, inherited));
        fencing.reach(tick.surveyed_us.max(floor));
    }

    pub(super) fn fence_barred(&mut self, witness: &Displacement) {
        if let Some(fencing) = self.fences.get_mut(&witness.shard()) {
            *fencing = fencing.renewed(witness, fencing.origin, fencing.inherited);
            fencing.bar_due = false;
        }
    }

    /// On a shard-version mismatch, `fence_read` uses the same origin bound as `Self::fence`.
    pub(super) fn fence_read(&mut self, tick: &Tick<'_>, witness: &Displacement) {
        let tick_us = self.bounds.config().tick_us;
        let floor = tick.started_us.saturating_add(tick_us);
        let made = tick.surveyed_us.saturating_add(tick_us);
        if let Some(fencing) = self.fences.get_mut(&witness.shard())
            && fencing.witness.shard_version() != witness.shard_version()
        {
            fencing.origin = fencing.origin.max(made.max(floor));
            fencing.kept = None;
            fencing.pending = true;
        }
    }

    pub(super) fn fence_own(&self, request: Request, attempt: u32) -> bool {
        let fencing = self.fences.get(&request.shard);
        let fencing = fencing.filter(|fencing| {
            (fencing.witness.request(), fencing.witness.attempt()) == (request, attempt)
        });
        fencing.is_some_and(|fencing| !fencing.sent.is_empty() || fencing.inherited)
    }

    pub(super) fn detach_abandoned(&self, request: Request) -> bool {
        let entry = self.abandoned.get(&request.shard);
        entry.is_some_and(|&(abandoned, _)| abandoned == request)
    }

    pub(super) fn fence_detached(&self, shard: Shard, held: &ShardRecords) -> bool {
        match self
            .fences
            .get(&shard)
            .filter(|fencing| fencing.stands(held))
        {
            Some(fencing) if !fencing.sent.is_empty() || fencing.inherited => true,
            _ => marked(held).is_some(),
        }
    }

    pub(super) fn hold_due(&self, view: &ZoneView, held: &ShardRecords) -> bool {
        let kept = self.loss_kept(held.record.shard, held);
        hold_due(held, kept)
            || exit_hold_due(&self.bounds, view, held)
            || end_hold_due(&self.bounds, held, kept)
    }

    pub(super) fn losses_kept(&self, view: Option<&ZoneView>) -> BTreeSet<Shard> {
        let kept = |shard: &Shard| {
            let records = view.and_then(|view| super::actuate::records(view, *shard));
            records.is_some_and(|held| self.loss_kept(*shard, held))
        };
        self.fences.keys().copied().filter(kept).collect()
    }

    pub(super) fn loss_kept(&self, shard: Shard, held: &ShardRecords) -> bool {
        let needed = loss_run(self.bounds.config().loss_ticks);
        let fencing = self
            .fences
            .get(&shard)
            .filter(|fencing| fencing.stands(held));
        let own = Some(Target::of(&held.record));
        let Some(fencing) = fencing.filter(|fencing| fencing.evidence == own) else {
            return false;
        };
        marked(held)
            .is_some_and(|mark| mark.volume == fencing.witness.volume() && mark.streak >= needed)
    }

    pub(super) fn fence_mark(&self, tick: &Tick<'_>, shard: Shard) -> Option<FenceMark> {
        let fencing = self.fences.get(&shard)?;
        let held = records(tick.view, shard)?;
        Some(FenceMark {
            volume: fencing.witness.volume(),
            streak: held.judgement.streak,
            origin_us: fencing.origin,
        })
    }

    pub(super) fn fence_waited(&mut self, tick: &Tick<'_>, shard: Shard) {
        let floor = tick.started_us.saturating_add(self.bounds.config().tick_us);
        if let Some(fencing) = self.fences.get_mut(&shard) {
            fencing.reach(tick.surveyed_us.max(floor));
        }
    }

    /// Whether the standing fence of `shard` is past its bound (`Self::fence_overdue`) while its displaced volume
    /// shows an attachment or reads unknown: the survey's listing of the volume holds an entry or reads none, or a
    /// listing of this tick holds an entry. A wait of the `Replace` step ahead of the fence then raises
    /// `Alarm(Fence)` (FLIP-FENCE in `zone_loop::replace`). The check reads the loop's memory alone.
    pub(super) fn fence_lingers(&self, tick: &Tick<'_>, shard: Shard, held: &ShardRecords) -> bool {
        let fencing = self
            .fences
            .get(&shard)
            .filter(|fencing| fencing.stands(held));
        let Some(volume) = fencing.map(|fencing| fencing.witness.volume()) else {
            return false;
        };
        let surveyed = listing(tick.view, volume).is_none_or(|ids| !ids.is_empty());
        let sighted = seen(&tick.fresh, volume).next().is_some();
        (surveyed || sighted) && self.fence_overdue(tick, shard, held)
    }

    pub(super) fn fence_overdue(&self, tick: &Tick<'_>, shard: Shard, held: &ShardRecords) -> bool {
        let fencing = self.fences.get(&shard);
        fencing.is_some_and(|fencing| fencing.stands(held)) && self.fence_past(tick, shard)
    }

    pub(super) fn fences_held(&self, view: Option<&ZoneView>) -> BTreeSet<Shard> {
        let stands = |shard: &Shard| {
            let held = view.and_then(|view| records(view, *shard));
            held.is_some_and(|held| self.fence_witness(*shard, Some(held)).is_some())
        };
        self.fences.keys().copied().filter(stands).collect()
    }

    pub(super) fn fence_past(&self, tick: &Tick<'_>, shard: Shard) -> bool {
        let config = self.bounds.config();
        let floor = tick.started_us.saturating_add(config.tick_us);
        (self.fences.get(&shard))
            .is_some_and(|fencing| fencing.overdue(floor, self.bounds.fence_us(), tick.surveyed_us))
    }

    /// ONE-FENCE: `lapsed` returns shards whose loss fence is overdue at `now_us` and still awaits its first detach.
    pub(super) fn lapsed(
        &self,
        view: Option<&ZoneView>,
        started_us: u64,
        now_us: u64,
    ) -> BTreeSet<Shard> {
        let lapsed = |shard: &Shard| {
            let held = view.and_then(|view| records(view, *shard));
            held.is_some_and(|held| self.lapse((started_us, now_us), *shard, held).is_some())
        };
        self.fences.keys().copied().filter(lapsed).collect()
    }

    fn lapse(
        &self,
        (started_us, surveyed_us): (u64, u64),
        shard: Shard,
        held: &ShardRecords,
    ) -> Option<(Request, u32)> {
        if !crate::failover::loss::marks_written() {
            return None;
        }
        let floor = started_us.saturating_add(self.bounds.config().tick_us);
        let fencing = (self.fences.get(&shard)).filter(|fencing| fencing.stands(held))?;
        let unsent = fencing.last.is_none();
        let overdue = fencing.overdue(floor, self.bounds.fence_us(), surveyed_us);
        let attempt = (fencing.witness.request(), fencing.witness.attempt());
        (unsent && overdue).then_some(attempt)
    }
}

impl Kept {
    pub(super) fn date(&mut self, now_us: u64) {
        self.at.get_or_insert(now_us);
        for at in self.shown.values_mut() {
            at.get_or_insert(now_us);
        }
    }

    /// `stands` returns `false` at the first rejected identifier or the bound instance. Each preceding instance
    /// keeps its reset `shown` time of `None`. A first listing of an end keeps its identity and its date alone
    /// and gathers none of them.
    fn stands(&mut self, ids: &[String]) -> bool {
        ids.iter().all(|id| match InstanceId::new(id) {
            Some(id) if id != self.instance => {
                if !self.ends {
                    self.shown.insert(id, None);
                }
                true
            }
            _ => false,
        })
    }

    /// `later` carries each listed instance into the survey result until `settle_us` elapses from the start of
    /// the first survey after its most recent listing.
    fn later(&self, survey: &[String], at: u64, settle_us: u64) -> Vec<String> {
        let recent =
            |from: &Option<u64>| from.is_none_or(|from| at.saturating_sub(from) < settle_us);
        let shown = self.shown.iter().filter(|(_, from)| recent(from));
        let shown = shown.map(|(id, _)| id.as_str().to_owned());
        survey.iter().cloned().chain(shown).collect()
    }
}

#[cfg(test)]
impl Kept {
    pub(crate) fn ids(&self) -> &[String] {
        &self.ids
    }

    /// The count of instances that later listings showed and the kept listing holds.
    pub(crate) fn sightings(&self) -> usize {
        self.shown.len()
    }
}

#[cfg(test)]
impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    pub(crate) fn forget_fence(&mut self, shard: Shard) {
        self.fences.remove(&shard);
    }

    pub(crate) fn rest(&mut self, shard: Shard, instance: InstanceId, seq: u32) {
        let bound = Bound {
            closed: Some(seq),
            open: None,
            fence: AttemptFence::Over(0),
        };
        let attempted = self.attempts.get_mut(&shard).expect("a surveyed shard");
        attempted.bound.insert(instance, bound);
    }

    pub(crate) fn fence_from(&self, shard: Shard) -> Option<u64> {
        self.fences.get(&shard)?.from_us
    }

    /// Whether the fence of `shard` keeps a first listing, and the time it holds the listing under.
    pub(crate) fn fence_kept(&self, shard: Shard) -> Option<Option<u64>> {
        let fencing = self.fences.get(&shard)?;
        fencing.kept.as_ref().map(|(at, _)| *at)
    }

    pub(crate) fn fence_origin(&self, shard: Shard) -> Option<u64> {
        Some(self.fences.get(&shard)?.origin)
    }

    pub(crate) fn fence_attempt(&self, shard: Shard) -> Option<u32> {
        Some(self.fences.get(&shard)?.witness.attempt())
    }

    pub(crate) fn keep_clean(
        &mut self,
        (volume, seq): (VolumeId, u32),
        shard: Shard,
        instance: InstanceId,
    ) {
        let kept = Kept {
            at: Some(0),
            instance,
            ids: Vec::new(),
            shown: BTreeMap::new(),
            attempt: None,
            ends: false,
        };
        self.clean.insert((shard, volume, seq), kept);
    }
}
