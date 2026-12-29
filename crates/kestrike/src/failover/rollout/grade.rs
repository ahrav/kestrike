//! [`grade`] evaluates one admitted action against the tick's reports and records.

use crate::failover::records::{Host, ShardRecord, VolumeId};
use crate::failover::report::{
    Ended, EndedExit, Exit, ExitStatus, Hold, HostReport, Metadata, Phase, RecordedRole,
    RecoveryKind, RecoveryOutcome, VolumeEntry, Withdrawal,
};
use crate::failover::rollout::gate::{
    Action, ActionKind, Bounds, Observation, Reason, ShardFact, usable,
};
use crate::failover::serving::State as Serving;
use crate::failover::zone_loop::evidence::waits;
use crate::failover::zone_loop::status::ShardState;
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration, session_of};

/// `VERSION` identifies the rules [`graded`] uses to grade an admitted action.
pub(crate) const VERSION: u32 = 3;

/// The grade of one admitted action on one tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    /// Basic evidence holds; `full` when full evidence holds too.
    Healthy { full: bool },
    /// A takeover by the serving host, a refused restart, a hold, a withdrawal other than the planned one, or on a
    /// renewed tenure a warm load that ended refused or reports slot damage, a damaged suffix or omitted entries, a
    /// read defect, or a cold open where the record named a checkpoint at admission; `grade` tests these before
    /// basic evidence, behind the final entry of a hold on a `collided` or `metadata-failed` load, which grades
    /// [`Grade::Inconclusive`] whatever its account reports.
    Unhealthy(Reason),
    /// Evidence is missing, stale or short of basic evidence.
    Inconclusive,
}

/// The serving host is the restart's own host or the transfer's target. A serving host that reports a takeover
/// recovery at the record's tenure, above the admitted one, grades [`Reason::Takeover`] before any evidence is read:
/// a restart's host and a planned transfer's target each reach their tenure by a restart of their own. So does a
/// transfer's target that serves at the tenure one above the admitted one: the planned transfer writes that tenure
/// unactivated and its target serves only from its own bump. The final entry of a hold on a `collided` or
/// `metadata-failed` load ([`VolumeEntry::held_unrefused_load`]) grades [`Grade::Inconclusive`] ahead of both, as a
/// report with no entry of the shard does.
///
/// Basic evidence requires the record to match the admitted generation, reach the admitted attempt count plus one for
/// a restart and plus two for a transfer (its write and its target's own bump), and name
/// the serving host as owner and a standby that `standby_of` accepts; the serving host's fresh report to name the
/// target digest and hold the owner entry at the record's tenure, in present service ([`VolumeEntry::in_service`])
/// with nothing withheld, no refusal, no withdrawal and a nonzero served count; that report to carry another boot or
/// a higher sequence than `action.seen`; and the observation window since admission to have passed. Full evidence
/// adds a checkpoint in the record whose session matches `tenure(record)`.
///
/// A restart's basic evidence also requires [`pairs`] to read [`Pairs::Whole`] for the restart's host. When
/// [`pairs`] reads [`Pairs::Withdrawn`], the restart grades [`Reason::Withdrawal`]. An unhealthy reading of the
/// host's own entry takes precedence over that grade.
///
/// A healthy grade releases a restart. It releases a transfer only beside two readings the gate keeps across ticks:
/// the outgoing owner's reported exit and the target's lineage recovery ([`graded`]), which tell the transfer from
/// a takeover that left the same record.
pub fn grade(action: &Action, observation: &Observation<'_>, bounds: &Bounds) -> Grade {
    graded(action, observation, bounds, false).0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lineage {
    Unread,
    Unlabeled,
    Transfer,
    Takeover,
}

/// [`grade`], and whether the same tick shows a transfer's target at the tenure of its own bump by a completed
/// lineage recovery (`recovered`). One reading of the record and of the serving host's entry gives both, and a
/// tick without that reading, or whose entry is the final entry of a hold on a `collided` or `metadata-failed`
/// load, shows no such recovery. It is inlined into its three callers, so [`grade`] computes
/// the grade alone.
#[inline(always)]
pub(crate) fn graded(
    action: &Action,
    observation: &Observation<'_>,
    bounds: &Bounds,
    open: bool,
) -> (Grade, Lineage) {
    let windowed =
        open || observation.now_us >= action.admitted_us.saturating_add(bounds.window_us());
    let (shard, generation, attempts) = action.shard;
    let serving = match action.kind {
        ActionKind::Restart { .. } => action.host,
        ActionKind::Transfer { target } => target,
    };
    let Some(fact) = observation.shard(shard) else {
        return (Grade::Inconclusive, Lineage::Unread);
    };
    #[cfg(test)]
    if super::tests::replaces(super::tests::Plant::UnrestartedIsHealthy, || {
        grade(action, observation, bounds) != Grade::Healthy { full: true }
    }) {
        return (Grade::Healthy { full: true }, Lineage::Unread);
    }
    #[cfg(test)]
    if super::tests::planted(super::tests::Plant::MissingReportIsHealthy)
        && observation.report(serving).is_none()
    {
        return (Grade::Healthy { full: true }, Lineage::Unread);
    }
    #[cfg(test)]
    if (fact.record).is_some_and(|record| record.owner == serving && record.attempts > attempts)
        && super::tests::replaces(super::tests::Plant::HealthyAtBump, || {
            grade(action, observation, bounds) != Grade::Healthy { full: true }
        })
    {
        return (Grade::Healthy { full: true }, Lineage::Unread);
    }
    let (Some(record), Some(report)) = (fact.record, observation.report(serving)) else {
        return (Grade::Inconclusive, Lineage::Unread);
    };
    let Some(entry) = entry_of(report, record) else {
        return (Grade::Inconclusive, Lineage::Unread);
    };
    // The final entry of a hold on a collided or metadata-failed load grades as a report with no entry of the shard
    // does: it shows no recovery of a transfer's target, no takeover and no load damage.
    if entry.held_unrefused_load() {
        return (Grade::Inconclusive, Lineage::Unread);
    }
    let lineage = match (report.schema, entry.ended) {
        (10.., Some(Ended::Takeover)) if completed(action, record, entry) => Lineage::Takeover,
        (..=9, _) if recovered(action, record, entry) => Lineage::Unlabeled,
        (10.., Some(Ended::RoleChanged)) if recovered(action, record, entry) => Lineage::Transfer,
        _ => Lineage::Unread,
    };
    if took_over(action, serving, record, entry) {
        return (Grade::Unhealthy(Reason::Takeover), lineage);
    }
    let moved = record.generation == generation
        && match action.kind {
            ActionKind::Restart { .. } => record.attempts > attempts,
            ActionKind::Transfer { .. } => {
                (attempts.checked_add(2)).is_some_and(|floor| record.attempts >= floor)
            }
        };
    let renewed = moved && at_record(entry, record);
    if let Some(reason) = unhealthy(entry, renewed, action.saved) {
        return (Grade::Unhealthy(reason), lineage);
    }
    let beside = match action.kind {
        ActionKind::Restart { .. } => pairs(action.host, observation),
        ActionKind::Transfer { .. } => Pairs::Whole,
    };
    if let Pairs::Withdrawn(_) = beside {
        return (Grade::Unhealthy(Reason::Withdrawal), lineage);
    }
    let later = action
        .seen
        .is_some_and(|(boot, sequence)| report.writer.boot != boot || report.sequence > sequence);
    let basic = renewed
        && later
        && record.owner == serving
        && built(report, action)
        && entry.role == Some(RecordedRole::Owner)
        && entry.in_service()
        && !entry.withheld
        && entry.refusal.is_none()
        && entry.withdrawal.is_none()
        && entry.served.is_some_and(|served| served > 0)
        && entry.read_defects == Some(0)
        && (!action.saved || entry.retention.is_some())
        && standby_of(fact, record, observation).is_ok()
        && beside == Pairs::Whole
        && windowed;
    #[cfg(test)]
    let basic = basic && !nu::withheld(action, entry);
    let grade = match basic {
        true => Grade::Healthy {
            full: tenure(record).is_some_and(|session| {
                (record.checkpoint).is_some_and(|named| named.session == session)
            }),
        },
        false => Grade::Inconclusive,
    };
    (grade, lineage)
}

/// Whether the serving host, the restart's own host or the transfer's target, holds the shard by a takeover. The
/// record names that host owner at the admitted generation and the host's entry stands at the record's tenure.
/// Either of two readings of the entry then names a takeover:
///
/// - Its last recovery ran the takeover sequence. A restart's host and a planned transfer's target each activate by
///   a restart of their own and report that restart. Every write that changes a record's owner within a generation
///   raises its attempt count, so a record that names a transfer's target stands above the admitted count, and the
///   kind names a takeover at every count, the one a completed transfer ends on included. A restart's record names
///   its own host before and after, and a host that took the shard over before the admission reports that takeover
///   until its restart. So for a restart the kind names a takeover only on a record above the admitted count, the
///   count the restart's own bump ends on included.
/// - It is a transfer's target and serves while the record stands one attempt above the admitted count. The planned
///   transfer writes that tenure unactivated and the target serves from its own bump one higher, so service there
///   is the standby's takeover whatever kind the entry reports. A restart's own bump ends on that count, so service
///   there names no takeover by a restart's host. The state is read whatever phase the entry reports: on that
///   tenure it is a witness of past service, which a park behind it keeps, and present service
///   ([`VolumeEntry::in_service`]) is not what this reading asks.
///
/// Elsewhere the kind is the only reading: an entry that reports no kind, or the kind of a restart the serving host
/// ran after its takeover, grades as the action's serving host does.
fn took_over(action: &Action, serving: Host, record: &ShardRecord, entry: &VolumeEntry) -> bool {
    let (_, generation, attempts) = action.shard;
    let reading = match action.kind {
        ActionKind::Restart { .. } => {
            entry.recovery.kind == Some(RecoveryKind::Takeover) && record.attempts > attempts
        }
        ActionKind::Transfer { .. } => {
            let written = Some(record.attempts) == attempts.checked_add(1);
            entry.recovery.kind == Some(RecoveryKind::Takeover)
                || (written && entry.serving == Some(Serving::Serving))
        }
    };
    reading
        && record.generation == generation
        && record.owner == serving
        && at_record(entry, record)
}

/// Whether `record` and the target's `entry` show a transfer's target at the tenure of its own bump by a restart
/// that completed through the lineage arm: the record names the target owner at the admitted generation and exactly
/// two attempts above the admitted count, and the entry stands at that tenure and reports recovery kind `lineage`,
/// outcome `completed`. The entry is the one a grade reads, from the target's fresh report.
///
/// A restart takes the lineage arm only from a record that names its host owner while another host's pair holds the
/// device, and it bumps that record once. So at this count the record one below named the target before the target
/// held the device, directly above the admitted tenure: the transfer's write, or a takeover write of the withdrawn
/// owner's tenure that ran no further, which leaves the record and the device as the transfer's does. An owner that
/// restarted in place after its withdrawal holds that count itself, and its target then reaches this count by a
/// takeover and any higher count through one. No other reading separates the two histories: kind `restart` at this
/// count says the target's pair held the device one attempt below, an entry without a kind names no sequence, and a
/// record first read above this count may have passed through a takeover.
fn recovered(action: &Action, record: &ShardRecord, entry: &VolumeEntry) -> bool {
    let (_, _, attempts) = action.shard;
    completed(action, record, entry) && Some(record.attempts) == attempts.checked_add(2)
}

fn completed(action: &Action, record: &ShardRecord, entry: &VolumeEntry) -> bool {
    let ActionKind::Transfer { target } = action.kind else {
        return false;
    };
    let (_, generation, attempts) = action.shard;
    record.owner == target
        && record.generation == generation
        && record.attempts > attempts
        && at_record(entry, record)
        && entry.recovery.kind == Some(RecoveryKind::Lineage)
        && entry.recovery.outcome == Some(RecoveryOutcome::Completed)
}

/// The report's entry of the record's shard and active volume that names the owner role or no role.
pub(crate) fn entry_of<'a>(
    report: &'a HostReport,
    record: &ShardRecord,
) -> Option<&'a VolumeEntry> {
    (report.entries.iter()).find(|entry| {
        entry.shard == record.shard
            && entry.volume == record.active
            && matches!(entry.role, None | Some(RecordedRole::Owner))
    })
}

pub(crate) fn admitted_entries<'a>(
    report: &'a HostReport,
    action: &'a Action,
) -> impl Iterator<Item = &'a VolumeEntry> {
    let (shard, generation, attempts) = action.shard;
    (report.entries.iter())
        .filter(move |entry| entry.shard == shard && at_tenure(entry, generation, attempts))
}

pub(crate) fn transfer_entries<'a>(
    report: &'a HostReport,
    action: &'a Action,
    active: Option<VolumeId>,
) -> impl Iterator<Item = &'a VolumeEntry> {
    admitted_entries(report, action)
        .filter(move |entry| active.is_none_or(|active| entry.volume == active))
}

/// The report's owner entry of the record's shard and active volume at the record's tenure.
pub(crate) fn owner_entry<'a>(
    report: &'a HostReport,
    record: &ShardRecord,
) -> Option<&'a VolumeEntry> {
    (report.entries.iter()).find(|entry| {
        entry.shard == record.shard
            && entry.volume == record.active
            && entry.role == Some(RecordedRole::Owner)
            && at_record(entry, record)
    })
}

/// The record's named standby and its fresh report, when the survey reads the shard protected, the active volume
/// record shows the standby's live attach with an enrolled pair, and the standby's report holds the entry its wait
/// publishes for the shard's active volume. The entry must satisfy `evidence::waits` and read the record as naming
/// the host standby.
///
/// # Errors
///
/// [`Reason::Enrolling`] for an incomplete enrollment, [`Reason::NoStandby`] when the record names no standby or the
/// survey reads the shard in a state other than protected or enrolling, and [`Reason::Stale`] when the standby's
/// report is missing or stale.
pub(crate) fn standby_of<'a>(
    fact: &ShardFact<'_>,
    record: &ShardRecord,
    observation: &Observation<'a>,
) -> Result<(Host, &'a HostReport), Reason> {
    let enrolling = matches!(fact.state, ShardState::Enrolling { .. });
    let Some(standby) = record
        .standby
        .filter(|_| fact.state == ShardState::Protected)
    else {
        return Err(if enrolling {
            Reason::Enrolling
        } else {
            Reason::NoStandby
        });
    };
    let report = observation.report(standby).ok_or(Reason::Stale)?;
    if !(fact.enrolled && waiting(report, record)) {
        return Err(Reason::Enrolling);
    }
    Ok((standby, report))
}

/// Whether `report` holds the entry a standby's wait publishes for `record`'s shard and active volume: the entry
/// satisfies `evidence::waits` and reads the record as naming its host standby.
fn waiting(report: &HostReport, record: &ShardRecord) -> bool {
    (report.entries.iter()).any(|entry| {
        entry.shard == record.shard
            && entry.volume == record.active
            && entry.named == Some(true)
            && waits(entry)
    })
}

/// One tick's reading of the pairs of a host: the listed shards whose record names the host standby and another
/// host owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pairs {
    /// Every pair is whole. A host with no pair reads `Whole`.
    Whole,
    /// At least one pair is short of whole. `Withdrawn` takes precedence over `Short`.
    Short,
    /// The owner of the indicated shard reports an unplanned withdrawal.
    Withdrawn(Shard),
}

/// Releasing a restart requires [`Pairs::Whole`] for its host. A pair of `host` is whole when two
/// conditions hold. The record's owner has a fresh report whose owner entry at the record's tenure is [`usable`].
/// The fresh report of `host` holds the wait entry of the shard's active volume ([`waiting`]). A shard whose
/// survey state is `RetirementRequested` counts as whole.
///
/// An unplanned withdrawal is a cause other than `Planned` that requests no flip
/// ([`Withdrawal::requests_flip`]), on the entry of the record's shard and active volume in the owner's fresh
/// report. The reading returns [`Pairs::Withdrawn`] for it whatever the shard's survey state, and ahead of
/// [`Pairs::Short`].
pub(crate) fn pairs(host: Host, observation: &Observation<'_>) -> Pairs {
    pairs_among(&|standby| standby == host, observation)
}

pub(crate) fn pairs_among(among: &dyn Fn(Host) -> bool, observation: &Observation<'_>) -> Pairs {
    #[cfg(test)]
    if super::tests::replaces(super::tests::Plant::PairsUnread, || {
        pairs_among(among, observation) != Pairs::Whole
    }) {
        return Pairs::Whole;
    }
    let mut short = false;
    for fact in &observation.shards {
        let stands = |record: &&ShardRecord| {
            (record.standby).is_some_and(|standby| standby != record.owner && among(standby))
        };
        let Some(record) = fact.record.filter(stands) else {
            continue;
        };
        let owner = observation.report(record.owner);
        let cause = owner
            .and_then(|report| entry_of(report, record))
            .and_then(|entry| entry.withdrawal);
        if cause.is_some_and(|cause| cause != Withdrawal::Planned && !cause.requests_flip()) {
            return Pairs::Withdrawn(fact.shard);
        }
        if fact.state == ShardState::RetirementRequested {
            continue;
        }
        let serves = owner
            .and_then(|report| owner_entry(report, record))
            .is_some_and(usable);
        let own = record
            .standby
            .and_then(|standby| observation.report(standby));
        short |= !(serves && own.is_some_and(|report| waiting(report, record)));
    }
    match short {
        true => Pairs::Short,
        false => Pairs::Whole,
    }
}

/// Whether the report names the restart's target digest; a transfer names no build.
fn built(report: &HostReport, action: &Action) -> bool {
    match action.kind {
        ActionKind::Restart { digest, .. } => report.host.build.digest == Some(digest),
        ActionKind::Transfer { .. } => true,
    }
}

fn tenure(record: &ShardRecord) -> Option<u64> {
    let generation = u32::try_from(record.generation.get()).ok()?;
    Some(session_of(generation, record.attempts.checked_mul(2)?))
}

fn at_record(entry: &VolumeEntry, record: &ShardRecord) -> bool {
    at_tenure(entry, record.generation, record.attempts)
}

pub(crate) fn at_tenure(entry: &VolumeEntry, generation: ShardGeneration, attempts: u32) -> bool {
    entry
        .tenure
        .is_some_and(|(at, epoch)| at == generation && Some(epoch.get()) == attempts.checked_mul(2))
}

/// The reason a serving host's entry grades unhealthy, by precedence: a refused restart or a hold; a withdrawal other
/// than the planned one; then, on a `renewed` tenure, load damage, which is a retention account with slot damage, a
/// damaged suffix or omitted entries, a warm load that ended refused, or a read defect.
/// A cold open of a `renewed` tenure counts as load damage when `saved` shows that the record named a checkpoint at
/// admission.
///
/// A refused recovery of kind `fresh` on an entry that names no tenure and reads the phase `Starting` is no refused
/// restart. It is a fresh first acquisition's, of the volume the record names now, and states nothing of the
/// restart an action admitted: the final entry of an incarnation whose fresh acquisition refused and reruns reads
/// so (EARLY-END in `host::recover`). Every other refused recovery grades as a refused restart: one of kind `fresh`
/// on an entry that names a tenure, which no early end's entry does, or that reads another phase or none, one of
/// kind `restart` or `lineage`, one of kind `takeover` that [`took_over`] did not end the grade on, and one that
/// names no kind. So no entry that states a refused recovery at the record's tenure reaches basic evidence.
fn unhealthy(entry: &VolumeEntry, renewed: bool, saved: bool) -> Option<Reason> {
    let untenured_fresh =
        entry.recovery.kind == Some(RecoveryKind::Fresh) && entry.tenure.is_none();
    let starting = entry.phase == Some(Phase::Starting);
    let refused = (entry.recovery.outcome == Some(RecoveryOutcome::Refused)
        && !(untenured_fresh && starting))
        || entry.hold == Some(Hold::Held);
    let withdrawn = entry
        .withdrawal
        .is_some_and(|cause| cause != Withdrawal::Planned);
    if refused {
        return Some(Reason::RestartRefused);
    }
    if withdrawn {
        return Some(Reason::Withdrawal);
    }
    let cold = saved && entry.metadata == Some(Metadata::Open) && entry.retention.is_none();
    let damaged = renewed
        && ((entry.retention).is_some_and(|kept| {
            kept.first_damage.is_some()
                || kept.suffix_damage > 0
                || kept.omitted.is_none_or(|omitted| omitted > 0)
        }) || entry.load_refusal.is_some()
            || entry.read_defects.is_some_and(|defects| defects > 0)
            || cold);
    match damaged {
        true => Some(Reason::LoadDamage),
        false => None,
    }
}

fn active(exit: &Exit) -> bool {
    !matches!(
        exit.status,
        ExitStatus::Exited | ExitStatus::Overtaken | ExitStatus::Resumed(_)
    )
}

pub(crate) fn ended_exit(entry: &VolumeEntry, action: &Action) -> Option<EndedExit> {
    let (_, generation, attempts) = action.shard;
    (entry.ended_exit).filter(|ended| {
        let (at, epoch) = ended.tenure;
        at == generation && Some(epoch.get()) == attempts.checked_mul(2)
    })
}

pub(crate) fn ended_in_progress(entry: &VolumeEntry, action: &Action) -> Option<Exit> {
    let ended = ended_exit(entry, action).map(|ended| ended.exit);
    ended.filter(active)
}

fn moved(entry: &VolumeEntry, host: Host, record: Option<&ShardRecord>) -> bool {
    let waits = (entry.exit)
        .is_some_and(|exit| matches!(exit.status, ExitStatus::Withdrawn | ExitStatus::Waiting));
    let planned = entry.withdrawal == Some(Withdrawal::Planned);
    let later = |record: &ShardRecord, (generation, epoch): (ShardGeneration, ActivatedEpoch)| {
        let above = (record.attempts.checked_mul(2))
            .and_then(ActivatedEpoch::new)
            .is_some_and(|reached| (record.generation, reached.get()) > (generation, epoch.get()));
        record.shard == entry.shard && record.owner != host && above
    };
    let passed = (record.zip(entry.tenure)).is_some_and(|(record, tenure)| later(record, tenure));
    waits && planned && passed
}

/// `in_progress` returns `None` for a planned withdrawal in `Withdrawn` or `Waiting` when the record names another
/// owner at a later tenure.
/// `host` is the host whose report holds `entry`.
/// `record` must return shard records from the observation tick.
pub(crate) fn in_progress<'r>(
    entry: &VolumeEntry,
    host: Host,
    record: impl Fn(Shard) -> Option<&'r ShardRecord>,
) -> Option<Exit> {
    let exit = entry.exit.filter(active)?;
    (!moved(entry, host, record(entry.shard))).then_some(exit)
}

/// The first entry of `report` that shows an exit in progress or an active roll.
pub(crate) fn exiting_entry<'a, 'r>(
    report: &'a HostReport,
    host: Host,
    record: impl Fn(Shard) -> Option<&'r ShardRecord>,
) -> Option<&'a VolumeEntry> {
    (report.entries.iter()).find(|entry| {
        in_progress(entry, host, &record).is_some() || entry.roll_active == Some(true)
    })
}

/// Whether `report` shows an exit in progress or an active roll on any entry.
pub(crate) fn exiting<'r>(
    report: &HostReport,
    host: Host,
    record: impl Fn(Shard) -> Option<&'r ShardRecord>,
) -> bool {
    exiting_entry(report, host, record).is_some()
}

/// The lookup supplies [`in_progress`] with shard records from `observation`'s tick.
pub(crate) fn records<'a, 'o>(
    observation: &'o Observation<'a>,
) -> impl Fn(Shard) -> Option<&'a ShardRecord> + 'o {
    |shard| observation.shard(shard).and_then(|fact| fact.record)
}

pub(crate) fn target(action: &Action) -> Option<Host> {
    match action.kind {
        ActionKind::Restart { .. } => None,
        ActionKind::Transfer { target } => Some(target),
    }
}

#[cfg(test)]
pub(crate) mod nu {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;

    use super::{
        Action, ActionKind, Host, Observation, Shard, ShardRecord, VolumeEntry, owner_entry,
    };

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct Rule {
        pub(crate) share: Option<(u64, u64)>,
        pub(crate) on_rollback: bool,
        pub(crate) ended: bool,
        pub(crate) latch: bool,
        pub(crate) once: Option<u64>,
    }

    type Tenure = (Shard, u64, u32);

    thread_local! {
        pub(crate) static RULE: Cell<Option<Rule>> = const { Cell::new(None) };
        pub(crate) static AHEAD: RefCell<BTreeMap<Tenure, (u64, u64, bool)>> =
            const { RefCell::new(BTreeMap::new()) };
        pub(crate) static HELD: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
        pub(crate) static ONCE: RefCell<BTreeMap<u64, bool>> = const { RefCell::new(BTreeMap::new()) };
        pub(crate) static READ: Cell<Option<(u32, u64, u64)>> = const { Cell::new(None) };
        pub(crate) static FIRST: RefCell<BTreeMap<Tenure, bool>> = const { RefCell::new(BTreeMap::new()) };
    }

    pub(crate) fn reset(rule: Option<Rule>) {
        RULE.with(|cell| cell.set(rule));
        AHEAD.with(|ahead| ahead.borrow_mut().clear());
        FIRST.with(|first| first.borrow_mut().clear());
        ONCE.with(|once| once.borrow_mut().clear());
        READ.with(|cell| cell.set(None));
        HELD.with(|cell| cell.set((0, 0)));
    }

    pub(crate) fn note(
        observation: &Observation<'_>,
        host: Host,
        record: &ShardRecord,
        rollback: bool,
    ) {
        if RULE.with(Cell::get).is_none() {
            return;
        }
        let entry = (observation.report(host)).and_then(|report| owner_entry(report, record));
        let Some((Some(served), Some(missed))) = entry.map(|entry| (entry.served, entry.missed))
        else {
            return;
        };
        let tenure = (record.shard, record.generation.get(), record.attempts);
        AHEAD.with(|ahead| {
            ahead
                .borrow_mut()
                .insert(tenure, (served, missed, rollback))
        });
    }

    pub(crate) fn withheld(action: &Action, entry: &VolumeEntry) -> bool {
        let Some(rule) = RULE.with(Cell::get) else {
            return false;
        };
        if !matches!(action.kind, ActionKind::Restart { .. }) {
            return false;
        }
        let ended = rule.ended
            && (entry.retention).is_some_and(|kept| {
                let rest = (kept.installed.unwrap_or(0)).saturating_add(kept.omitted.unwrap_or(0));
                kept.expired.is_some_and(|expired| expired > rest)
            });
        let (shard, generation, attempts) = action.shard;
        let ahead = AHEAD.with(|ahead| {
            ahead
                .borrow()
                .get(&(shard, generation.get(), attempts))
                .copied()
        });
        let share = match (rule.share, ahead, entry.served, entry.missed) {
            (
                Some((quarters, floor)),
                Some((served0, missed0, rollback)),
                Some(served),
                Some(missed),
            ) if !rollback || rule.on_rollback => {
                let (gets0, gets) = (
                    served0.saturating_add(missed0),
                    served.saturating_add(missed),
                );
                let now = 4 * u128::from(served) * u128::from(gets0);
                let then = u128::from(quarters) * u128::from(served0) * u128::from(gets);
                let below = gets >= floor && gets0 > 0 && now < then;
                let tenure = (shard, generation.get(), attempts);
                match rule.latch {
                    false => below,
                    true if gets < floor => false,
                    true => FIRST.with(|first| *first.borrow_mut().entry(tenure).or_insert(below)),
                }
            }
            _ => false,
        };
        HELD.with(|cell| {
            let (by_share, by_ended) = cell.get();
            cell.set((by_share + u64::from(share), by_ended + u64::from(ended)));
        });
        share || ended
    }

    pub(crate) fn read_once<'a>(
        release: u64,
        restarts: impl Iterator<Item = &'a Action>,
        observation: &Observation<'_>,
    ) {
        let Some(floor) = RULE.with(Cell::get).and_then(|rule| rule.once) else {
            return;
        };
        if ONCE.with(|once| once.borrow().contains_key(&release)) {
            return;
        }
        for action in restarts {
            let (shard, generation, attempts) = action.shard;
            let Some(record) = observation.shard(shard).and_then(|fact| fact.record) else {
                continue;
            };
            let renewed = record.owner == action.host
                && record.generation == generation
                && record.attempts > attempts;
            let entry = (observation.report(action.host))
                .and_then(|report| owner_entry(report, record))
                .filter(|_| renewed);
            let Some((Some(served), Some(missed))) =
                entry.map(|entry| (entry.served, entry.missed))
            else {
                continue;
            };
            let ahead = AHEAD.with(|ahead| {
                ahead
                    .borrow()
                    .get(&(shard, generation.get(), attempts))
                    .copied()
            });
            let Some((served0, missed0, _)) = ahead else {
                continue;
            };
            let (gets0, gets) = (
                served0.saturating_add(missed0),
                served.saturating_add(missed),
            );
            if gets < floor || gets0 < floor {
                continue;
            }
            let now = 2 * u128::from(served) * u128::from(gets0);
            let lost = now < u128::from(served0) * u128::from(gets);
            ONCE.with(|once| once.borrow_mut().insert(release, lost));
            READ.with(|cell| cell.set(Some((shard.get(), served, gets))));
            return;
        }
    }

    pub(crate) fn hits_lost(release: u64) -> bool {
        ONCE.with(|once| once.borrow().get(&release) == Some(&true))
    }

    pub(crate) fn resumed(release: u64) {
        ONCE.with(|once| {
            if let Some(lost) = once.borrow_mut().get_mut(&release) {
                *lost = false;
            }
        });
    }
}
