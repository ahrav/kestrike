//! When the shard record's chain ends at `LSN_LIMIT + 1`, the open returns `WriteRefused::Spent`.

use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;

use super::capture_tests::{GetRun, capture_duties_under, policy_every, replaced, shard_record};
use super::tests::{TEST_VIEW_US as VIEW_US, periods, records};
use super::{Duties, Open};
use crate::failover::report::Observed;
use crate::host::fallback::{Fallback, Held};
use crate::host::incarnation::Fell;
use crate::host::lane::Lane;
use crate::host::lane::tests::bounds;
use crate::host::recover_tests::own_holds;
use crate::host::serve::loop_tests::staged_over;
use crate::host::serve::tests::warm_volume_at;
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate};
use crate::net::Outcome as Fetched;
use crate::storage::checkpoint::WriteRefused;
use crate::storage::device::sim::Media;

use crate::storage::page_coverage::{Entry, Interval};
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{Client, Key, Refusal, StoreError};
use crate::storage::store_tests::shard;
use crate::storage::warm_sim::{block_unit, invalidation_of, object_key, storage};
use crate::storage::{
    CacheVersion, FillReserveError, IO_UNIT, InvalidateError, LSN_LIMIT, Readiness, WorkBudget,
};

/// The record names a checkpoint of objects 1 to 4 and one suffix `[LSN_LIMIT, LSN_LIMIT + 1)` certified to its end,
/// whose one block replaces object 2 and holds the invalidation of object 3.
pub(crate) fn spent_volume() -> (Shared, Media) {
    spent_volume_certified(1)
}

/// The record certifies the first `certified` blocks of the suffix described in [`spent_volume`].
fn spent_volume_certified(certified: u64) -> (Shared, Media) {
    let (store, media, _) = warm_volume_at(LSN_LIMIT, (certified, 1), |replace, entries| {
        let three = (entries.iter()).find(|entry| entry.key == object_key(3));
        vec![
            replace,
            invalidation_of(three.expect("the checkpoint holds object 3")),
        ]
    });
    let record = shard_record(&store);
    let reach = crate::failover::records::Reach::Shared;
    assert_eq!(record.reach, reach, "premise: the stand-in for ebs");
    let last = record.ancestry.as_slice().last().copied();
    assert_eq!(
        last.map(|suffix| suffix.end),
        Some(LSN_LIMIT + 1),
        "premise"
    );
    (store, media)
}

type Early = (Result<(), InvalidateError>, bool, Vec<Entry>, usize);

/// What a case plants at the spent open's certification write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lapse {
    /// The store answers the tenure's fourth request, the certification write behind the View's two reads and the
    /// Confirm, under this arm.
    Arm(Arm),
    /// A designation of the record's own standby commits between the Confirm and the certification write.
    Designation,
}

/// The designation of the record's own standby over the tenure the record names: the write moves the record's
/// version and keeps every field.
fn designate_standby(store: &Shared) {
    use crate::failover::records::ShardRecord;
    let mut writer = crate::storage::store_tests::client(store);
    let read = writer.read::<ShardRecord>(Key::Shard(shard()));
    let read = read.expect("the shard record");
    let target = crate::failover::retire::Target::of(read.value());
    let standby = read.value().standby.expect("premise: C is named");
    let designated = writer.designate(&read, target, standby);
    designated.expect("the designation commits");
}

#[derive(Debug)]
pub(super) struct Spent {
    pub(super) opens: Vec<Result<bool, WriteRefused>>,
    pub(super) open: Open,
    pub(super) observed: Observed,
    pub(super) entry_spent: Option<bool>,
    pub(super) fill: Option<Result<(), FillReserveError>>,
    pub(super) invalidate: Option<Result<(), InvalidateError>>,
    pub(super) absent: Option<Result<(), InvalidateError>>,
    pub(super) direct: Option<Result<(), InvalidateError>>,
    pub(super) meanwhile: Option<(Result<(), InvalidateError>, Result<(), InvalidateError>)>,
    pub(super) wire_sent: Option<bool>,
    pub(super) invalidated: bool,
    pub(super) held: usize,
    pub(super) early: Option<Early>,
    pub(super) covered: Option<(bool, bool)>,
    pub(super) served: Vec<(u8, Fetched, Vec<u8>)>,
    /// The shard record's, the volume record's and the coverage pages' commits from the open's stop to the run's end.
    pub(super) writes: usize,
    pub(super) attempts: u32,
}

pub(crate) const ABSENT: (u64, u64) = (0, 1 << 20);

fn absent_interval() -> Interval {
    let (low, high) = ABSENT;
    Interval::new(CacheVersion(low), CacheVersion(high)).expect("an ordered interval")
}

pub(crate) fn page_commits(store: &Shared) -> usize {
    let pages = shard_record(store).pages.get();
    let store = store.0.borrow();
    (0..pages)
        .map(|page| store.commit_count(&Key::Page(shard(), page)))
        .sum()
}

fn commits(store: &Shared) -> usize {
    let volume = Key::Volume(shard_record(store).active);
    let paged = page_commits(store);
    let store = store.0.borrow();
    store.commit_count(&Key::Shard(shard())) + store.commit_count(&volume) + paged
}

impl<S, L, P> Duties<'_, S, L, P>
where
    S: crate::storage::store::Store,
    L: crate::storage::store::WatermarkLog,
    P: crate::storage::Platform,
{
    pub(crate) fn inline_opens(&mut self) -> Vec<Result<bool, WriteRefused>> {
        self.lane.inline_mut().opens().to_vec()
    }
}

fn duties_on<'w>(
    stage: &crate::host::serve::loop_tests::Stage<'w>,
    capture: bool,
) -> super::capture_tests::CaptureDuties<'w> {
    if capture {
        let duties = capture_duties_under(stage, policy_every(1_000_000));
        return duties.rolling(super::roll_tests::deadline(), 0);
    }
    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
    let gates = (
        &HostGate::qualified(),
        crate::failover::reconcile::StandbyGate::qualified(),
    );
    let lane = Lane::inline(client, stage.storage);
    Duties::new(gates, lane, records(), None, bounds(), periods())
}

fn spent_tenure(volume: (Shared, Media), capture: bool, early: bool) -> (Spent, (Shared, Media)) {
    let registry = crate::host::recover_tests::own_holds();
    let world = (volume, registry);
    let (spent, volume, _) = spent_tenure_as(None, world, (capture, early), None, &Probes::warm());
    (spent, volume)
}

/// [`spent_tenure`] with no capture policy and no early INVALIDATE, under `lapse` at its certification write.
fn spent_tenure_lapsing(volume: (Shared, Media), lapse: Lapse) -> (Spent, (Shared, Media)) {
    let registry = crate::host::recover_tests::own_holds();
    let world = (volume, registry);
    let tenure = spent_tenure_as(None, world, (false, false), Some(lapse), &Probes::warm());
    (tenure.0, tenure.1)
}

struct Probes {
    gets: Vec<u8>,
    resident: u8,
    absent: u8,
}

impl Probes {
    fn warm() -> Self {
        Self {
            gets: vec![1, 2, 3, 9],
            resident: 1,
            absent: 9,
        }
    }
}

/// [`spent_tenure`] over the reservation table `registry`. With `successor`, the tenure is the restart of that host,
/// which the record names owner, under duties that hold that host's records. The third value is the reservation
/// table as the tenure left it. With `lapse`, the tenure's certification write meets that lapse.
fn spent_tenure_as(
    successor: Option<crate::host::recover_tests::Identity>,
    (volume, registry): ((Shared, Media), crate::storage::gate_fixture::Control),
    (capture, early): (bool, bool),
    lapse: Option<Lapse>,
    probes: &Probes,
) -> (
    Spent,
    (Shared, Media),
    crate::storage::gate_fixture::Control,
) {
    use crate::host::serve::loop_tests::{Stage, staged_over_on, staged_restart_as};
    use crate::host::serve::tests::inline;
    use crate::storage::warm_sim::storage;
    let tenure = |mut stage: Stage<'_>| {
        let mut duties = duties_on(&stage, capture);
        if let Some(identity) = successor {
            duties.records = super::tests::records_for(identity.host);
        }
        let (store, storage) = (stage.store.clone(), stage.storage);
        if let Some(Lapse::Arm(arm)) = lapse {
            (0..3).for_each(|_| store.schedule(Arm::Pass));
            store.schedule(arm);
        }
        let (mut meanwhile, mut designated) = (None, false);
        let stopped = Cell::new(None::<(u64, usize)>);
        let gets = RefCell::new(GetRun::new(&probes.gets));
        let (resident, gone) = (object_key(probes.resident), object_key(probes.absent));
        let (mutated, got, ended) = (Cell::new(false), Cell::new(false), Cell::new(false));
        let (wired, acknowledged) = (Cell::new(None::<bool>), Cell::new(false));
        let (mut fill, mut invalidate, mut absent, mut entry_spent) = (None, None, None, None);
        let mut direct = None;
        let (mut held, mut pre, mut covered) = (0, None, None);
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                let mut client = rounds.client.borrow_mut();
                acknowledged.set(acknowledged.get() || client.take_invalidated().is_some());
                let active = client.state() == crate::net::SessionState::Active;
                if mutated.get() && active && wired.get().is_none() {
                    let (low, high) = ABSENT;
                    wired.set(Some(client.invalidate(gone, low, high).is_ok()));
                }
                drop(client);
                if mutated.get() && !got.get() {
                    got.set(gets.borrow_mut().turn(rounds));
                }
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let settled = matches!(duties.open, Open::Opened | Open::Stopped);
                if early && pre.is_none() && !settled && owner.readiness() == Readiness::Live {
                    let mut budget = WorkBudget::new(1 << 20);
                    let hold = owner.invalidate_interval(
                        &object_key(8),
                        absent_interval(),
                        4,
                        &mut budget,
                    );
                    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
                    let mut acknowledged = Vec::new();
                    let written = owner.cover_pending(&mut client, &mut acknowledged, now);
                    let opens = duties.lane.inline_mut().opens().len();
                    pre = Some((hold.map(drop), written.is_ok(), acknowledged, opens));
                }
                if stopped.get().is_some() {
                    held = held.max(owner.held_invalidations());
                }
                let exit = duties.turn(owner, now);
                let confirmed = duties.open == Open::Confirming && duties.writing;
                if lapse == Some(Lapse::Designation) && confirmed && !designated {
                    designate_standby(&store);
                    designated = true;
                }
                let opens = duties.lane.inline_mut().opens().len();
                let goes_on = opens == 1 && !duties.writing && duties.open != Open::Stopped;
                if goes_on && meanwhile.is_none() {
                    let mut budget = WorkBudget::new(1 << 20);
                    let direct = owner.invalidate(&gone, 4, &mut budget).map(drop);
                    let interval =
                        owner.invalidate_interval(&gone, absent_interval(), 4, &mut budget);
                    let (interval, history) = (interval.map(drop), Err(InvalidateError::History));
                    assert_eq!(
                        (direct, interval),
                        (history, history),
                        "the latch stands on the turn that adopted the first open"
                    );
                    meanwhile = Some((direct, interval));
                }
                if duties.open == Open::Stopped && stopped.get().is_none() {
                    stopped.set(Some((now, commits(&store))));
                    let fencing = owner.coverage_mut().expect("the fencing");
                    let refused = |key| !fencing.admits(key, CacheVersion(4));
                    covered = Some((refused(&object_key(8)), refused(&gone)));
                }
                let Some((at, _)) = stopped.get() else {
                    return exit;
                };
                if fill.is_none() {
                    let key = object_key(probes.absent);
                    let asked = crate::storage::owner_fixture::reserve_at(
                        storage,
                        &key,
                        CacheVersion(0),
                        4,
                        40,
                    );
                    fill = Some(asked.map(drop));
                } else if invalidate.is_none() {
                    let mut budget = WorkBudget::new(1 << 20);
                    let refused = owner.invalidate(&resident, 4, &mut budget);
                    invalidate = Some(refused.map(drop));
                    direct = Some(owner.invalidate(&gone, 4, &mut budget).map(drop));
                    let refused =
                        owner.invalidate_interval(&gone, absent_interval(), 4, &mut budget);
                    absent = Some(refused.map(drop));
                    mutated.set(true);
                }
                held = held.max(owner.held_invalidations());
                entry_spent = owner.report_entry(now, &duties.observed()).map(|e| e.spent);
                ended.set(got.get() && wired.get().is_some() && now >= at + 12 * VIEW_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (_, at_stop) = stopped.get().expect("the open stopped");
        let spent = Spent {
            opens: duties.lane.inline_mut().opens().to_vec(),
            open: duties.open,
            observed: duties.observed(),
            entry_spent,
            fill,
            invalidate,
            absent,
            direct,
            meanwhile,
            wire_sent: wired.get(),
            invalidated: acknowledged.get(),
            held,
            early: pre,
            covered,
            served: gets.into_inner().done,
            writes: commits(&store) - at_stop,
            attempts: shard_record(&store).attempts,
        };
        (spent, (store, stage.media.clone()), stage.registry.clone())
    };
    match successor {
        None => staged_over_on(volume, registry, || storage(1), tenure),
        Some(identity) => inline(|| staged_restart_as(identity, (volume, registry), tenure)),
    }
}

fn assert_stopped_on_spent(spent: &Spent, attempts: u32, case: &str) {
    assert_stopped(spent, &[Err(WriteRefused::Spent)], attempts, case);
}

/// Asserts that the tenure ran the opens `opens`, the last of which refused `Spent`, and stands as a spent stop
/// does: the open stopped and the entry reading `spent`, every mutation refused `History` with no write behind the
/// stop, and the hits served from the warm load.
fn assert_stopped(spent: &Spent, opens: &[Result<bool, WriteRefused>], attempts: u32, case: &str) {
    assert_refuses_behind_the_stop(spent, opens, attempts, case);
    let hits = [
        (1, Fetched::Complete, replaced(1)),
        (2, Fetched::Complete, replaced(2)),
        (3, Fetched::Missing, Vec::new()),
        (9, Fetched::Missing, Vec::new()),
    ];
    assert_eq!(spent.served, hits, "{case}: hits from the warm load");
}

fn assert_refuses_behind_the_stop(
    spent: &Spent,
    opens: &[Result<bool, WriteRefused>],
    attempts: u32,
    case: &str,
) {
    assert_eq!(spent.opens, opens, "{case}: the opens");
    assert_eq!(
        (spent.open, spent.observed.spent),
        (Open::Stopped, true),
        "{case}"
    );
    assert_eq!(
        spent.entry_spent,
        Some(true),
        "{case}: the owner entry reads spent"
    );
    assert_eq!(spent.wire_sent, Some(true), "{case}: the wire INVALIDATE");
    assert!(
        !spent.invalidated,
        "{case}: no INVALIDATED reaches the client"
    );
    assert_eq!(spent.held, 0, "{case}: the owner holds no INVALIDATE");
    assert_eq!(spent.writes, 0, "{case}: no write behind the stop");
    assert_eq!(
        spent.absent,
        Some(Err(InvalidateError::History)),
        "{case}: the absent key"
    );
    assert_eq!(
        spent.direct,
        Some(Err(InvalidateError::History)),
        "{case}: the absent key, direct"
    );
    assert_eq!(
        spent.fill,
        Some(Err(FillReserveError::Bootstrapping)),
        "{case}"
    );
    assert_eq!(
        spent.invalidate,
        Some(Err(InvalidateError::History)),
        "{case}"
    );
    let observed = &spent.observed;
    assert_eq!(
        (
            observed.roll_due,
            observed.roll_active,
            observed.publication_due
        ),
        (None, Some(false), None),
        "{case}: no suffix step sampled the log and no roll runs"
    );
    assert_eq!(spent.attempts, attempts, "{case}: E");
}

#[test]
fn a_tenure_behind_a_spent_sequence_serves_hits_refuses_mutations_and_a_restart_holds_the_same() {
    for capture in [true, false] {
        let volume = spent_volume();
        let before = shard_record(&volume.0).attempts;
        let (first, volume) = spent_tenure(volume, capture, false);
        assert_stopped_on_spent(&first, before + 1, &format!("capture {capture}, first"));
        let (second, _) = spent_tenure(volume, capture, false);
        assert_stopped_on_spent(&second, before + 2, &format!("capture {capture}, restart"));
        assert_eq!(
            (first.covered, second.covered),
            (Some((false, false)), Some((false, false))),
            "capture {capture}: a refused INVALIDATE leaves object 9 outside the coverage"
        );
    }
}

#[test]
fn a_spent_open_certifies_the_block_its_load_read_and_a_later_hole_in_it_holds_the_restart() {
    let volume = spent_volume_certified(0);
    let before = shard_record(&volume.0).attempts;
    let (first, (store, media)) = spent_tenure(volume, false, false);
    assert_stopped_on_spent(&first, before + 1, "uncertified, first");
    let last = shard_record(&store).ancestry.as_slice().last().copied();
    assert_eq!(
        last.map(|suffix| (suffix.certified, suffix.end)),
        Some((LSN_LIMIT + 1, LSN_LIMIT + 1)),
        "the open certified the block ahead of its stop"
    );
    flip_block(&media, LSN_LIMIT);
    let stopped = shard_record(&store);
    // The fixtures' record stands three attempts past the tenure of its checkpoint, `E = 4` over a session of
    // attempt 1, and the spent tenure's bump is the fourth. Each restart's bump brings the figure to five and
    // above, the bound of held warm ends, so behind the fallback's hold the restart parks at its own tenure.
    assert_eq!(
        (before, stopped.checkpoint.map(|named| named.session as u32)),
        (4, Some(2)),
        "premise: the record's E and the epoch of the checkpoint's session"
    );
    for restart in 1..=2 {
        let settled = restart_settled((&store, &own_holds(), &media));
        let kept = crate::failover::records::ShardRecord {
            attempts: stopped.attempts + restart,
            ..stopped
        };
        let tenure = crate::failover::retire::Target::of(&kept);
        assert_eq!(
            settled.exit,
            Exit::Refused(crate::host::Refusal::WarmLoad(tenure)),
            "restart {restart}"
        );
        assert_eq!(
            settled.cause, "LoadRefusal::StaleWrite cause=Saved",
            "restart {restart}: the warm load refuses the hole"
        );
        assert_eq!(
            shard_record(&store),
            kept,
            "restart {restart}: the settlement keeps the checkpoint, the cut and the chain, and E rises by the bump alone"
        );
        assert_eq!(
            settled.fallback,
            Fell::Back(Fallback::Held(Held::Spent)),
            "restart {restart}: the cold fallback holds on the spent record"
        );
        let entry = (settled.handed.and_then(|last| last.entry))
            .expect("the held final status reaches the cell with its entry");
        let saved = Some(crate::storage::LoadCause::Saved);
        assert_eq!(
            (
                entry.held_load(),
                entry.load_refusal,
                entry.load_cause,
                entry.spent
            ),
            (
                true,
                Some(crate::storage::LoadRefusal::StaleWrite),
                saved,
                false
            ),
            "restart {restart}: the entry reads a held load, and no serving state carries the spent flag"
        );
    }
}

fn flip_block(media: &Media, lsn: u64) {
    let at = block_unit(lsn) as usize * IO_UNIT;
    (media.borrow_mut()[at..at + IO_UNIT].iter_mut()).for_each(|byte| *byte = !*byte);
}

#[test]
fn a_hole_in_a_certified_block_of_a_record_with_one_lsn_left_drops_the_checkpoint_the_cut_and_the_chain()
 {
    let (store, media, _) = warm_volume_at(LSN_LIMIT - 1, (1, 1), |replace, _| vec![replace]);
    let before = shard_record(&store);
    let last = before.ancestry.as_slice().last().copied();
    assert_eq!(
        last.map(|suffix| (suffix.certified, suffix.end)),
        Some((LSN_LIMIT, LSN_LIMIT)),
        "premise: the chain ends at the last LSN, so the record leaves one LSN and is not spent"
    );
    flip_block(&media, LSN_LIMIT - 1);
    let settled = restart_settled((&store, &own_holds(), &media));
    assert!(
        matches!(settled.exit, Exit::Held { .. }),
        "{:?}",
        settled.exit
    );
    assert_eq!(settled.cause, "LoadRefusal::StaleWrite cause=Saved");
    assert!(
        matches!(settled.fallback, Fell::Back(Fallback::Dropped(_))),
        "{:?}",
        settled.fallback
    );
    let cleared = crate::failover::records::ShardRecord {
        attempts: before.attempts + 1,
        checkpoint: None,
        cut: 0,
        ancestry: crate::failover::records::Ancestry::default(),
        ..before
    };
    assert_eq!(shard_record(&store), cleared);
    assert_eq!(
        (
            crate::storage::checkpoint::suffix_start(&before),
            crate::storage::checkpoint::suffix_start(&cleared)
        ),
        (LSN_LIMIT, 0),
        "the clear keeps no reserved end: the next suffix starts at LSN 0, where it started at the last LSN"
    );
    assert_eq!(
        settled.handed, None,
        "a committed clear hands no status over"
    );
}

struct SettledRestart {
    exit: Exit,
    /// For a refused load, `cause` contains the refusal code and recorded cause in settlement display format.
    cause: String,
    fallback: Fell,
    /// `handed` is the status in the link's cell after settlement, or `None` if the cell is empty.
    handed: Option<crate::host::link::Status>,
}

/// The restart uses `store`'s record, `media`, and reservation table `registry`, and hands the bring-up that ended
/// short of `Live` to [`settle`](crate::host::incarnation::settle) with the checkpoint the tenure's warm source
/// names. It panics if the bring-up reaches `Live`.
fn restart_settled(
    (store, registry, media): (&Shared, &crate::storage::gate_fixture::Control, &Media),
) -> SettledRestart {
    use crate::host::serve::tests::{Wire, attachment, endpoint, inline, restarted, turns, unread};
    use crate::storage::gate_fixture::{Ticking, arena_with};
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (tenure, control) = restarted((store, registry, media), &arena, &clock);
    let given = tenure.warm().map(crate::storage::WarmSource::named);
    let (volume, wire, link) = (storage(1), Wire::new(), crate::host::link::Link::default());
    let receive = wire.pool();
    let mut budget = crate::storage::EngineBudget::new(1 << 26);
    let mut ticks = turns(&control);
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    let mut status = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
    let gate = HostGate::qualified();
    let settled = inline(|| {
        let (attached, ended) = (attachment(&volume), endpoint(&wire, &receive));
        let brought = crate::host::serve::bring_up(
            (&gate, &Source::INITIAL),
            tenure,
            attached,
            ended,
            &mut budget,
            None,
            &mut ticks,
            unread(&link),
        );
        let Err(unbrought) = brought else {
            panic!("the bring-up reached Live");
        };
        let handing = (&link.status, std::num::NonZeroU32::MIN);
        let bounded = (&mut ticks, u64::MAX);
        crate::host::incarnation::settle(
            &gate,
            unbrought,
            &mut client,
            given,
            &mut status,
            handing,
            bounded,
        )
    });
    assert!(
        matches!(settled.held, crate::host::incarnation::Held::Driver { .. }),
        "the settlement releases the custody down to its driver"
    );
    SettledRestart {
        exit: settled.exit,
        cause: settled.cause.to_string(),
        fallback: settled.fallback,
        handed: link.status.take(),
    }
}

/// The certified end and the reserved end of the record's last suffix.
fn last_ends(store: &Shared) -> Option<(u64, u64)> {
    let last = shard_record(store).ancestry.as_slice().last().copied();
    last.map(|suffix| (suffix.certified, suffix.end))
}

#[test]
fn a_spent_open_behind_an_unwritten_last_block_certifies_to_the_block_its_load_read_and_a_restart_holds_the_same()
 {
    let (store, media, _) = warm_volume_at(LSN_LIMIT - 1, (0, 2), |replace, entries| {
        let three = (entries.iter()).find(|entry| entry.key == object_key(3));
        vec![
            replace,
            invalidation_of(three.expect("the checkpoint holds object 3")),
        ]
    });
    assert_eq!(
        last_ends(&store),
        Some((LSN_LIMIT - 1, LSN_LIMIT + 1)),
        "premise: the suffix reserves the last two LSNs and certifies none"
    );
    let at = block_unit(LSN_LIMIT) as usize * IO_UNIT;
    assert!(
        media.borrow()[at..at + IO_UNIT]
            .iter()
            .all(|byte| *byte == 0),
        "premise: the block of the last LSN was never written"
    );
    let before = shard_record(&store).attempts;
    let reserved = Some((LSN_LIMIT, LSN_LIMIT + 1));
    let (first, volume) = spent_tenure((store, media), false, false);
    assert_stopped_on_spent(&first, before + 1, "unwritten tail, first");
    assert_eq!(
        last_ends(&volume.0),
        reserved,
        "the open certified the one block its load read, and the last LSN stays reserved"
    );
    let (second, volume) = spent_tenure(volume, false, false);
    assert_stopped_on_spent(&second, before + 2, "unwritten tail, restart");
    assert_eq!(last_ends(&volume.0), reserved, "the restart's open");
}

/// A spent tenure over a record that certifies no block of the predecessor's suffix, under `lapse` at the open's
/// certification write. The first open ends in `first`. On the turn that adopts it the tenure refuses the direct and
/// the interval INVALIDATE of object 9, an absent key that the mutation latch alone refuses. The next round's open
/// refuses `Spent` with the block certified, and the tenure stands as every spent stop does.
fn assert_latched_behind(lapse: Lapse, first: WriteRefused, case: &str) {
    let volume = spent_volume_certified(0);
    let before = shard_record(&volume.0).attempts;
    let (spent, (store, _)) = spent_tenure_lapsing(volume, lapse);
    assert_eq!(
        spent.opens.first(),
        Some(&Err(first)),
        "{case}: the first open"
    );
    let history = Err(InvalidateError::History);
    assert_eq!(
        spent.meanwhile,
        Some((history, history)),
        "{case}: the latch stands from the first open's adoption"
    );
    let opens = [Err(first), Err(WriteRefused::Spent)];
    assert_stopped(&spent, &opens, before + 1, case);
    assert_eq!(
        last_ends(&store),
        Some((LSN_LIMIT + 1, LSN_LIMIT + 1)),
        "{case}: the block stands certified at the stop"
    );
}

#[test]
fn a_spent_open_whose_certification_the_store_refuses_sets_the_latch_and_refuses_an_invalidate_meanwhile()
 {
    let refused = WriteRefused::Store(StoreError::Refused(Refusal::Unsent));
    assert_latched_behind(Lapse::Arm(Arm::Unsent), refused, "refused");
}

#[test]
fn a_spent_open_whose_certification_reply_is_lost_sets_the_latch_and_refuses_an_invalidate_meanwhile()
 {
    let unknown = WriteRefused::Store(StoreError::Unknown);
    for commit in [true, false] {
        let lost = Lapse::Arm(Arm::Timeout { commit });
        assert_latched_behind(lost, unknown, &format!("lost reply, commit {commit}"));
    }
}

#[test]
fn a_spent_open_whose_certification_loses_its_version_to_a_designation_sets_the_latch_and_the_next_round_settles_spent()
 {
    let lost = WriteRefused::Store(StoreError::Refused(Refusal::Condition));
    assert_latched_behind(Lapse::Designation, lost, "designation");
}

/// The coverage page acknowledges object 8's INVALIDATE before any open, and the entry stands covered at the `Spent`
/// stop and behind the restart's fence.
#[test]
fn an_invalidate_a_coverage_page_acknowledged_before_the_open_settled_stands_covered_behind_a_restart()
 {
    let volume = spent_volume();
    let before = shard_record(&volume.0).attempts;
    let (first, volume) = spent_tenure(volume, false, true);
    let (hold, written, acknowledged, opens) = first.early.clone().expect("the early INVALIDATE");
    assert_eq!(
        (hold, written, opens),
        (Ok(()), true, 0),
        "held and written ahead of any open"
    );
    assert_eq!(
        acknowledged,
        [(object_key(8), absent_interval())],
        "the page write acknowledged it"
    );
    assert_stopped_on_spent(&first, before + 1, "early, first");
    assert_eq!(
        first.covered,
        Some((true, false)),
        "early, first: object 8 covered at the stop"
    );
    let (second, _) = spent_tenure(volume, false, false);
    assert_stopped_on_spent(&second, before + 2, "early, restart");
    assert_eq!(
        second.covered,
        Some((true, false)),
        "the restart's fence carries the acknowledged INVALIDATE of object 8"
    );
}

#[test]
fn a_spent_refusal_settles_the_open_stopped_with_and_without_a_capture_policy_and_owes_no_reopen() {
    use crate::failover::records::CodecError;
    let coded = WriteRefused::Store(StoreError::Codec(CodecError::Field));
    staged_over(
        crate::host::serve::tests::warm_volume_certified(0),
        |mut stage| {
            for (refused, capture) in [
                (WriteRefused::Spent, true),
                (WriteRefused::Spent, false),
                (coded, true),
                (coded, false),
            ] {
                let mut duties = duties_on(&stage, capture);
                (duties.open, duties.writing) = (Open::Opening, true);
                duties.settle((Err(refused), true), Open::Opened, 0);
                let owed = (duties.capture.as_ref()).is_some_and(|capture| capture.publish_due);
                assert_eq!(
                    (duties.open, duties.open_again, owed, duties.writing),
                    (Open::Stopped, false, false, false),
                    "{refused:?}, capture {capture}"
                );
                assert!(duties.observed().spent, "{refused:?}, capture {capture}");
            }
            let mut chain = capture_duties_under(&stage, policy_every(1_000_000));
            (chain.open, chain.writing) = (Open::Opening, true);
            chain.settle((Err(WriteRefused::Chain), false), Open::Opened, 0);
            let owed = (chain.capture.as_ref()).is_some_and(|capture| capture.publish_due);
            assert_eq!(
                (chain.open, chain.open_again, owed, chain.observed().spent),
                (Open::Opened, true, true, false),
                "the control: a Chain refusal under a capture policy owes a reopen"
            );
            let mut duties = duties_on(&stage, false);
            (duties.open, duties.writing) = (Open::Opening, true);
            duties.settle((Err(coded), true), Open::Opened, 0);
            let owner = stage.owner.as_mut().expect("a Live stage holds its owner");
            let mut budget = WorkBudget::new(1 << 20);
            let before = owner.invalidate(&object_key(9), 4, &mut budget).map(drop);
            let now = stage.rounds.now.get();
            let exits = [duties.turn(owner, now), duties.turn(owner, now + 1)];
            let behind = owner.invalidate(&object_key(9), 4, &mut budget).map(drop);
            assert_eq!(
                (before, exits, behind),
                (Ok(()), [None, None], Err(InvalidateError::History)),
                "the turn that adopts the next completion sets the mutation latch"
            );
        },
    );
}

#[test]
fn negative_control_an_open_without_the_spent_check_stops_on_a_codec_error_and_the_entry_reads_no_spent()
 {
    use crate::failover::records::CodecError;
    use crate::storage::checkpoint::{PLANT, Plant};
    use crate::storage::store::StoreError;
    PLANT.with(|plant| plant.set(Some(Plant::Unspent)));
    let (unchecked, _) = spent_tenure(spent_volume(), true, false);
    PLANT.with(|plant| plant.set(None));
    let coded = WriteRefused::Store(StoreError::Codec(CodecError::Field));
    assert_eq!(unchecked.opens, [Err(coded)], "the codec names the state");
    assert_eq!(unchecked.open, Open::Stopped);
    assert_eq!(
        (unchecked.observed.spent, unchecked.entry_spent),
        (false, Some(false)),
        "the report reads no spent"
    );
    assert_eq!(
        (unchecked.absent, unchecked.direct, unchecked.invalidated),
        (Some(Ok(())), Some(Ok(())), true),
        "the mutation latch follows a Spent stop alone: object 9's INVALIDATE is held and acknowledged"
    );
    assert!(
        unchecked.held >= 1 && unchecked.writes >= 1,
        "the control holds the pair and writes its page: {} held, {} writes",
        unchecked.held,
        unchecked.writes
    );
}

#[test]
fn negative_control_a_spent_stop_without_the_mutation_latch_acknowledges_an_absent_keys_invalidate()
{
    use crate::storage::checkpoint::{PLANT, Plant};
    PLANT.with(|plant| plant.set(Some(Plant::Unlatched)));
    let (unlatched, _) = spent_tenure(spent_volume(), false, false);
    PLANT.with(|plant| plant.set(None));
    assert_eq!(unlatched.opens, [Err(WriteRefused::Spent)], "one open");
    assert_eq!(
        (unlatched.open, unlatched.observed.spent),
        (Open::Stopped, true),
        "the stop stands"
    );
    assert_eq!(
        (unlatched.absent, unlatched.direct, unlatched.invalidated),
        (Some(Ok(())), Some(Ok(())), true),
        "the wire INVALIDATE is acknowledged"
    );
}

type Refused = (Result<(), InvalidateError>, Result<(), InvalidateError>);

fn refusals_at_the_stop() -> [Refused; 3] {
    use crate::failover::serving::{Cause, Event};
    staged_over(spent_volume(), |mut stage| {
        let mut duties = duties_on(&stage, false);
        let storage = stage.storage;
        let mut refusals = None;
        stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open != Open::Stopped {
                    return exit;
                }
                let mut budget = WorkBudget::new(1 << 20);
                let mut refused = |owner: &mut crate::host::serve::loop_tests::TestOwner<'_>| {
                    let direct = owner.invalidate(&object_key(9), 4, &mut budget);
                    let held = owner.invalidate_interval(
                        &object_key(9),
                        absent_interval(),
                        4,
                        &mut budget,
                    );
                    (direct.map(drop), held.map(drop))
                };
                let serving = refused(owner);
                storage.close();
                let closed = refused(owner);
                owner.authority_event(Event::Withdraw(Cause::Unheld), now);
                refusals = Some([serving, closed, refused(owner)]);
                Some(Exit::Stopped)
            },
        );
        refusals.expect("the open stopped")
    })
}

#[test]
fn the_latch_reads_history_while_the_authority_serves_and_withdrawn_once_it_withdrew() {
    use crate::storage::checkpoint::{PLANT, Plant};
    let [serving, closed, withdrawn] = refusals_at_the_stop();
    let history = Err(InvalidateError::History);
    assert_eq!(serving, (history, history), "the authority serves");
    let shut = Err(InvalidateError::Closed);
    assert_eq!(
        closed,
        (shut, history),
        "the storage closed: the direct INVALIDATE reads Closed"
    );
    let gone = Err(InvalidateError::Withdrawn);
    assert_eq!(
        withdrawn,
        (shut, gone),
        "the authority withdrew as well: the interval INVALIDATE reads Withdrawn"
    );
    PLANT.with(|plant| plant.set(Some(Plant::Unlatched)));
    let [serving, ..] = refusals_at_the_stop();
    PLANT.with(|plant| plant.set(None));
    assert_eq!(
        serving,
        (Ok(()), Ok(())),
        "the control: without the latch both INVALIDATEs of the absent key succeed"
    );
}

#[derive(Debug)]
struct Flight {
    hold: Result<(), InvalidateError>,
    held: (usize, usize),
    ended: bool,
    acknowledged: Vec<Entry>,
    covered: bool,
}

fn flight_at_the_stop(volume: (Shared, Media)) -> (Flight, (Shared, Media)) {
    use crate::storage::page_coverage::Cover;
    staged_over(volume, |mut stage| {
        let mut duties = duties_on(&stage, false);
        let store = stage.store.clone();
        let (mut flight, mut seen) = (None, None);
        stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let settled = matches!(duties.open, Open::Opened | Open::Stopped);
                if flight.is_none() && !settled && owner.readiness() == Readiness::Live {
                    let mut budget = WorkBudget::new(1 << 20);
                    let hold = owner.invalidate_interval(
                        &object_key(8),
                        absent_interval(),
                        4,
                        &mut budget,
                    );
                    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
                    let begun = owner.cover_begin(None, now).expect("the fencing stands");
                    let mut request = begun.expect("the held pair starts a page write");
                    let (before, mut acknowledged) = (page_commits(&store), Vec::new());
                    let reply = loop {
                        let reply = request.run(&mut client);
                        if page_commits(&store) > before {
                            break reply;
                        }
                        match owner.cover_end(reply, &mut acknowledged, now) {
                            Ok(Cover::Next(next)) => request = next,
                            other => panic!("the write ended ahead of its commit: {other:?}"),
                        }
                    };
                    assert!(acknowledged.is_empty(), "the committing reply is in flight");
                    flight = Some((hold.map(drop), reply, owner.held_invalidations()));
                }
                let exit = duties.turn(owner, now);
                if duties.open != Open::Stopped {
                    return exit;
                }
                let (hold, reply, held) =
                    flight.take().expect("the pair was held ahead of the stop");
                let at_stop = owner.held_invalidations();
                let mut acknowledged = Vec::new();
                let ended = owner.cover_end(reply, &mut acknowledged, now).is_ok();
                let fencing = owner.coverage_mut().expect("the fencing");
                seen = Some(Flight {
                    hold,
                    held: (held, at_stop),
                    ended,
                    acknowledged,
                    covered: !fencing.admits(&object_key(8), CacheVersion(4)),
                });
                Some(Exit::Stopped)
            },
        );
        (
            seen.expect("the open stopped"),
            (store, stage.media.clone()),
        )
    })
}

#[test]
fn a_page_write_in_flight_at_the_stop_acknowledges_nothing_and_its_committed_page_stands_behind_a_restart()
 {
    use crate::storage::checkpoint::{PLANT, Plant};
    let (flight, volume) = flight_at_the_stop(spent_volume());
    assert_eq!(
        (flight.hold, flight.held),
        (Ok(()), (1, 0)),
        "held ahead of the stop, dropped at it"
    );
    assert!(flight.ended, "the reply ends its write");
    assert_eq!(flight.acknowledged, [], "the latch acknowledges nothing");
    assert!(flight.covered, "object 8 stays covered at the stop");
    let (restart, _) = spent_tenure(volume, false, false);
    assert_eq!(
        restart.covered,
        Some((true, false)),
        "the restart's fence carries the page that committed"
    );
    PLANT.with(|plant| plant.set(Some(Plant::Unlatched)));
    let (unlatched, _) = flight_at_the_stop(spent_volume());
    PLANT.with(|plant| plant.set(None));
    assert_eq!(
        (unlatched.held, unlatched.acknowledged),
        ((1, 1), vec![(object_key(8), absent_interval())]),
        "the control: without the latch the reply acknowledges the pair"
    );
}

/// The named standby C's takeover of the shard through a fencer on the reservation table `registry`.
fn c_takes_over(
    (store, media): &(Shared, Media),
    registry: &crate::storage::gate_fixture::Control,
) {
    use crate::failover::takeover::tests::{c_host, c_pair, fence_owner, stored_c, takeover_of};
    fence_owner(store);
    let (disk, _control) = crate::host::serve::tests::host_over(registry, media, c_pair());
    let arena = crate::storage::gate_fixture::arena_with(16, 9);
    let clock = crate::storage::gate_fixture::Ticking::default();
    let mut fencer = crate::host::fencer_tests::fencer_of(disk, c_pair(), &arena, &clock);
    takeover_of(store, c_host())
        .run(
            &mut crate::storage::store_tests::client(store),
            &stored_c(),
            &mut fencer,
        )
        .expect("C's takeover");
}

/// A takeover behind a `Spent` stop. The owner's tenure stops on `Spent`. The named standby C then takes the shard
/// over: its write names C owner at `E + 1` with no standby and keeps the generation, the active volume, the
/// checkpoint, the cut and the chain. C's restart reaches `Live` warm, and its one open refuses `Spent` and stops as
/// the owner's did, with `E` raised by C's own bump alone.
#[test]
fn a_takeover_behind_a_spent_stop_keeps_the_record_s_manifest_and_its_successor_stops_the_same() {
    use crate::failover::takeover::tests::{c_host, taken};
    for capture in [true, false] {
        let volume = spent_volume();
        let before = shard_record(&volume.0);
        assert_eq!(before.standby, Some(c_host()), "premise: C is named");
        let registry = crate::host::recover_tests::own_holds();
        let world = (volume, registry);
        let tenure = spent_tenure_as(None, world, (capture, false), None, &Probes::warm());
        let (first, volume, registry) = tenure;
        let case = format!("capture {capture}");
        assert_stopped_on_spent(&first, before.attempts + 1, &format!("{case}, the owner"));
        let stopped = shard_record(&volume.0);
        c_takes_over(&volume, &registry);
        let written = shard_record(&volume.0);
        assert_eq!(
            written,
            taken(&stopped, c_host()),
            "{case}: the takeover changes the owner, E and the standby alone"
        );
        let standby = crate::host::recover_tests::Identity::standby();
        let world = (volume, registry);
        let (second, volume, _) = spent_tenure_as(
            Some(standby),
            world,
            (capture, false),
            None,
            &Probes::warm(),
        );
        assert_stopped_on_spent(
            &second,
            written.attempts + 1,
            &format!("{case}, the successor"),
        );
        let after = shard_record(&volume.0);
        assert_eq!(
            crate::failover::records::ShardRecord {
                attempts: written.attempts,
                ..after
            },
            written,
            "{case}: the successor's tenure changes E alone"
        );
    }
}

type Ended = (
    Option<crate::failover::planned::ExitKind>,
    super::step_tests::Held,
    crate::failover::records::ShardRecord,
    ((Shared, Media), crate::storage::gate_fixture::Control),
);

fn ended_behind_the_last_lsn(trigger: super::roll_tests::Trigger, left: u64, seed: u64) -> Ended {
    use super::step_tests::{Choices, Reached, run_cycle_as, warm_objects};
    let (store, media, _) = warm_volume_at(LSN_LIMIT - left, (1, 1), |replace, _| vec![replace]);
    let own = crate::failover::restart::tests::own();
    let alone = crate::failover::fresh::tests::registrant(own, 1, true);
    let registry = crate::host::fencer_tests::shared_table(vec![alone]);
    let mut held = warm_objects();
    let _run = crate::storage::device::sim::Run::hold(seed);
    let (mut choices, mut reached) = (Choices::of(seed), Reached::default());
    super::roll_tests::reset();
    super::step_tests::CYCLE_PERIOD_ONLY.with(|periodic| periodic.set(true));
    let cycled = crate::host::serve::tests::inline(|| {
        run_cycle_as(
            (
                crate::host::recover_tests::Identity::owner(),
                registry.clone(),
            ),
            (store, media),
            (&mut held, &mut choices, &mut reached),
            Some(trigger),
        )
    });
    super::step_tests::CYCLE_PERIOD_ONLY.with(|periodic| periodic.set(false));
    let (volume, _, _) = cycled.unwrap_or_else(|failure| panic!("{trigger:?}: {failure}"));
    let ended = shard_record(&volume.0);
    let kind = super::roll_tests::started_kind();
    (kind, held, ended, (volume, registry))
}

#[test]
fn the_successor_of_a_tenure_that_used_the_last_lsn_and_rolled_or_transferred_serves_its_objects_and_stops_spent()
 {
    use super::roll_tests::Trigger;
    use crate::failover::planned::ExitKind;
    use crate::host::recover_tests::Identity;
    let c = crate::failover::takeover::tests::c_host();
    let end = LSN_LIMIT + 1;
    let margin = super::step_tests::wide().margin;
    let rows = [
        (Trigger::Handoff, margin + 1, 16, true),
        (Trigger::Handoff, margin + 2, 7, false),
        (Trigger::Transfer, margin + 1, 16, true),
        (Trigger::Transfer, margin + 2, 7, false),
    ];
    for (trigger, left, seed, cut_at_the_end) in rows {
        let case = format!("{trigger:?} with {left} LSNs left, seed {seed}");
        let (kind, held, ended, world) = ended_behind_the_last_lsn(trigger, left, seed);
        let (started, successor) = match trigger {
            Trigger::Transfer => (ExitKind::Transfer { target: c }, Identity::standby()),
            _ => (ExitKind::Roll { publish: true }, Identity::owner()),
        };
        assert_eq!(kind, Some(started), "premise: {case}: the tenure's exit");
        let last = ended.ancestry.as_slice().last().copied();
        let last = last.map(|suffix| (suffix.certified, suffix.end));
        let used = match cut_at_the_end {
            true => (ended.cut, last) == (end, None),
            false => ended.cut < end && last == Some((end, end)),
        };
        assert!(
            used,
            "premise: {case}: the tenure used the last LSN and left the cut {} and the last suffix {last:?}",
            ended.cut
        );
        let keys: Vec<u8> = super::step_tests::KEYS.collect();
        let absent = keys.iter().copied().find(|n| !held.contains_key(n));
        let probes = Probes {
            absent: absent.expect("premise: a key the tenure left absent"),
            resident: *held
                .keys()
                .next()
                .expect("premise: an object the tenure held"),
            gets: keys,
        };
        let (spent, volume, _) =
            spent_tenure_as(Some(successor), world, (false, false), None, &probes);
        let opens = [Err(WriteRefused::Spent)];
        assert_eq!(
            spent.served.len(),
            probes.gets.len(),
            "{case}: every GET ended"
        );
        for got in spent.served.iter().cloned() {
            let judged = super::step_tests::judged(&held, got);
            assert_eq!(
                judged,
                Ok(()),
                "{case}: the successor serves what the tenure held"
            );
        }
        assert_refuses_behind_the_stop(&spent, &opens, ended.attempts + 1, &case);
        let after = shard_record(&volume.0);
        assert_eq!(
            crate::failover::records::ShardRecord {
                attempts: ended.attempts,
                ..after
            },
            ended,
            "{case}: the successor's tenure changes E alone"
        );
    }
}

/// The kind of the planned request a case delivers, from the shard record at the stop.
type Asked = fn(&crate::failover::records::ShardRecord) -> crate::failover::planned::Kind;

/// What a tenure under a capture policy, a roll cap and a request intake did behind its `Spent` stop.
#[derive(Debug)]
struct Behind {
    opens: Vec<Result<bool, WriteRefused>>,
    /// The open, the driver's spent flag and the owner entry's, on the tenure's last turn.
    stopped: (Open, bool, Option<bool>),
    /// The binding the ledger gave each request the intake decoded.
    bound: Vec<crate::failover::planned::Binding>,
    /// The tracked exit's status on the tenure's last turn, and the reason of the last resume.
    status: Option<crate::failover::report::ExitStatus>,
    resumed: Option<crate::failover::report::Resume>,
    /// The reason of the last resume as it read on the turn that began the mutations.
    resumed_ahead: Option<crate::failover::report::Resume>,
    /// Whether the owner stood in a drain stage at the end of any turn.
    drained: bool,
    /// The shard record at the stop and at the tenure's end.
    records: [crate::failover::records::ShardRecord; 2],
    /// The shard record's, the volume record's and the coverage pages' commits from the stop to the tenure's end.
    writes: usize,
    /// The FILL of object 9 and the INVALIDATE of object 1, each tried once [`SETTLED`] view periods passed behind
    /// the stop.
    fill: Option<Result<(), FillReserveError>>,
    invalidate: Option<Result<(), InvalidateError>>,
    /// The INVALIDATE of object 9, an absent key that the mutation latch alone refuses, tried beside that of object
    /// 1.
    absent: Option<Result<(), InvalidateError>>,
    /// The INVALIDATE of object 9 on the turn that resumed the tenure, ahead of every later adoption, which sets the
    /// latch again; `None` for a tenure that never resumed.
    absent_at_resume: Option<Result<(), InvalidateError>>,
    /// The GETs of objects 1 and 2, sent after those mutations.
    served: Vec<(u8, Fetched, Vec<u8>)>,
    /// Whether the capture's starts stood open, none refused for the rest of the tenure, on the turn that found the
    /// open stopped.
    starts_open: bool,
    /// Whether the capture policy's time trigger read due on a turn behind the stop.
    due: bool,
    /// Whether the capture refuses every later start at the tenure's end.
    halted: bool,
    /// The turns behind the stop that ended with a capture pass under way, and the Publishes that committed.
    passes: (u32, u64),
}

/// The view periods behind the stop after which [`behind_the_stop`] tries its mutations.
const SETTLED: u64 = 4;

/// One tenure over [`spent_volume`] under a capture policy with the time ceiling `time_ceiling_ns`, a roll cap and a
/// request intake. On the turn that finds the open stopped it delivers the request `asked` names, sealed for the
/// tenure the record names. On the turn that resumes the tenure it tries an INVALIDATE of object 9, an absent key
/// that the mutation latch alone refuses. [`SETTLED`] view periods later it reads the reason of the last resume,
/// tries a FILL, an INVALIDATE of object 1 and one of object 9, and then GETs objects 1 and 2. It ends once those
/// GETs ended and twelve view periods passed behind the stop.
fn behind_the_stop(time_ceiling_ns: u64, asked: Option<Asked>) -> Behind {
    use super::capture::{Pass, nanos};
    use super::transfer_tests::{bindings, key, sealed};
    staged_over(spent_volume(), |mut stage| {
        let cap = super::roll_tests::deadline();
        let duties = capture_duties_under(&stage, policy_every(time_ceiling_ns));
        let mut duties = duties.rolling(cap, 0).requesting(key(), cap);
        let (store, storage) = (stage.store.clone(), stage.storage);
        super::roll_tests::reset();
        drop(bindings());
        let stopped = Cell::new(None::<(u64, usize)>);
        let gets = RefCell::new(GetRun::new(&[1, 2]));
        let (mutated, got, ended) = (Cell::new(false), Cell::new(false), Cell::new(false));
        let (mut fill, mut invalidate, mut at_stop) = (None, None, None);
        let (mut absent, mut absent_at_resume) = (None, None);
        let mut resumed_ahead = None;
        let (mut drained, mut status, mut entry_spent) = (false, None, None);
        let (mut starts_open, mut due, mut passes) = (false, false, 0);
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                if mutated.get() && !got.get() {
                    got.set(gets.borrow_mut().turn(rounds));
                }
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if absent_at_resume.is_none() && super::roll_tests::resumed_reason().is_some() {
                    let mut budget = WorkBudget::new(1 << 20);
                    let refused = owner.invalidate(&object_key(9), 4, &mut budget);
                    absent_at_resume = Some(refused.map(drop));
                }
                drained |= owner.draining().is_some();
                if duties.open == Open::Stopped && stopped.get().is_none() {
                    stopped.set(Some((now, commits(&store))));
                    let capture = duties.capture.as_ref().expect("a capture policy");
                    starts_open = capture.start_at != u64::MAX;
                    let record = shard_record(&store);
                    if let Some(asked) = asked {
                        duties.deliver(&sealed(&record, asked(&record), 1));
                    }
                    at_stop = Some(record);
                }
                let Some((at, _)) = stopped.get() else {
                    return exit;
                };
                let capture = duties.capture.as_ref().expect("a capture policy");
                due |= capture.policy.due(nanos(now), false, false);
                passes += u32::from(!matches!(capture.pass, Pass::Idle));
                let entry = owner.report_entry(now, &duties.observed());
                status = entry.and_then(|entry| entry.exit).map(|exit| exit.status);
                entry_spent = entry.map(|entry| entry.spent);
                if now < at + SETTLED * VIEW_US {
                    return exit;
                }
                resumed_ahead.get_or_insert_with(super::roll_tests::resumed_reason);
                if fill.is_none() {
                    let key = object_key(9);
                    let asked = crate::storage::owner_fixture::reserve_at(
                        storage,
                        &key,
                        CacheVersion(0),
                        4,
                        40,
                    );
                    fill = Some(asked.map(drop));
                } else if invalidate.is_none() {
                    let mut budget = WorkBudget::new(1 << 20);
                    let refused = owner.invalidate(&object_key(1), 4, &mut budget);
                    invalidate = Some(refused.map(drop));
                    let refused = owner.invalidate(&object_key(9), 4, &mut budget);
                    absent = Some(refused.map(drop));
                    mutated.set(true);
                }
                ended.set(got.get() && now >= at + 12 * VIEW_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (_, commits_at_stop) = stopped.get().expect("the open stopped");
        let capture = duties.capture.as_ref().expect("a capture policy");
        Behind {
            opens: duties.lane.inline_mut().opens().to_vec(),
            stopped: (duties.open, duties.observed().spent, entry_spent),
            bound: bindings(),
            status,
            resumed: super::roll_tests::resumed_reason(),
            resumed_ahead: resumed_ahead.flatten(),
            drained,
            records: [at_stop.expect("the open stopped"), shard_record(&store)],
            writes: commits(&store) - commits_at_stop,
            fill,
            invalidate,
            absent,
            absent_at_resume,
            served: gets.into_inner().done,
            starts_open,
            due,
            halted: capture.start_at == u64::MAX,
            passes: (passes, capture.published),
        }
    })
}

/// Asserts what every tenure of [`behind_the_stop`] holds: one open that refuses `Spent`, the open stopped and the
/// entry reading `spent` at the end, no write behind the stop and the shard record as the stop left it, the
/// mutations refused `History`, the hits served, and no capture pass.
fn assert_stands_stopped(behind: &Behind, case: &str) {
    assert_eq!(behind.opens, [Err(WriteRefused::Spent)], "{case}: one open");
    assert_eq!(
        behind.stopped,
        (Open::Stopped, true, Some(true)),
        "{case}: the open stands stopped and the entry reads spent"
    );
    assert_eq!(behind.writes, 0, "{case}: no write behind the stop");
    assert_eq!(
        behind.records[1], behind.records[0],
        "{case}: the shard record stands as the stop left it"
    );
    assert_eq!(
        behind.fill,
        Some(Err(FillReserveError::Bootstrapping)),
        "{case}"
    );
    assert_eq!(
        behind.invalidate,
        Some(Err(InvalidateError::History)),
        "{case}"
    );
    assert_eq!(
        behind.absent,
        Some(Err(InvalidateError::History)),
        "{case}: the latch refuses the absent key's INVALIDATE"
    );
    let hits = [
        (1, Fetched::Complete, replaced(1)),
        (2, Fetched::Complete, replaced(2)),
    ];
    assert_eq!(behind.served, hits, "{case}: hits from the warm load");
    assert_eq!(behind.passes, (0, 0), "{case}: no capture pass ran");
}

/// Runs the planned request `asked` names behind a `Spent` stop and asserts that the ledger accepts it and that it
/// resumes `cut` with no drain stage, ahead of the mutations: the record keeps its owner, its standby and `E`, the
/// open ran once, and the tenure goes on serving hits and refusing mutations behind the resume. The capture's time
/// trigger never falls due and its starts stay open, so the request resumes on the stopped open alone. The latch
/// stands through the resume: the absent key's INVALIDATE on the resume's own turn refuses `History`, ahead of the
/// next adopted completion, which sets the latch again.
fn assert_resumes_cut(asked: Asked, case: &str) {
    use crate::failover::planned::Binding;
    use crate::failover::report::{ExitStatus, Resume};
    let behind = behind_the_stop(super::step_tests::NEVER, Some(asked));
    assert_eq!(behind.bound, [Binding::Accept], "{case}: accepted");
    assert!(
        behind.starts_open && !behind.due,
        "{case}, premise: the capture's starts stood open at the stop and its trigger never fell due"
    );
    assert_eq!(
        (behind.status, behind.resumed),
        (Some(ExitStatus::Resumed(Resume::Cut)), Some(Resume::Cut)),
        "{case}: resumed before any drain"
    );
    assert!(!behind.drained, "{case}: no drain stage");
    assert!(!behind.halted, "{case}: the resume asked no capture start");
    assert_eq!(
        behind.resumed_ahead,
        Some(Resume::Cut),
        "{case}: resumed ahead of the mutations"
    );
    assert_eq!(
        behind.absent_at_resume,
        Some(Err(InvalidateError::History)),
        "{case}: the latch stands through the resume"
    );
    assert_stands_stopped(&behind, case);
}

/// A planned transfer to the named standby, requested behind a `Spent` stop: [`assert_resumes_cut`].
#[test]
fn a_transfer_requested_behind_a_spent_stop_resumes_cut_with_no_drain_and_no_write() {
    use crate::failover::planned::Kind;
    let transfer: Asked = |record| Kind::Transfer {
        target: record.standby.expect("the record names a standby"),
    };
    assert_resumes_cut(transfer, "transfer");
}

/// A same-host restart requested behind a `Spent` stop: [`assert_resumes_cut`].
#[test]
fn a_restart_requested_behind_a_spent_stop_resumes_cut_with_no_drain_and_no_write() {
    assert_resumes_cut(|_| crate::failover::planned::Kind::Restart, "restart");
}

/// Capture's halt at a `Spent` stop. The capture policy's time trigger falls due behind the stop: the tenure starts
/// no pass, publishes nothing and refuses every later start, and it goes on serving hits and refusing mutations.
#[test]
fn a_capture_trigger_due_behind_a_spent_stop_starts_no_pass_and_refuses_every_later_start() {
    let behind = behind_the_stop(1_000_000, None);
    assert!(behind.due, "premise: the time trigger fell due");
    assert_eq!(
        (behind.bound.len(), behind.status, behind.drained),
        (0, None, false),
        "no request and no exit"
    );
    assert_stands_stopped(&behind, "capture due");
    assert!(behind.halted, "the capture refuses every later start");
}
