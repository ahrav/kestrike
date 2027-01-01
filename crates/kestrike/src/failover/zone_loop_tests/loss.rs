//! CORRELATED-HOLD uses the observer's count of other impaired volumes. LOSS-NEEDS-EVIDENCE uses its run of
//! consecutive complete views for the shard and its confirmation of the loss.

use crate::failover::loss::{Decision, Health, Phase, Receipt};
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::records::{
    ERA, Layout, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::retire::Target;
use crate::failover::sim::{host, instance, layout};
use crate::failover::standbys::Entry;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::evidence::{
    ListedVolumeState, VolumeCondition, VolumeJudgement, VolumeStatus,
};
use crate::failover::zone_loop::observe::{Completeness, ShardRecords, Source};
use crate::failover::zone_loop::plan::{Survey, hold_due};
use crate::failover::zone_loop::replace::Replaced;
use crate::failover::zone_loop::sources::{AttachReply, DetachReply, Unreachable};
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::failover::zone_loop::tests::world::{Event, Provisioner, Recording, UNITS, World};
use crate::net::ownership::Shard;
use crate::storage::store::StoreError;
use crate::storage::store::sim::{Arm, AsProvisioner, AsReconciler, MemLog, Shared};
use crate::storage::store::{Client, Key, Outcome, Store, Write};

use super::actuate::Cell;
use super::config::config_of;
use super::observe::{
    Fixture, S, START, ZONE, condition, error, id, in_use, owner, owner_of, reconciler, unvalued,
    volume,
};
use super::replace::{FLIP_TICKS, receipt, record_of};
use super::survey::{reserves, roomy_fixture, state_of, surveyed};

fn enrolls(survey: &Survey, number: u32) -> bool {
    let (state, blocker) = state(survey, number);
    matches!(state, ShardState::Enrolling { .. }) && blocker.is_none()
}

fn impaired() -> VolumeCondition {
    condition(ListedVolumeState::InUse, VolumeStatus::Impaired)
}

fn creating() -> VolumeCondition {
    condition(ListedVolumeState::Creating, VolumeStatus::Ok)
}

fn unvalued_error() -> VolumeCondition {
    condition(ListedVolumeState::Error, VolumeStatus::InsufficientData)
}

fn warmed(fixture: &mut Fixture) -> Survey {
    let mut last = None;
    for step in 0..10 {
        last = Some(surveyed(fixture, START + step * 10 * S));
    }
    let survey = last.unwrap();
    assert!(!survey.plan().holds.warm_up);
    survey
}

fn state(survey: &Survey, number: u32) -> (ShardState, Option<Blocker>) {
    state_of(survey.plan(), number)
}

fn judgement(survey: &Survey, number: u32) -> VolumeJudgement {
    let shards = &survey.observation().zone.as_ref().unwrap().shards;
    let view = shards.iter().find(|view| view.shard == id(number)).unwrap();
    view.records.as_ref().unwrap().as_ref().unwrap().judgement
}

/// The judgement of a shard whose active volume reads lost.
fn judged_lost(others: usize, complete: bool, streak: u32, confirmed: bool) -> VolumeJudgement {
    VolumeJudgement {
        health: Some(Health::Lost),
        others,
        complete,
        streak,
        confirmed,
    }
}

fn held() -> (ShardState, Option<Blocker>) {
    (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold))
}

fn replacing() -> (ShardState, Option<Blocker>) {
    (ShardState::Replacing { phase: Phase::Open }, None)
}

fn unconfirmed() -> (ShardState, Option<Blocker>) {
    (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed))
}

fn orphan() -> VolumeId {
    VolumeId::new("vol-0e").unwrap()
}

fn provision(store: &Shared, volume: VolumeId) {
    let unnamed = crate::failover::reconcile_tests::unnamed(volume, layout());
    owner(store).create(Key::Volume(volume), unnamed).unwrap();
}

fn retire_record(store: &Shared, volume: VolumeId) {
    let mut client = owner(store);
    let read = client.read::<VolumeRecord>(Key::Volume(volume)).unwrap();
    let next = VolumeRecord {
        state: VolumeState::Retired,
        ..read.value().clone()
    };
    client.replace(&read, next).unwrap();
}

pub(super) fn reads(world: &World) -> Vec<Key> {
    let events = world.events();
    let read = |seen: &Event| match seen {
        Event::Read(key) => Some(*key),
        _ => None,
    };
    events.iter().filter_map(read).collect()
}

/// The census and every read of both shards' records pass; the next read, the first lookup, fails.
fn fail_first_lookup(fixture: &Fixture) {
    for _ in 0..7 {
        fixture.store.schedule(Arm::Pass);
    }
    fixture.store.schedule(Arm::Unavailable);
}

/// The check flags planned provisioning beside another listed volume whose record state is below `Retired` and
/// that meets either condition: its status differs from `Ok`, or its listed state falls outside
/// `{Available, InUse}`.
fn provisions_beside_impairment(survey: &Survey, world: &World, store: &Shared) -> Option<Shard> {
    let mut client = owner(store);
    let mut impaired_cache_volumes = Vec::new();
    for listed in &world.volumes {
        let condition = listed.condition;
        let bad = condition.status != VolumeStatus::Ok
            || !matches!(
                condition.state,
                ListedVolumeState::Available | ListedVolumeState::InUse
            );
        let record = client.read::<VolumeRecord>(Key::Volume(listed.volume));
        let cache = record.is_ok_and(|read| read.value().state < VolumeState::Retired);
        if bad && cache {
            impaired_cache_volumes.push(listed.volume);
        }
    }
    let view = survey.observation().zone.as_ref().ok()?;
    survey.plan().shards.iter().find_map(|plan| {
        let provisions = plan.state == ShardState::Replacing { phase: Phase::Open };
        let active = view.shards.iter().find(|shard| shard.shard == plan.shard)?;
        let active = active.records.as_ref().ok()?.as_ref()?.record.active;
        let beside = impaired_cache_volumes
            .iter()
            .any(|&volume| volume != active);
        (provisions && beside).then_some(plan.shard)
    })
}

#[test]
fn a_loss_beside_an_unread_shard_s_impaired_volume_holds() {
    for (neighbor, expected) in [(impaired(), held()), (in_use(), unconfirmed())] {
        let mut fixture = roomy_fixture(6, 2);
        fixture.world.volume(volume(1), neighbor);
        fixture.world.volume(volume(2), error());
        warmed(&mut fixture);
        fixture.store.schedule(Arm::Pass);
        fixture.store.schedule(Arm::Unavailable);
        let survey = surveyed(&mut fixture, START + 100 * S);
        let shards = &survey.observation().zone.as_ref().unwrap().shards;
        assert!(shards[0].records.is_err(), "shard 1's records are unread");
        let unavailable = Source::Store(StoreError::Unavailable);
        let unobserved = (
            ShardState::Unobserved(unavailable),
            Some(Blocker::StoreUnavailable),
        );
        assert_eq!(state(&survey, 1), unobserved);
        let status = survey.status();
        let row = status.shards[0];
        assert_eq!(
            (row.state, row.blocker, row.target),
            (unobserved.0, unobserved.1, None)
        );
        assert_eq!((status.census, status.inflight), (Some(0), Some(0)));
        assert!(!status.complete.store);
        assert_eq!(state(&survey, 2), expected, "{neighbor:?}");
        assert_eq!(judgement(&survey, 2).streak, 0);
        let breach = provisions_beside_impairment(&survey, &fixture.world, &fixture.store);
        assert_eq!(breach, None);
        if expected == held() {
            let mut planted = survey.clone();
            let shard = Shard::new(2).unwrap();
            let row = planted
                .edit()
                .plan
                .shards
                .iter_mut()
                .find(|plan| plan.shard == shard);
            row.unwrap().state = ShardState::Replacing { phase: Phase::Open };
            let caught = provisions_beside_impairment(&planted, &fixture.world, &fixture.store);
            assert_eq!(caught, Some(shard), "the planted control");
        } else {
            let survey = surveyed(&mut fixture, START + 110 * S);
            assert_eq!(state(&survey, 2), unconfirmed(), "one complete view");
            let survey = surveyed(&mut fixture, START + 120 * S);
            assert_eq!(state(&survey, 2), replacing(), "two complete views");
        }
    }
}

#[test]
fn an_unnamed_cache_volume_counts_beside_a_loss_until_its_record_retires() {
    let foreign = VolumeId::new("vol-0d").unwrap();
    let scene = |recorded: bool, retired: bool| {
        let mut fixture = roomy_fixture(6, 2);
        if recorded {
            provision(&fixture.store, orphan());
        }
        if retired {
            retire_record(&fixture.store, orphan());
        }
        let listed = if recorded { orphan() } else { foreign };
        fixture.world.volume(listed, creating());
        fixture.world.volume(volume(2), error());
        let survey = warmed(&mut fixture);
        let breach = provisions_beside_impairment(&survey, &fixture.world, &fixture.store);
        assert_eq!(breach, None, "recorded {recorded}, retired {retired}");
        state(&survey, 2)
    };
    assert_eq!(scene(true, false), held(), "an unnamed cache volume");
    assert_eq!(
        scene(false, false),
        replacing(),
        "a volume of another workload"
    );
    assert_eq!(scene(true, true), replacing(), "a retired cache volume");
}

/// An unnamed cache volume with no status value may be impaired, so an isolated loss beside it waits for its value.
#[test]
fn an_unvalued_unnamed_cache_volume_leaves_an_isolated_loss_unconfirmed() {
    let mut fixture = roomy_fixture(6, 2);
    provision(&fixture.store, orphan());
    fixture.world.volume(orphan(), unvalued());
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    assert_eq!(state(&survey, 2), unconfirmed());
    let judged = judgement(&survey, 2);
    assert_eq!(
        (judged.others, judged.complete, judged.streak),
        (0, false, 0)
    );
    let breach = provisions_beside_impairment(&survey, &fixture.world, &fixture.store);
    assert_eq!(breach, None);
    fixture.world.volume(orphan(), in_use());
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert_eq!(state(&survey, 2), unconfirmed(), "one complete view");
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(state(&survey, 2), replacing(), "two complete views");
}

/// Every impaired or lost unnamed cache volume adds one to the count.
#[test]
fn every_unnamed_impaired_or_lost_cache_volume_counts() {
    let lost = VolumeId::new("vol-0d").unwrap();
    let mut fixture = roomy_fixture(6, 2);
    provision(&fixture.store, orphan());
    provision(&fixture.store, lost);
    fixture.world.volume(orphan(), creating());
    fixture.world.volume(lost, error());
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    let tick = fixture.zone.ticks;
    assert_eq!(fixture.zone.volumes.health(lost, tick), Some(Health::Lost));
    assert_eq!(state(&survey, 2), held());
    assert_eq!(judgement(&survey, 2).others, 2);
    assert_eq!(judgement(&survey, 1).others, 3);
    let unavailable: Vec<VolumeId> = fixture.zone.volumes.unavailable(tick).collect();
    assert_eq!(unavailable, [lost, orphan(), volume(2)]);
    assert_eq!(fixture.zone.volumes.unavailable(tick + 1).count(), 0);
    fixture.world.faults.volumes = true;
    surveyed(&mut fixture, START + 100 * S);
    let tick = fixture.zone.ticks;
    assert_eq!(fixture.zone.volumes.unavailable(tick).count(), 0);
}

#[test]
fn an_isolated_loss_provisions_after_a_run_of_complete_views() {
    let mut fixture = roomy_fixture(6, 2);
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    assert_eq!(judgement(&survey, 2), judged_lost(0, true, 10, true));
    assert_eq!(state(&survey, 2), replacing());
    fixture.world.volume(volume(1), unvalued());
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert_eq!(
        judgement(&survey, 2),
        judged_lost(0, false, 0, true),
        "an incomplete view"
    );
    assert_eq!(state(&survey, 2), unconfirmed(), "an incomplete view");
    fixture.world.volume(volume(1), in_use());
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(
        judgement(&survey, 2),
        judged_lost(0, true, 1, true),
        "one complete view"
    );
    assert_eq!(state(&survey, 2), unconfirmed(), "one complete view");
    let survey = surveyed(&mut fixture, START + 111 * S);
    assert_eq!(judgement(&survey, 2).streak, 1, "a repeat inside the tick");
    assert_eq!(
        judgement(&survey, 2),
        judged_lost(0, true, 1, true),
        "a repeat inside the tick"
    );
    assert_eq!(state(&survey, 2), unconfirmed(), "a repeat inside the tick");
    let survey = surveyed(&mut fixture, START + 120 * S);
    assert_eq!(judgement(&survey, 2).streak, 2);
    assert_eq!(
        judgement(&survey, 2),
        judged_lost(0, true, 2, true),
        "two complete views"
    );
    assert_eq!(state(&survey, 2), replacing(), "two complete views");
    let refused = (fixture.zone).survey(Err(Unreachable), &mut fixture.world, START + 130 * S);
    assert!(refused.observation().zone.is_err());
    let survey = surveyed(&mut fixture, START + 140 * S);
    assert_eq!(
        judgement(&survey, 2).streak,
        1,
        "after a failed directory read"
    );
}

#[test]
fn a_volume_in_state_error_with_no_status_value_provisions_alone_and_holds_beside_a_second_one() {
    let mut fixture = roomy_fixture(6, 2);
    fixture.world.volume(volume(2), unvalued_error());
    let survey = warmed(&mut fixture);
    assert_eq!(judgement(&survey, 2), judged_lost(0, true, 10, true));
    assert_eq!(state(&survey, 2), replacing());
    assert_eq!(judgement(&survey, 1).health, Some(Health::Available));
    fixture.world.volume(volume(1), unvalued());
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert_eq!(judgement(&survey, 2), judged_lost(0, false, 0, true));
    assert_eq!(
        state(&survey, 2),
        unconfirmed(),
        "a neighbor with no health"
    );
    assert_eq!(judgement(&survey, 1).health, None);
    fixture.world.volume(volume(1), unvalued_error());
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(judgement(&survey, 1).health, Some(Health::Impaired));
    assert_eq!(judgement(&survey, 2), judged_lost(1, true, 1, true));
    assert_eq!(state(&survey, 2), held(), "a neighbor in state error");
    for step in 12..16 {
        let survey = surveyed(&mut fixture, START + step * 10 * S);
        let (first, second) = (judgement(&survey, 1), judgement(&survey, 2));
        assert_eq!((first.health, first.others), (Some(Health::Lost), 1));
        assert_eq!((second.health, second.others), (Some(Health::Lost), 1));
        assert_ne!(state(&survey, 1), replacing(), "{step}");
        assert_eq!(state(&survey, 2), held(), "{step}");
    }
    let survey = surveyed(&mut fixture, START + 160 * S);
    assert_eq!(state(&survey, 1), held());
}

/// A call that could not judge a shard gives it no credit for the tick, so a complete retry inside the tick starts
/// no run.
#[test]
fn a_retry_inside_a_tick_after_a_failed_read_of_the_shard_earns_no_credit() {
    let mut fixture = roomy_fixture(6, 2);
    fixture.world.volume(volume(2), error());
    warmed(&mut fixture);
    for _ in 0..4 {
        fixture.store.schedule(Arm::Pass);
    }
    fixture.store.schedule(Arm::Unavailable);
    let survey = surveyed(&mut fixture, START + 100 * S);
    let shards = &survey.observation().zone.as_ref().unwrap().shards;
    assert!(shards[1].records.is_err(), "shard 2's records are unread");
    let survey = surveyed(&mut fixture, START + 101 * S);
    assert_eq!(judgement(&survey, 2).streak, 0, "a retry inside the tick");
    assert_eq!(
        judgement(&survey, 2),
        judged_lost(0, true, 0, false),
        "a retry inside the tick"
    );
    assert_eq!(state(&survey, 2), unconfirmed());
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(
        judgement(&survey, 2),
        judged_lost(0, true, 1, false),
        "one complete view"
    );
    assert_eq!(state(&survey, 2), unconfirmed(), "one complete view");
    let survey = surveyed(&mut fixture, START + 120 * S);
    assert_eq!(
        judgement(&survey, 2),
        judged_lost(0, true, 2, true),
        "two complete views"
    );
    assert_eq!(state(&survey, 2), replacing(), "two complete views");
}

/// A census slot whose shard record the store does not hold leaves the zone view incomplete.
#[test]
fn a_census_slot_without_its_shard_record_breaks_the_run() {
    let mut fixture = roomy_fixture(6, 2);
    let mut listing = super::directory::listing(6, 3);
    listing.hosts = fixture.listing.as_ref().unwrap().hosts.clone();
    fixture.listing = Some(listing);
    let third = ShardRecord {
        shard: id(3),
        active: volume(3),
        owner: owner_of(3, 6),
        spare: None,
        ..crate::storage::store_tests::record()
    };
    let slot = Entry {
        target: Target::of(&ShardRecord {
            attempts: 1,
            ..third
        }),
        host: host(1),
    };
    let census = crate::failover::standbys::tests::listing(ZONE, id(3), slot);
    let open = Client::open(AsReconciler(fixture.store.clone()), MemLog::default());
    open.unwrap().create(Key::Standbys(ZONE), census).unwrap();
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    assert!(matches!(
        survey.observation().zone.as_ref().unwrap().shards[2].records,
        Ok(None)
    ));
    assert_eq!(judgement(&survey, 2).streak, 0);
    assert_eq!(state(&survey, 2), unconfirmed());
    let mut provisioner = Reconciler::new(
        Client::open(AsProvisioner(fixture.store.clone()), MemLog::default()).unwrap(),
    );
    provisioner.create_shard_witnessed(third).unwrap();
    provision(&fixture.store, volume(3));
    let attached = reconciler(&fixture.store).record_attach(volume(3), third.owner, ERA);
    attached.unwrap();
    fixture.world.volume(volume(3), in_use());
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert_eq!(judgement(&survey, 2).streak, 1);
    assert_eq!(state(&survey, 2), unconfirmed(), "one complete view");
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(state(&survey, 2), replacing(), "two complete views");
}

/// The run belongs to the active volume it was measured for; a new active volume starts its own.
#[test]
fn a_change_of_active_volume_restarts_the_run() {
    let mut fixture = roomy_fixture(6, 2);
    let gate = StandbyGate::qualified();
    let evidence = (volume(1), Health::Lost);
    let opened = reconciler(&fixture.store).replacement(&gate, id(1), evidence, 0, layout());
    opened.unwrap();
    let spare = fixture.spare();
    fixture.world.volume(spare, error());
    let survey = warmed(&mut fixture);
    let judged = judgement(&survey, 2);
    assert_eq!(
        (judged.health, judged.streak),
        (Some(Health::Available), 10)
    );
    let read = owner(&fixture.store).read::<ShardRecord>(Key::Shard(id(2)));
    let target = Target::of(read.unwrap().value());
    reconciler(&fixture.store)
        .flip(&gate, id(2), target)
        .unwrap();
    let survey = surveyed(&mut fixture, START + 100 * S);
    let records = survey.observation().zone.as_ref().unwrap().shards[1]
        .records
        .as_ref();
    assert_eq!(records.unwrap().as_ref().unwrap().record.active, spare);
    let judged = judgement(&survey, 2);
    assert_eq!((judged.health, judged.others), (Some(Health::Lost), 0));
    assert_eq!(judged.streak, 1);
    assert_eq!(judged, judged_lost(0, true, 1, false), "one complete view");
    assert_eq!(state(&survey, 2), unconfirmed(), "one complete view");
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(
        judgement(&survey, 2),
        judged_lost(0, true, 2, true),
        "two complete views"
    );
    assert_eq!(state(&survey, 2), replacing(), "two complete views");
}

/// Beside another impaired volume, the planner holds a replacement only after consecutive complete views confirm
/// the loss. The hold persists on a later incomplete view while the same active volume reads lost.
#[test]
fn a_correlated_loss_holds_only_once_confirmed() {
    let mut fixture = roomy_fixture(6, 2);
    provision(&fixture.store, orphan());
    fixture.world.volume(orphan(), creating());
    fixture.world.volume(volume(1), unvalued());
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    let judged = judgement(&survey, 2);
    assert_eq!((judged.others, judged.complete), (1, false));
    assert_eq!(state(&survey, 2), unconfirmed(), "never a complete view");
    fixture.world.volume(volume(1), in_use());
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert_eq!(
        judgement(&survey, 2),
        judged_lost(1, true, 1, false),
        "one complete view"
    );
    assert_eq!(state(&survey, 2), unconfirmed(), "one complete view");
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(
        judgement(&survey, 2),
        judged_lost(1, true, 2, true),
        "two complete views"
    );
    assert_eq!(state(&survey, 2), held(), "two complete views");
    fixture.world.volume(volume(1), unvalued());
    let survey = surveyed(&mut fixture, START + 120 * S);
    assert!(!judgement(&survey, 2).complete);
    assert_eq!(
        judgement(&survey, 2),
        judged_lost(1, false, 0, true),
        "a confirmed loss on an incomplete view"
    );
    assert_eq!(
        state(&survey, 2),
        held(),
        "a confirmed loss on an incomplete view"
    );
}

/// A confirmed loss holds while the tick counts another impaired volume. On a tick whose only impaired neighbor
/// reads unvalued the count is zero and the view incomplete, so the isolated rule applies and the loss reads
/// unconfirmed. The confirmation carries through that tick: the hold returns on the next tick that counts the
/// neighbor impaired. Beside a neighbor that reads healthy, the loss provisions after a new run of complete views.
#[test]
fn a_confirmed_loss_whose_only_impaired_neighbor_reads_unvalued_takes_the_isolated_rule() {
    let mut fixture = roomy_fixture(6, 2);
    fixture.world.volume(volume(1), impaired());
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    assert_eq!(state(&survey, 2), held());
    fixture.world.volume(volume(1), unvalued());
    let survey = surveyed(&mut fixture, START + 100 * S);
    let judged = judgement(&survey, 2);
    assert_eq!((judged.others, judged.complete), (0, false));
    assert!(judged.confirmed);
    assert_eq!(state(&survey, 2), unconfirmed(), "an unvalued neighbor");
    fixture.world.volume(volume(1), impaired());
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(judgement(&survey, 2).streak, 1);
    assert_eq!(state(&survey, 2), held(), "the neighbor reads impaired");
    fixture.world.volume(volume(1), in_use());
    let survey = surveyed(&mut fixture, START + 120 * S);
    assert_eq!(judgement(&survey, 2).streak, 2);
    assert_eq!(state(&survey, 2), replacing(), "a healthy neighbor");
}

#[test]
fn a_loss_beside_an_impaired_replacement_in_creation_holds() {
    let mut fixture = roomy_fixture(6, 2);
    let mut reconciler = reconciler(&fixture.store);
    let gate = StandbyGate::qualified();
    let shard = Shard::new(1).unwrap();
    let evidence = (volume(1), Health::Lost);
    reconciler
        .replacement(&gate, shard, evidence, 0, layout())
        .unwrap();
    let mut provider = Provisioner::default();
    let created = reconciler.create_replacement(&gate, shard, 0, &mut provider);
    let replacement = created.unwrap().value().volume;
    fixture.world.volume(replacement, creating());
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    assert_eq!(state(&survey, 2), held());
    assert!(enrolls(&survey, 1), "{:?}", state(&survey, 1));
    let available = condition(ListedVolumeState::Available, VolumeStatus::Ok);
    fixture.world.volume(replacement, available);
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert_eq!(
        state(&survey, 2),
        replacing(),
        "beside an available replacement"
    );
    fixture
        .world
        .volumes
        .retain(|row| row.volume != replacement);
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert!(
        !judgement(&survey, 2).complete,
        "a replacement its receipt names and the listing omits has no health value"
    );
    assert_eq!(state(&survey, 2), unconfirmed());
}

/// A create whose reply was lost leaves its receipt issued and may have made a volume with no record yet, so a
/// record-less impaired volume beside an issued receipt leaves another shard's isolated loss unconfirmed. The
/// issuer's own view stays complete, so its retry of the same token can settle the create, until a second shard's
/// receipt reads issued too.
#[test]
fn a_record_less_volume_beside_an_issued_receipt_leaves_an_isolated_loss_unconfirmed() {
    let mut fixture = roomy_fixture(6, 2);
    let mut reconciler = reconciler(&fixture.store);
    let gate = StandbyGate::qualified();
    let evidence = (volume(1), Health::Lost);
    reconciler
        .replacement(&gate, id(1), evidence, 0, layout())
        .unwrap();
    let mut provider = Provisioner {
        lose: 1,
        ..Provisioner::default()
    };
    let created = reconciler.create_replacement(&gate, id(1), 0, &mut provider);
    assert!(created.is_err());
    let made = provider.created[0].1;
    let absent = owner(&fixture.store).read::<VolumeRecord>(Key::Volume(made));
    assert!(absent.is_err(), "the create wrote no volume record");
    fixture.world.volume(made, creating());
    fixture.world.shape(made, UNITS, Some(layout()));
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    assert!(enrolls(&survey, 1), "{:?}", state(&survey, 1));
    assert!(!judgement(&survey, 2).complete);
    assert_eq!(state(&survey, 2), unconfirmed());
    assert!(
        judgement(&survey, 1).complete,
        "the issuer's own possible product leaves its own view complete"
    );
    let mut other = Provisioner {
        lose: 1,
        ..Provisioner::default()
    };
    fixture.world.volume(volume(2), in_use());
    let evidence = (volume(2), Health::Lost);
    reconciler
        .replacement(&gate, id(2), evidence, 0, layout())
        .unwrap();
    assert!(
        reconciler
            .create_replacement(&gate, id(2), 0, &mut other)
            .is_err()
    );
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert!(
        !judgement(&survey, 1).complete && !judgement(&survey, 2).complete,
        "beside another shard's issued receipt the volume is unknown for both"
    );
}

/// Beside a create that got no answer, a listed volume with no record leaves another shard's isolated loss
/// unconfirmed only where its row can be that create's product: a create sends its layout tag with the request, so
/// such a row holds the tag, or tags that cannot be read and can hide it. A volume of another workload with no
/// layout tag, in creation, impaired, in `error` or with no status value yet, leaves the loss decided, as a listing
/// without that volume does. The tag counts on that volume's own row alone: a healthy volume with no record and
/// with the tag beside it changes nothing, and with the two rows' tags exchanged the loss stays unconfirmed. Of two
/// volumes in `error` with no record, the one with the tag leaves the loss unconfirmed whichever of them the loop
/// looks up first.
#[test]
fn beside_an_issued_receipt_a_volume_with_no_layout_tag_leaves_an_isolated_loss_decided() {
    let beside = |rows: &[(VolumeId, VolumeCondition, Option<Option<Layout>>)]| {
        let mut fixture = roomy_fixture(6, 2);
        let mut reconciler = reconciler(&fixture.store);
        let gate = StandbyGate::qualified();
        let evidence = (volume(1), Health::Lost);
        reconciler
            .replacement(&gate, id(1), evidence, 0, layout())
            .unwrap();
        let mut provider = Provisioner {
            lose: 1,
            ..Provisioner::default()
        };
        let created = reconciler.create_replacement(&gate, id(1), 0, &mut provider);
        assert!(created.is_err());
        for &(row, condition, tag) in rows {
            fixture.world.volume(row, condition);
            fixture.world.volumes.last_mut().unwrap().layout = tag;
        }
        fixture.world.volume(volume(2), error());
        let survey = warmed(&mut fixture);
        (judgement(&survey, 2).complete, state(&survey, 2))
    };
    let (decided, waits) = ((true, replacing()), (false, unconfirmed()));
    let (bare, tagged) = (None, Some(Some(layout())));
    assert_eq!(beside(&[]), decided, "no further volume");
    for condition in [creating(), impaired(), error(), unvalued()] {
        for (tag, read) in [(bare, decided), (tagged, waits), (Some(None), waits)] {
            let beside = beside(&[(orphan(), condition, tag)]);
            assert_eq!(beside, read, "{condition:?} with the tag {tag:?}");
        }
    }
    let second = VolumeId::new("vol-0f").unwrap();
    for (troubled, sound, read) in [(bare, tagged, decided), (tagged, bare, waits)] {
        let rows = [(orphan(), error(), troubled), (second, in_use(), sound)];
        assert_eq!(beside(&rows), read, "{troubled:?} beside {sound:?}");
    }
    for (first, last) in [(bare, tagged), (tagged, bare)] {
        let rows = [(orphan(), error(), first), (second, error(), last)];
        assert_eq!(beside(&rows), waits, "{first:?} ahead of {last:?}");
    }
}

/// A shard's judgement and row on one survey.
type Seen = (VolumeJudgement, (ShardState, Option<Blocker>));

/// Shard 2's replacement beside shard 1's unanswered create, as [`late_tag`] runs it: each part holds first what the
/// surveys ahead of the tag gave and then what the surveys that list the tag gave.
struct Late {
    /// The effects of shard 2's replacement steps.
    steps: [Vec<Replaced>; 2],
    /// What shard 2 reads on each survey.
    reads: [Vec<Seen>; 2],
    /// The phase of shard 2's receipt behind the last survey.
    phase: Option<Phase>,
}

/// A zone that may run `units` replacements at once, in which shard 1's create got no answer and made a volume with
/// no record. That volume lists in `error` and with no layout tag, and shard 2 then loses its volume. Under `flips`
/// shard 1 has flipped to a sound spare behind its create, so its receipt reads `Issued` at the generation that its
/// record holds. The listing shows the tag from the survey behind shard 2's first `shows` steps on. Each survey
/// reads every source whole, so no refused listing holds a step. From the first survey that lists the tag, shard 2's
/// records stay as they are and no create, attach or detach request goes out.
fn late_tag(units: u32, flips: bool, shows: Option<usize>) -> Late {
    let mut config = config_of(8);
    config.replacements_inflight_max = units;
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    cell.run_until(80, Cell::designated);
    let mut reconciler = reconciler(cell.store());
    let gate = StandbyGate::qualified();
    let evidence = (volume(1), Health::Lost);
    reconciler
        .replacement(&gate, id(1), evidence, 0, layout())
        .unwrap();
    cell.fixture.world.provider.lose = 1;
    let provider = &mut cell.fixture.world.provider;
    let created = reconciler.create_replacement(&gate, id(1), 0, provider);
    assert!(created.is_err());
    let made = cell.fixture.world.provider.created[0].1;
    if flips {
        let spare = VolumeId::new("vol-0f").unwrap();
        reconciler
            .provision(id(1), spare, layout(), Reach::Shared)
            .unwrap();
        let attached = reconciler.record_attach(spare, host(6), ERA).unwrap();
        let target = Target::of(&cell.shard(1));
        reconciler.add_spare(id(1), target, &attached).unwrap();
        reconciler.flip(&gate, id(1), target).unwrap();
        cell.fixture.world.volume(spare, in_use());
        cell.fixture.world.attach(spare, instance(6));
    }
    cell.fixture.world.volume(made, error());
    cell.fixture.world.volume(volume(2), error());
    let whole = Completeness {
        reports: true,
        instances: true,
        volumes: true,
        store: true,
    };
    let stands = |cell: &Cell| {
        let held = receipt(cell, 2);
        let replacement = held.as_ref().and_then(|held| held.phase.volume());
        let replacement = replacement.map(|volume| record_of(cell, volume));
        let world = &cell.fixture.world;
        let asks = |event: &&Event| matches!(event, Event::Attach(..) | Event::Detach(..));
        let asked = world.events().iter().filter(asks).count();
        let sent = (world.provider.calls, asked);
        (cell.shard(2), cell.volume(2), held, replacement, sent)
    };
    let (mut steps, mut reads) = ([vec![], vec![]], [vec![], vec![]]);
    let mut tagged = None;
    for tick in 0..FLIP_TICKS {
        if tagged.is_none() && shows == Some(steps[0].len()) {
            cell.fixture.world.shape(made, UNITS, Some(layout()));
            tagged = Some(stands(&cell));
        }
        let (survey, outcomes) = cell.tick();
        let at = usize::from(tagged.is_some());
        let own = (outcomes.iter()).filter(|outcome| outcome.step.shard() == id(2));
        steps[at].extend(own.filter_map(|outcome| outcome.replaced));
        reads[at].push((judgement(&survey, 2), state(&survey, 2)));
        assert_eq!(survey.observation().complete, whole, "tick {tick}");
        if let Some(stood) = &tagged {
            assert_eq!(stands(&cell), *stood, "tick {tick}");
        }
    }
    cell.clean();
    let issued = receipt(&cell, 1).unwrap();
    assert_eq!(issued.phase, Phase::Issued);
    let later = issued.request.generation > cell.shard(1).generation;
    assert_eq!(later, !flips, "the generation of shard 1's receipt");
    Late {
        steps,
        reads,
        phase: receipt(&cell, 2).map(|held| held.phase),
    }
}

/// While the listing shows the volume of shard 1's unanswered create with no tag, no judgement accounts for it, so
/// shard 2's loss is decided beside it and its replacement goes on to its flip. Where the tag shows behind one of the
/// steps, whichever it is, shard 2's view is incomplete from that survey on and its replacement takes no further step;
/// the steps ahead of the tag stand.
///
/// In a zone that may run one replacement at once, shard 1's issued receipt holds the one unit while its generation
/// is later than the one that shard 1's record holds: shard 2's loss is decided and its replacement takes no step. A
/// receipt of the generation that the record already holds is charged no unit, and shard 2's replacement goes on to
/// its flip there too.
#[test]
fn a_tag_that_shows_behind_a_step_holds_the_steps_that_are_left_and_takes_none_back() {
    let untagged = late_tag(2, false, None);
    let [whole, _] = &untagged.steps;
    assert!(
        matches!(
            whole[..],
            [
                Replaced::Decided(Decision::Provision(_)),
                Replaced::Created(Ok(())),
                Replaced::Recorded,
                Replaced::Requested(AttachReply::Accepted),
                Replaced::Named,
                Replaced::Fenced(DetachReply::Accepted),
                Replaced::Flipped,
            ]
        ),
        "{whole:?}"
    );
    for shows in 1..whole.len() {
        let mut late = late_tag(2, false, Some(shows));
        let taken = [whole[..shows].to_vec(), vec![]];
        assert_eq!(late.steps, taken, "behind step {shows}");
        late.reads[1].dedup();
        let phase = late.phase.unwrap();
        let waits = (
            judged_lost(0, false, 0, true),
            (ShardState::Replacing { phase }, None),
        );
        assert_eq!(late.reads[1], [waits], "behind step {shows}");
    }
    let charged = late_tag(1, false, None);
    assert_eq!(charged.steps, [vec![], vec![]], "a charged receipt");
    for (judged, row) in &charged.reads[0][1..] {
        assert_eq!(*judged, judged_lost(0, true, judged.streak, true));
        assert_eq!(*row, replacing(), "a charged receipt");
    }
    let uncharged = late_tag(1, true, None);
    assert_eq!(uncharged.steps[0], *whole, "a receipt with no unit");
}

/// A lookup that fails leaves every judgement incomplete and the tick's store source incomplete.
#[test]
fn a_failed_lookup_of_an_unnamed_volume_breaks_the_run() {
    let mut fixture = roomy_fixture(6, 2);
    provision(&fixture.store, orphan());
    fixture.world.volume(orphan(), impaired());
    fixture.world.volume(volume(2), error());
    assert_eq!(state(&warmed(&mut fixture), 2), held());
    fail_first_lookup(&fixture);
    fixture.world.log.borrow_mut().clear();
    let survey = surveyed(&mut fixture, START + 100 * S);
    let read = reads(&fixture.world);
    assert_eq!(read.len(), 8);
    assert_eq!(read.last(), Some(&Key::Volume(orphan())));
    assert!(!survey.observation().complete.store);
    let shards = &survey.observation().zone.as_ref().unwrap().shards;
    assert!(
        shards
            .iter()
            .all(|shard| matches!(shard.records, Ok(Some(_))))
    );
    let judged = judgement(&survey, 2);
    assert_eq!(
        (judged.others, judged.complete, judged.streak),
        (0, false, 0)
    );
    assert_eq!(state(&survey, 2), unconfirmed());
    retire_record(&fixture.store, orphan());
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(state(&survey, 2), unconfirmed(), "one complete view");
    let survey = surveyed(&mut fixture, START + 120 * S);
    assert_eq!(state(&survey, 2), replacing(), "two complete views");
}

/// Warm-up needs a tick whose store reads, the lookups included, all answered.
#[test]
fn warm_up_waits_for_a_tick_whose_lookups_read() {
    let mut fixture = roomy_fixture(6, 2);
    provision(&fixture.store, orphan());
    fixture.world.volume(orphan(), impaired());
    fixture.world.volume(volume(2), error());
    for step in 0..12 {
        fail_first_lookup(&fixture);
        let survey = surveyed(&mut fixture, START + step * 10 * S);
        assert!(!survey.observation().complete.store);
        assert!(survey.plan().holds.warm_up, "step {step}");
    }
    let survey = surveyed(&mut fixture, START + 120 * S);
    assert!(survey.observation().complete.store);
    assert!(!survey.plan().holds.warm_up);
}

/// Commits bytes under `key` that decode as no record, as the key's first version or its next.
pub(super) fn garble(store: &Shared, key: Key) {
    overwrite(store, key, vec![0xff; 8]);
}

/// Commits `value` under `key`, as the key's first version or its next.
pub(super) fn overwrite(store: &Shared, key: Key, value: Vec<u8>) {
    let mut store = store.clone();
    let held = store.0.borrow().current(&key).map(|item| item.version);
    let write = match held {
        Some(expect) => Write::Exact { expect, value },
        None => Write::Create(value),
    };
    assert!(matches!(store.write(&key, &write), Outcome::Committed(_)));
}

/// Warm-up waits for the reads the plan uses (`Observation::answered`) and not for the count of unnamed volumes.
/// A loop starts beside an unnamed listed volume in `error`. With a stored record that does not decode, the store
/// answered the count's read: the count reads zero and the store flag stays set. With a record whose read the
/// store leaves unanswered on every tick, the count reads unavailable and the status carries the store flag clear
/// beside it. On every tick of either loop `answered` is set, and the loop holds through the settle time and then
/// leaves warm-up.
#[test]
fn warm_up_ends_beside_an_unnamed_volume_whose_record_never_reads() {
    for unanswered in [false, true] {
        let mut fixture = roomy_fixture(6, 2);
        match unanswered {
            true => provision(&fixture.store, orphan()),
            false => garble(&fixture.store, Key::Volume(orphan())),
        }
        fixture.world.volume(orphan(), error());
        let mut last = None;
        for step in 0..10 {
            if unanswered {
                fail_first_lookup(&fixture);
            }
            let survey = surveyed(&mut fixture, START + step * 10 * S);
            let case = format!("unanswered {unanswered}, step {step}");
            let view = survey.observation().zone.as_ref().unwrap();
            let expected = match unanswered {
                true => (None, false),
                false => (Some(0), true),
            };
            assert_eq!(
                (view.unnamed, survey.status().complete.store),
                expected,
                "{case}"
            );
            assert_eq!(
                survey.observation().complete,
                survey.status().complete,
                "{case}"
            );
            assert!(survey.observation().answered, "{case}");
            if step == 0 {
                assert!(
                    survey.plan().holds.warm_up,
                    "{case}: before the settle time"
                );
            }
            last = Some(survey);
        }
        let last = last.unwrap();
        let warming = (last.plan().holds.warm_up, last.status().holds.warm_up);
        assert_eq!(warming, (false, false), "unanswered {unanswered}");
    }
}

/// A loop that starts with a loss in view beside an unnamed listed volume whose stored record does not decode
/// leaves warm-up on the tick a loop beside a record-less volume does: the store answered the lookup. The volume's
/// membership stays unknown, so the loss stays undecided on every tick, while the loop beside the record-less
/// volume provisions.
#[test]
fn warm_up_ends_beside_a_loss_and_an_unnamed_volume_whose_record_does_not_decode() {
    let mut fixture = roomy_fixture(6, 2);
    let mut control = roomy_fixture(6, 2);
    garble(&fixture.store, Key::Volume(orphan()));
    for fixture in [&mut fixture, &mut control] {
        fixture.world.volume(orphan(), impaired());
        fixture.world.volume(volume(2), error());
    }
    let mut warm = 0;
    for step in 0..60 {
        let now_us = START + step * 10 * S;
        let survey = surveyed(&mut fixture, now_us);
        let expected = surveyed(&mut control, now_us);
        assert!(survey.observation().complete.store, "step {step}");
        let warming = survey.plan().holds.warm_up;
        assert_eq!(warming, expected.plan().holds.warm_up, "step {step}");
        warm += u64::from(warming);
        let judged = judgement(&survey, 2);
        assert!(!judged.complete && !judged.confirmed, "step {step}");
        assert_eq!((judged.others, judged.streak), (0, 0), "step {step}");
        if step > 0 {
            assert_eq!(judged.health, Some(Health::Lost), "step {step}");
            assert_eq!(state(&survey, 2), unconfirmed(), "step {step}");
        }
        if step > 1 {
            assert_eq!(state(&expected, 2), replacing(), "step {step}");
        }
    }
    assert!((1..10).contains(&warm), "{warm} ticks in warm-up");
    let mut client = owner(&fixture.store);
    let read = client.read::<VolumeRecord>(Key::Volume(orphan()));
    assert!(matches!(read, Err(StoreError::Codec(_))));
}

/// A loss confirmed beside shard 1's impaired volume keeps its hold on a tick whose lookup of an unnamed listed
/// volume returns bytes that do not decode: the view is incomplete, the confirmation carries, and the count still
/// holds shard 1's volume.
#[test]
fn a_confirmed_hold_stands_beside_an_unnamed_volume_whose_record_does_not_decode() {
    let mut fixture = roomy_fixture(6, 2);
    fixture.world.volume(volume(1), impaired());
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    assert_eq!(state(&survey, 2), held());
    garble(&fixture.store, Key::Volume(orphan()));
    fixture.world.volume(orphan(), impaired());
    for step in 10..13 {
        let survey = surveyed(&mut fixture, START + step * 10 * S);
        assert!(survey.observation().complete.store, "step {step}");
        let judged = judgement(&survey, 2);
        assert_eq!((judged.others, judged.complete), (1, false), "step {step}");
        assert_eq!(state(&survey, 2), held(), "step {step}");
    }
}

/// A loss confirmed beside one unnamed impaired cache volume reads held through that volume's lookup. Once the
/// volume's record stops decoding, the volume counts nothing although the listing still shows it impaired: the
/// count is zero on an incomplete view, and the loss reads unconfirmed.
#[test]
fn a_confirmed_hold_ends_when_its_only_counted_neighbor_s_record_stops_decoding() {
    let mut fixture = roomy_fixture(6, 2);
    provision(&fixture.store, orphan());
    fixture.world.volume(orphan(), impaired());
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    assert_eq!(judgement(&survey, 2).others, 1);
    assert_eq!(state(&survey, 2), held());
    garble(&fixture.store, Key::Volume(orphan()));
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert!(survey.observation().complete.store);
    let judged = judgement(&survey, 2);
    assert_eq!((judged.others, judged.complete), (0, false));
    assert!(judged.confirmed);
    assert_eq!(state(&survey, 2), unconfirmed());
}

/// The directory omits shard 1 while its receipt reads `Open`, so each call with a loss in view rereads that
/// receipt. Once the store answers the reread with bytes that do not decode, the tick's store source stays
/// complete, shard 1 stays a remembered issuer, and shard 2's loss, which provisioned before, stays undecided.
#[test]
fn an_omitted_issuer_s_receipt_that_does_not_decode_leaves_a_loss_unconfirmed() {
    let mut fixture = roomy_fixture(6, 2);
    let gate = StandbyGate::qualified();
    let evidence = (volume(1), Health::Lost);
    reconciler(&fixture.store)
        .replacement(&gate, id(1), evidence, 0, layout())
        .unwrap();
    fixture.world.volume(volume(2), error());
    warmed(&mut fixture);
    let mut reduced = fixture.listing.clone().unwrap();
    reduced.shards.retain(|entry| entry.shard == id(2));
    reduced.version += 1;
    fixture.listing = Some(reduced);
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert_eq!(state(&survey, 2), replacing(), "the receipt reads open");
    let receipt = Key::Replacement(id(1));
    garble(&fixture.store, receipt);
    for step in 11..14 {
        fixture.world.log.borrow_mut().clear();
        let survey = surveyed(&mut fixture, START + step * 10 * S);
        assert_eq!(reads(&fixture.world).last(), Some(&receipt), "step {step}");
        assert!(survey.observation().complete.store, "step {step}");
        assert!(!judgement(&survey, 2).complete, "step {step}");
        assert_eq!(state(&survey, 2), unconfirmed(), "step {step}");
    }
}

/// The records `ZoneLoop::shard_records` reads for a shard.
const SHARD_READS: [&str; 5] = ["shard", "active", "spare", "receipt", "replacement"];

/// Stores what the named read of shard 2 needs and returns the read's key: a spare for `spare`, and a created
/// replacement of a later generation for `replacement`.
fn shard_read(fixture: &mut Fixture, read: &str) -> Key {
    match read {
        "shard" => Key::Shard(id(2)),
        "active" => Key::Volume(volume(2)),
        "spare" => Key::Volume(fixture.spare()),
        "receipt" => Key::Replacement(id(2)),
        "replacement" => {
            let mut reconciler = reconciler(&fixture.store);
            let gate = StandbyGate::qualified();
            let evidence = (volume(2), Health::Lost);
            reconciler
                .replacement(&gate, id(2), evidence, 0, layout())
                .unwrap();
            let created =
                reconciler.create_replacement(&gate, id(2), 0, &mut Provisioner::default());
            Key::Volume(created.unwrap().value().volume)
        }
        other => unreachable!("{other}"),
    }
}

fn unobserved(survey: &Survey, number: u32) -> Option<StoreError> {
    match state(survey, number) {
        (ShardState::Unobserved(Source::Store(error)), Some(Blocker::StoreUnavailable)) => {
            Some(error)
        }
        _ => None,
    }
}

/// For each record a shard read makes, a loop that starts beside stored bytes that do not decode leaves warm-up on
/// the tick a loop whose reads all decode does. The store answered every read, the shard stays unread with the
/// store blocker, and the tick's store flag stays clear.
#[test]
fn warm_up_ends_beside_a_shard_whose_record_does_not_decode() {
    for read in SHARD_READS {
        let mut fixture = roomy_fixture(6, 2);
        let mut control = roomy_fixture(6, 2);
        let key = shard_read(&mut fixture, read);
        shard_read(&mut control, read);
        garble(&fixture.store, key);
        let mut warm = 0;
        for step in 0..30 {
            let now_us = START + step * 10 * S;
            let survey = surveyed(&mut fixture, now_us);
            let expected = surveyed(&mut control, now_us);
            let warming = survey.plan().holds.warm_up;
            assert_eq!(warming, expected.plan().holds.warm_up, "{read} step {step}");
            warm += u64::from(warming);
            let observation = survey.observation();
            assert!(observation.answered, "{read} step {step}");
            assert!(!observation.complete.store, "{read} step {step}");
            let error = unobserved(&survey, 2);
            assert!(
                matches!(error, Some(StoreError::Codec(_))),
                "{read} {error:?}"
            );
        }
        assert!((1..10).contains(&warm), "{read}: {warm} ticks in warm-up");
    }
}

/// The control of the decode rule: while the store leaves the same read unanswered on every tick, warm-up holds,
/// and it ends on the first tick whose reads all answer.
#[test]
fn warm_up_waits_while_a_read_of_a_shard_s_records_goes_unanswered() {
    for read in SHARD_READS {
        let mut fixture = roomy_fixture(6, 2);
        let mut twin = roomy_fixture(6, 2);
        shard_read(&mut fixture, read);
        let key = shard_read(&mut twin, read);
        for step in 0..30 {
            twin.world.log.borrow_mut().clear();
            surveyed(&mut twin, START + step * 10 * S);
            let reads = reads(&twin.world);
            let index = reads.iter().position(|seen| *seen == key).unwrap();
            for _ in 0..index {
                fixture.store.schedule(Arm::Pass);
            }
            fixture.store.schedule(Arm::Unavailable);
            let survey = surveyed(&mut fixture, START + step * 10 * S);
            assert!(!survey.observation().answered, "{read} step {step}");
            assert!(survey.plan().holds.warm_up, "{read} step {step}");
            let error = unobserved(&survey, 2);
            assert_eq!(error, Some(StoreError::Unavailable), "{read} step {step}");
        }
        let survey = surveyed(&mut fixture, START + 300 * S);
        assert!(survey.observation().answered, "{read}");
        assert!(!survey.plan().holds.warm_up, "{read}");
    }
}

/// A census that does not decode leaves the zone unobserved, so warm-up holds on every tick.
#[test]
fn warm_up_waits_beside_a_census_that_does_not_decode() {
    let mut fixture = roomy_fixture(6, 2);
    garble(&fixture.store, Key::Standbys(ZONE));
    for step in 0..30 {
        let survey = surveyed(&mut fixture, START + step * 10 * S);
        let source = survey.observation().unobserved();
        let undecoded = matches!(source, Some(Source::Store(StoreError::Codec(_))));
        assert!(undecoded, "step {step}: {source:?}");
        assert!(!survey.observation().answered, "step {step}");
        assert!(survey.plan().holds.warm_up, "step {step}");
    }
}

/// Once warm-up has ended beside a shard whose record does not decode, the plan treats that shard as it treats any
/// unread shard. It decides no isolated loss: shard 2's lost volume, which provisions in a loop that reads shard
/// 1, stays unconfirmed. It charges the unread shard as a role of every host: with one role per host, shard 2
/// finds no standby candidate, and with room it reserves one.
#[test]
fn the_plan_beside_a_shard_whose_record_does_not_decode_decides_no_loss_and_charges_its_role() {
    let planned = |garbled: bool, lost: bool, roles_max: u32| {
        let mut fixture = roomy_fixture(6, 2);
        let mut listing = fixture.listing.clone().unwrap();
        listing.host_roles_max = roles_max;
        fixture.listing = Some(listing);
        if garbled {
            garble(&fixture.store, Key::Shard(id(1)));
        }
        if lost {
            fixture.world.volume(volume(2), error());
        }
        let survey = warmed(&mut fixture);
        let undecoded = matches!(unobserved(&survey, 1), Some(StoreError::Codec(_)));
        assert_eq!(undecoded, garbled);
        survey
    };
    let survey = planned(true, true, 10);
    assert_eq!(state(&survey, 2), unconfirmed());
    let judged = judgement(&survey, 2);
    assert_eq!(judged.health, Some(Health::Lost));
    assert!(!judged.complete && judged.streak == 0);
    assert_eq!(state(&planned(false, true, 10), 2), replacing());

    assert_eq!(reserves(planned(true, false, 10).plan()), [(2, 2)]);
    let full = planned(true, false, 1);
    assert!(reserves(full.plan()).is_empty());
    let capped = (ShardState::NoCandidate, Some(Blocker::PerHostCap));
    assert_eq!(state(&full, 2), capped);
    assert_eq!(reserves(planned(false, false, 1).plan()), [(1, 1), (2, 4)]);
}

#[test]
fn a_failed_census_reads_no_unnamed_volume() {
    let mut fixture = roomy_fixture(6, 2);
    provision(&fixture.store, orphan());
    fixture.world.volume(orphan(), impaired());
    fixture.store.schedule(Arm::Unavailable);
    fixture.world.log.borrow_mut().clear();
    let survey = surveyed(&mut fixture, START);
    assert!(survey.observation().unobserved().is_some());
    assert_eq!(reads(&fixture.world), [Key::Standbys(ZONE)]);
}

/// The lookups come last, ascending. A call whose judgements can reach a loss decision reads one per unnamed volume
/// whose health reads impaired, lost or unvalued. Any other call reads, for the count of unnamed volumes, one per
/// unnamed volume that reads impaired or lost, a volume it found with no record included on each call. A volume a
/// read record shows retired is read once, in its shard's reads.
#[test]
fn the_lookups_follow_the_shard_reads_in_ascending_order() {
    let named = ["vol-0e", "vol-0d", "vol-0c", "vol-0b"].map(|id| VolumeId::new(id).unwrap());
    let [late, early, absent, healthy] = named;
    for erring in [false, true] {
        let mut fixture = roomy_fixture(6, 2);
        for volume in [late, early, healthy] {
            provision(&fixture.store, volume);
        }
        let spare = fixture.spare();
        retire_record(&fixture.store, spare);
        fixture.world.volume(spare, impaired());
        fixture.world.volume(late, impaired());
        fixture.world.volume(early, unvalued());
        fixture.world.volume(absent, creating());
        fixture.world.volume(healthy, in_use());
        if erring {
            fixture.world.volume(volume(1), error());
        }
        fixture.world.log.borrow_mut().clear();
        surveyed(&mut fixture, START);
        let census = Key::Standbys(ZONE);
        let (first, second) = (Key::Shard(id(1)), Key::Shard(id(2)));
        let actives = [Key::Volume(volume(1)), Key::Volume(volume(2))];
        let receipts = [Key::Replacement(id(1)), Key::Replacement(id(2))];
        let mut expected = vec![census, first, second, actives[0], actives[1]];
        expected.extend([Key::Volume(spare), receipts[0], receipts[1]]);
        match erring {
            true => expected.extend([absent, early, late].map(Key::Volume)),
            false => expected.extend([absent, late].map(Key::Volume)),
        }
        assert_eq!(reads(&fixture.world), expected, "erring {erring}");
        if !erring {
            fixture.world.log.borrow_mut().clear();
            surveyed(&mut fixture, START + 10 * S);
            let mut again = vec![census, second, first, actives[1], actives[0]];
            again.extend([Key::Volume(spare), receipts[1], receipts[0]]);
            again.extend([absent, late].map(Key::Volume));
            assert_eq!(reads(&fixture.world), again, "the second call");
        }
    }
}

/// A call that skips the lookups gives no shard credit, so a run starts with the first call whose count covered the
/// unnamed volumes.
#[test]
fn a_call_without_lookups_earns_no_credit() {
    let mut fixture = roomy_fixture(6, 2);
    provision(&fixture.store, orphan());
    fixture.world.volume(orphan(), unvalued());
    let survey = warmed(&mut fixture);
    assert_eq!(judgement(&survey, 2).streak, 0);
    fixture.world.volume(orphan(), in_use());
    fixture.world.volume(volume(2), error());
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert_eq!(
        judgement(&survey, 2).streak,
        1,
        "the first call with lookups"
    );
}

/// A failed lookup leaves the later lookups in place, and their impaired volumes still count.
#[test]
fn a_failed_lookup_keeps_the_later_lookups() {
    let first = VolumeId::new("vol-0d").unwrap();
    let mut fixture = roomy_fixture(6, 2);
    provision(&fixture.store, first);
    provision(&fixture.store, orphan());
    fixture.world.volume(first, impaired());
    fixture.world.volume(orphan(), impaired());
    fixture.world.volume(volume(2), error());
    assert_eq!(state(&warmed(&mut fixture), 2), held());
    fail_first_lookup(&fixture);
    fixture.world.log.borrow_mut().clear();
    let survey = surveyed(&mut fixture, START + 100 * S);
    let read = reads(&fixture.world);
    assert_eq!(read[7..], [Key::Volume(first), Key::Volume(orphan())]);
    assert!(!survey.observation().complete.store);
    let judged = judgement(&survey, 2);
    assert_eq!((judged.others, judged.complete), (1, false));
    assert_eq!(
        state(&survey, 2),
        held(),
        "a confirmed loss beside the later volume"
    );
}

/// A directory shard the store holds no record of and the census holds no slot for leaves its peers' runs intact.
#[test]
fn a_directory_shard_with_no_record_and_no_slot_keeps_the_run() {
    let mut fixture = roomy_fixture(6, 2);
    let mut listing = super::directory::listing(6, 3);
    listing.hosts = fixture.listing.as_ref().unwrap().hosts.clone();
    fixture.listing = Some(listing);
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    let shards = &survey.observation().zone.as_ref().unwrap().shards;
    assert!(matches!(shards[2].records, Ok(None)));
    assert!(judgement(&survey, 2).streak >= 2);
    assert_eq!(state(&survey, 2), replacing());
}

/// A census read that fails gives every shard no credit for its tick, so a retry inside the tick starts no run.
#[test]
fn a_retry_inside_a_tick_after_a_failed_census_earns_no_credit() {
    let mut fixture = roomy_fixture(6, 2);
    fixture.world.volume(volume(2), error());
    warmed(&mut fixture);
    fixture.store.schedule(Arm::Unavailable);
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert!(survey.observation().unobserved().is_some());
    let survey = surveyed(&mut fixture, START + 101 * S);
    assert_eq!(judgement(&survey, 2).streak, 0, "a retry inside the tick");
    assert_eq!(state(&survey, 2), unconfirmed());
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(state(&survey, 2), unconfirmed(), "one complete view");
    let survey = surveyed(&mut fixture, START + 120 * S);
    assert_eq!(state(&survey, 2), replacing(), "two complete views");
}

/// A shard that leaves the directory and returns inside one tick starts from that tick's unjudged run.
#[test]
fn a_shard_relisted_inside_a_tick_earns_no_credit_for_it() {
    let mut fixture = roomy_fixture(6, 2);
    fixture.world.volume(volume(2), error());
    warmed(&mut fixture);
    let full = fixture.listing.clone().unwrap();
    let mut reduced = full.clone();
    reduced.shards.retain(|entry| entry.shard == id(1));
    reduced.version = full.version + 1;
    fixture.listing = Some(reduced);
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert_eq!(survey.observation().zone.as_ref().unwrap().shards.len(), 1);
    let mut relisted = full;
    relisted.version += 2;
    fixture.listing = Some(relisted);
    let survey = surveyed(&mut fixture, START + 101 * S);
    assert_eq!(judgement(&survey, 2).streak, 0, "relisted inside the tick");
    assert_eq!(state(&survey, 2), unconfirmed());
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(state(&survey, 2), unconfirmed(), "one complete view");
    let survey = surveyed(&mut fixture, START + 120 * S);
    assert_eq!(state(&survey, 2), replacing(), "two complete views");
}

/// With `loss_ticks` 3, a loss beside another impaired volume confirms on the third complete view, not the second.
#[test]
fn a_correlated_loss_confirms_on_the_configured_run() {
    let mut fixture = roomy_fixture(6, 2);
    let mut config = config_of(8);
    config.loss_ticks = 3;
    let bounds = config.validate().unwrap();
    let recording = Recording {
        inner: AsReconciler(fixture.store.clone()),
        log: fixture.world.log.clone(),
    };
    let client = Client::open(recording, MemLog::default()).unwrap();
    fixture.zone = ZoneLoop::new(Reconciler::new(client), bounds);
    provision(&fixture.store, orphan());
    fixture.world.volume(orphan(), creating());
    fixture.world.volume(volume(1), unvalued());
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    assert_eq!(judgement(&survey, 2).health, Some(Health::Lost));
    fixture.world.volume(volume(1), in_use());
    for (step, views) in [(10, 1), (11, 2)] {
        let survey = surveyed(&mut fixture, START + step * 10 * S);
        let judged = judgement(&survey, 2);
        assert_eq!((judged.streak, judged.confirmed), (views, false));
        assert_eq!(
            judged,
            judged_lost(1, true, views, false),
            "{views} complete views"
        );
        assert_eq!(state(&survey, 2), unconfirmed(), "{views} complete views");
    }
    let survey = surveyed(&mut fixture, START + 120 * S);
    let judged = judgement(&survey, 2);
    assert_eq!((judged.streak, judged.confirmed), (3, true));
    assert_eq!(
        judged,
        judged_lost(1, true, 3, true),
        "three complete views"
    );
    assert_eq!(state(&survey, 2), held(), "three complete views");
}

/// An issued receipt at the shard's own generation, after a flip to another spare, still marks a record-less volume
/// as a possible product of its create.
#[test]
fn an_issued_receipt_at_the_shard_s_generation_keeps_a_record_less_volume_unknown() {
    let mut fixture = roomy_fixture(6, 2);
    let gate = StandbyGate::qualified();
    let mut reconciler = reconciler(&fixture.store);
    let evidence = (volume(2), Health::Lost);
    reconciler
        .replacement(&gate, id(2), evidence, 0, layout())
        .unwrap();
    let mut provider = Provisioner {
        lose: 1,
        ..Provisioner::default()
    };
    let created = reconciler.create_replacement(&gate, id(2), 0, &mut provider);
    assert!(created.is_err());
    let made = provider.created[0].1;
    let spare = fixture.spare();
    let read = owner(&fixture.store).read::<ShardRecord>(Key::Shard(id(2)));
    let target = Target::of(read.unwrap().value());
    reconciler.flip(&gate, id(2), target).unwrap();
    let shard = owner(&fixture.store).read::<ShardRecord>(Key::Shard(id(2)));
    let shard = *shard.unwrap().value();
    let receipt =
        owner(&fixture.store).read::<crate::failover::loss::Receipt>(Key::Replacement(id(2)));
    let receipt = receipt.unwrap().value().clone();
    assert_eq!((shard.active, receipt.phase), (spare, Phase::Issued));
    assert_eq!(receipt.request.generation, shard.generation);
    fixture.world.volume(spare, in_use());
    fixture.world.volume(made, creating());
    fixture.world.shape(made, UNITS, Some(layout()));
    fixture.world.volume(volume(1), error());
    let survey = warmed(&mut fixture);
    assert!(!judgement(&survey, 1).complete);
    assert_eq!(state(&survey, 1), unconfirmed());
    assert!(
        !judgement(&survey, 2).complete,
        "the issuer's own view too: its receipt is of a generation its record already holds"
    );
    let available = condition(ListedVolumeState::Available, VolumeStatus::Ok);
    fixture.world.volume(made, available);
    surveyed(&mut fixture, START + 100 * S);
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(state(&survey, 1), replacing(), "beside an available volume");
}

/// With `tick_us = 1`, two calls at the same instant share a tick, so they count one error observation and one
/// complete view.
#[test]
fn calls_at_one_instant_share_a_tick_at_a_one_microsecond_period() {
    let mut fixture = roomy_fixture(6, 2);
    let mut config = config_of(8);
    config.tick_us = 1;
    let floor_us = crate::failover::zone_loop::config::DETACH_SETTLE_FLOOR_US;
    let bounds = config.validate_under_settle_floor(floor_us).unwrap();
    assert_eq!(bounds.config().loss_ticks, 2);
    let recording = Recording {
        inner: AsReconciler(fixture.store.clone()),
        log: fixture.world.log.clone(),
    };
    let client = Client::open(recording, MemLog::default()).unwrap();
    fixture.zone = ZoneLoop::new(Reconciler::new(client), bounds);
    fixture.world.volume(volume(2), error());
    for _ in 0..2 {
        let survey = surveyed(&mut fixture, START);
        let judged = judgement(&survey, 2);
        assert_eq!((judged.health, judged.streak), (Some(Health::Impaired), 1));
        assert_eq!(state(&survey, 2).0, ShardState::VolumeImpaired);
    }
    let survey = surveyed(&mut fixture, START + 1);
    let judged = judgement(&survey, 2);
    assert_eq!((judged.health, judged.streak), (Some(Health::Lost), 2));
    assert_eq!(state(&survey, 2), replacing());
}

/// Shard 1's unresolved create blocks shard 2's replacement after the directory drops shard 1. The create lost its
/// reply and made a volume with no record, and the zone listing shows that volume in state `error`. In the `Issued`
/// history the create runs before the loop's first call. In the `Open` history the create runs after two calls
/// with shard 1 delisted, so each earlier receipt read returned `Open`. After a receipt reread fails, the tick
/// clears its store flag and continues to the volume lookup. The survey plans shard 2's replacement
/// once the receipt leaves `Issued` and the volume's record reads retired. The control lists a record-less volume
/// that carries the layout tag, as one of another store's reconciler does. With shard 1's receipt absent, the survey
/// plans shard 2's replacement.
#[test]
fn an_unresolved_create_counts_after_its_issuer_leaves_the_directory() {
    let history = |seen: Option<Phase>| {
        let mut fixture = roomy_fixture(6, 2);
        let mut reconciler = reconciler(&fixture.store);
        let gate = StandbyGate::qualified();
        let mut provider = Provisioner {
            lose: 1,
            ..Provisioner::default()
        };
        if seen.is_some() {
            let evidence = (volume(1), Health::Lost);
            reconciler
                .replacement(&gate, id(1), evidence, 0, layout())
                .unwrap();
        }
        let mut made = orphan();
        if seen == Some(Phase::Issued) {
            let created = reconciler.create_replacement(&gate, id(1), 0, &mut provider);
            assert!(created.is_err());
            made = provider.created[0].1;
        }
        if seen != Some(Phase::Open) {
            fixture.world.volume(made, error());
            fixture.world.shape(made, UNITS, Some(layout()));
        }
        fixture.world.volume(volume(2), error());
        let survey = warmed(&mut fixture);
        let listed = state(&survey, 2);
        if seen == Some(Phase::Open) {
            let read = state(&survey, 1);
            assert!(enrolls(&survey, 1), "the loop's last shard read: {read:?}");
        }
        let mut reduced = fixture.listing.clone().unwrap();
        reduced.shards.retain(|entry| entry.shard == id(2));
        reduced.version += 1;
        fixture.listing = Some(reduced);
        let mut omitted = Vec::new();
        for step in 10..16 {
            if seen == Some(Phase::Open) && step == 12 {
                let created = reconciler.create_replacement(&gate, id(1), 0, &mut provider);
                assert!(created.is_err());
                made = provider.created[0].1;
                fixture.world.volume(made, error());
                fixture.world.shape(made, UNITS, Some(layout()));
            }
            let survey = surveyed(&mut fixture, START + step * 10 * S);
            assert_eq!(survey.observation().zone.as_ref().unwrap().shards.len(), 1);
            omitted.push(state(&survey, 2));
        }
        (fixture, reconciler, provider, made, listed, omitted)
    };

    let held = [unconfirmed(); 6];
    let mut late = held;
    late[..2].fill(replacing());
    for (phase, at_listing, after) in [
        (Phase::Issued, unconfirmed(), held),
        (Phase::Open, replacing(), late),
    ] {
        let (mut fixture, mut reconciler, mut provider, made, listed, omitted) =
            history(Some(phase));
        assert_eq!(listed, at_listing, "while listed, last read {phase:?}");
        assert_eq!(omitted, after, "once omitted, last read {phase:?}");
        let expected = [
            Key::Standbys(ZONE),
            Key::Shard(id(2)),
            Key::Volume(volume(2)),
            Key::Replacement(id(2)),
            Key::Replacement(id(1)),
            Key::Volume(made),
        ];
        for (step, answered) in [(16, false), (17, true)] {
            if !answered {
                for _ in 0..4 {
                    fixture.store.schedule(Arm::Pass);
                }
                fixture.store.schedule(Arm::Unavailable);
            }
            fixture.world.log.borrow_mut().clear();
            let survey = surveyed(&mut fixture, START + step * 10 * S);
            // The restart read of a survey takes each listed volume with a stated layout behind an answered call.
            let restart = answered.then_some(Key::Volume(made));
            let expected: Vec<Key> = expected.into_iter().chain(restart).collect();
            assert_eq!(reads(&fixture.world), expected, "one reread, {phase:?}");
            assert_eq!(survey.observation().complete.store, answered, "{phase:?}");
            assert!(!judgement(&survey, 2).complete, "{phase:?}");
            assert_eq!(state(&survey, 2), unconfirmed(), "{phase:?}");
        }
        let gate = StandbyGate::qualified();
        let settled = reconciler.create_replacement(&gate, id(1), 0, &mut provider);
        assert!(settled.is_ok(), "{settled:?}");
        assert_eq!(
            provider.created.len(),
            1,
            "the same token names the same volume"
        );
        reconciler.retire(id(1), made).unwrap();
        let (mut states, mut rereads) = (Vec::new(), Vec::new());
        for step in 18..22 {
            fixture.world.log.borrow_mut().clear();
            let survey = surveyed(&mut fixture, START + step * 10 * S);
            states.push(state(&survey, 2));
            let receipt = |key: &&Key| **key == Key::Replacement(id(1));
            rereads.push(reads(&fixture.world).iter().filter(receipt).count());
        }
        assert_eq!(
            rereads,
            [1, 0, 0, 0],
            "{phase:?}: the reread that finds the receipt created is the last"
        );
        assert!(!fixture.zone.issuers.contains(&id(1)), "{phase:?}");
        let settled = [unconfirmed(), replacing(), replacing(), replacing()];
        assert_eq!(states, settled, "{phase:?}: one complete view, then two");
    }

    let (_, _, _, _, listed, omitted) = history(None);
    assert_eq!(listed, replacing(), "another reconciler's volume, listed");
    assert_eq!(omitted, [replacing(); 6]);
}

/// A listed issuer whose own read finds its receipt created leaves `issuers` on that read, so once the directory
/// omits the shard the loop reads its receipt no more.
#[test]
fn an_issuer_whose_receipt_reads_created_while_listed_is_not_reread_once_omitted() {
    let mut fixture = roomy_fixture(6, 2);
    let mut reconciler = reconciler(&fixture.store);
    let gate = StandbyGate::qualified();
    let evidence = (volume(1), Health::Lost);
    reconciler
        .replacement(&gate, id(1), evidence, 0, layout())
        .unwrap();
    fixture.world.volume(volume(2), error());
    warmed(&mut fixture);
    assert!(fixture.zone.issuers.contains(&id(1)), "an open receipt");
    let created = reconciler.create_replacement(&gate, id(1), 0, &mut Provisioner::default());
    assert!(created.is_ok(), "{created:?}");
    surveyed(&mut fixture, START + 100 * S);
    assert!(!fixture.zone.issuers.contains(&id(1)), "a created receipt");
    let mut reduced = fixture.listing.clone().unwrap();
    reduced.shards.retain(|entry| entry.shard == id(2));
    reduced.version += 1;
    fixture.listing = Some(reduced);
    let mut states = Vec::new();
    for step in 11..14 {
        fixture.world.log.borrow_mut().clear();
        let survey = surveyed(&mut fixture, START + step * 10 * S);
        assert_eq!(survey.observation().zone.as_ref().unwrap().shards.len(), 1);
        let read = reads(&fixture.world);
        assert!(
            !read.contains(&Key::Replacement(id(1))),
            "step {step}: {read:?}"
        );
        states.push(state(&survey, 2));
    }
    assert_eq!(states, [unconfirmed(), replacing(), replacing()]);
}

/// The count of unnamed volumes: a listed volume that reads impaired or lost, holds a record short of retired and is
/// named by no read shard record counts one, on a call that looks volumes up for a loss and on a call that does
/// not. A named impaired volume, a volume whose record reads retired and a volume with no record count nothing. A
/// retired record is read once for its volume's stay in the listing and a volume with no record on every call. A
/// call whose shard read or count read
/// fails reads the count unavailable, in the view and in the status part. A count read the store leaves unanswered
/// clears the store flag and leaves `Observation::answered` set.
#[test]
fn the_unnamed_count_reads_impaired_cache_volumes_no_shard_names() {
    let mut fixture = roomy_fixture(6, 2);
    let unnamed = |survey: &Survey| {
        let (observed, reported) = (survey.observation().complete, survey.status().complete);
        assert_eq!(
            observed, reported,
            "the status carries the observation's flags"
        );
        survey.observation().zone.as_ref().unwrap().unnamed
    };
    let lookups = |fixture: &Fixture, from: usize, volume: VolumeId| {
        let read = &reads(&fixture.world)[from..];
        read.iter()
            .filter(|key| **key == Key::Volume(volume))
            .count()
    };
    let mut at = START + 90 * S;
    let next = |fixture: &mut Fixture, at: &mut u64| {
        *at += 10 * S;
        surveyed(fixture, *at)
    };
    assert_eq!(unnamed(&warmed(&mut fixture)), Some(0));
    fixture.world.volume(volume(2), impaired());
    assert_eq!(
        unnamed(&next(&mut fixture, &mut at)),
        Some(0),
        "a named volume"
    );
    fixture.world.volume(volume(2), in_use());

    provision(&fixture.store, orphan());
    fixture.world.volume(orphan(), in_use());
    assert_eq!(
        unnamed(&next(&mut fixture, &mut at)),
        Some(0),
        "an available volume"
    );
    fixture.world.volume(orphan(), impaired());
    assert_eq!(unnamed(&next(&mut fixture, &mut at)), Some(1), "impaired");
    fixture.world.volume(orphan(), error());
    assert_eq!(unnamed(&next(&mut fixture, &mut at)), Some(1), "in error");
    fixture.world.volume(volume(2), error());
    let beside = next(&mut fixture, &mut at);
    assert_eq!(judgement(&beside, 2).others, 1);
    assert_eq!(
        unnamed(&beside),
        Some(1),
        "on a call that looks up for a loss"
    );
    fixture.world.volume(volume(2), in_use());

    fixture.store.schedule(Arm::Pass);
    fixture.store.schedule(Arm::Unavailable);
    let unread = next(&mut fixture, &mut at);
    let shards = &unread.observation().zone.as_ref().unwrap().shards;
    assert!(shards.iter().any(|shard| shard.records.is_err()));
    assert_eq!(unnamed(&unread), None, "a failed shard read");
    fail_first_lookup(&fixture);
    let failed = next(&mut fixture, &mut at);
    assert_eq!(unnamed(&failed), None, "a failed count read");
    assert!(
        !failed.observation().complete.store,
        "the store flag is clear for the count that did not read"
    );
    assert!(
        failed.observation().answered,
        "the reads the plan uses were answered"
    );
    assert_eq!(failed.status().unnamed, None);
    at += 10 * S;
    fixture.store.schedule(Arm::Pass);
    fixture.store.schedule(Arm::Unavailable);
    let directory = Ok(fixture.directory());
    let part = fixture.zone.tick(directory, &mut fixture.world, at).part;
    assert_eq!(
        part.unnamed_volumes, None,
        "the part of a failed shard read"
    );
    at += 10 * S;
    fail_first_lookup(&fixture);
    let directory = Ok(fixture.directory());
    let part = fixture.zone.tick(directory, &mut fixture.world, at).part;
    assert_eq!(
        (part.unnamed_volumes, part.flags.store, part.flags.warm_up),
        (None, false, false),
        "the part of a failed count read"
    );
    at += 10 * S;
    let directory = Ok(fixture.directory());
    let part = fixture.zone.tick(directory, &mut fixture.world, at).part;
    assert_eq!((part.unnamed_volumes, part.flags.store), (Some(1), true));

    retire_record(&fixture.store, orphan());
    let before = reads(&fixture.world).len();
    for _ in 0..3 {
        assert_eq!(
            unnamed(&next(&mut fixture, &mut at)),
            Some(0),
            "a retired record"
        );
    }
    assert_eq!(
        lookups(&fixture, before, orphan()),
        1,
        "a retired record is read once"
    );
    let foreign = VolumeId::new("vol-0d").unwrap();
    fixture.world.volume(foreign, error());
    let before = reads(&fixture.world).len();
    for _ in 0..3 {
        assert_eq!(unnamed(&next(&mut fixture, &mut at)), Some(0), "no record");
    }
    assert_eq!(
        lookups(&fixture, before, foreign),
        3,
        "a volume with no record is read on each call"
    );
}

/// A failed volume listing leaves the retired volumes the count already read in place: after the listing returns,
/// a volume whose record read retired before the outage costs no further read while the listing keeps it.
#[test]
fn a_failed_listing_keeps_the_count_s_retired_volumes() {
    let mut fixture = roomy_fixture(6, 2);
    let unnamed = |survey: &Survey| survey.observation().zone.as_ref().unwrap().unnamed;
    let mut at = START + 90 * S;
    let next = |fixture: &mut Fixture, at: &mut u64| {
        *at += 10 * S;
        surveyed(fixture, *at)
    };
    warmed(&mut fixture);
    provision(&fixture.store, orphan());
    fixture.world.volume(orphan(), impaired());
    assert_eq!(unnamed(&next(&mut fixture, &mut at)), Some(1));
    retire_record(&fixture.store, orphan());
    assert_eq!(unnamed(&next(&mut fixture, &mut at)), Some(0));
    fixture.world.faults.volumes = true;
    assert_eq!(unnamed(&next(&mut fixture, &mut at)), None);
    fixture.world.faults.volumes = false;
    let before = reads(&fixture.world).len();
    for _ in 0..3 {
        assert_eq!(unnamed(&next(&mut fixture, &mut at)), Some(0));
    }
    let read = &reads(&fixture.world)[before..];
    let lookups = read.iter().filter(|key| **key == Key::Volume(orphan()));
    assert_eq!(lookups.count(), 0, "the retired volume stays counted out");
}

/// A zone whose directory lists no shard and whose census read fails reads no volume record for the count: the
/// tick's store source is incomplete, so its count is not published.
#[test]
fn an_empty_directory_with_a_failed_census_reads_no_volume_for_the_count() {
    let mut fixture = roomy_fixture(6, 0);
    let mut at = START + 90 * S;
    warmed(&mut fixture);
    provision(&fixture.store, orphan());
    fixture.world.volume(orphan(), impaired());
    at += 10 * S;
    let counted = surveyed(&mut fixture, at);
    assert_eq!(
        counted.observation().zone.as_ref().unwrap().unnamed,
        Some(1)
    );
    fixture.store.schedule(Arm::Unavailable);
    let before = reads(&fixture.world).len();
    at += 10 * S;
    let failed = surveyed(&mut fixture, at);
    let zone = failed.observation().zone.as_ref().unwrap();
    assert!(zone.census.is_err(), "the census read failed");
    assert_eq!(zone.unnamed, None);
    assert!(!failed.observation().complete.store);
    let read = &reads(&fixture.world)[before..];
    let lookups = read.iter().filter(|key| **key == Key::Volume(orphan()));
    assert_eq!(lookups.count(), 0, "no volume read beside a failed census");
}

/// The count follows a volume's current record: a listed volume in `error` with no record counts nothing, and once
/// a record short of retired is written for it the next call counts it, on a call that skips the lookups and on
/// the call after one that ran them, for the three statuses the `volume-unnamed` row needs.
#[test]
fn a_recordless_volume_counts_once_its_record_is_written() {
    for loss_between in [false, true] {
        let mut fixture = roomy_fixture(6, 2);
        let unnamed = |survey: &Survey| survey.observation().zone.as_ref().unwrap().unnamed;
        let mut at = START + 90 * S;
        let next = |fixture: &mut Fixture, at: &mut u64| {
            *at += 10 * S;
            surveyed(fixture, *at)
        };
        assert_eq!(unnamed(&warmed(&mut fixture)), Some(0));
        fixture.world.volume(orphan(), error());
        assert_eq!(unnamed(&next(&mut fixture, &mut at)), Some(0), "no record");
        if loss_between {
            fixture.world.volume(volume(2), error());
            let beside = next(&mut fixture, &mut at);
            assert_eq!(
                (unnamed(&beside), judgement(&beside, 2).others),
                (Some(0), 0)
            );
            fixture.world.volume(volume(2), in_use());
        }
        provision(&fixture.store, orphan());
        for step in 0..3 {
            let counted = unnamed(&next(&mut fixture, &mut at));
            assert_eq!(counted, Some(1), "loss between {loss_between}, step {step}");
        }
    }
}

/// A confirmation counts lost readings alone. Shard 2's active volume reads impaired through a full run of complete
/// views beside an impaired peer, while shard 1's receipt keeps the lookups running. Its first lost reading then
/// lands on an incomplete view: the loss reads unconfirmed and no hold is planned. The control is the same history
/// with that view complete, which confirms the loss and plans the hold.
#[test]
fn an_impaired_run_confirms_no_loss_at_the_first_lost_reading() {
    let history = |incomplete: bool| {
        let mut fixture = roomy_fixture(6, 2);
        let gate = StandbyGate::qualified();
        let evidence = (volume(1), Health::Lost);
        reconciler(&fixture.store)
            .replacement(&gate, id(1), evidence, 0, layout())
            .unwrap();
        provision(&fixture.store, orphan());
        fixture.world.volume(orphan(), creating());
        fixture.world.volume(volume(2), impaired());
        let survey = warmed(&mut fixture);
        let before = judgement(&survey, 2);
        assert_eq!(before.health, Some(Health::Impaired));
        assert!(
            before.streak >= 2 && before.others > 0 && !before.confirmed,
            "{before:?}"
        );
        fixture.world.volume(volume(2), error());
        let survey = surveyed(&mut fixture, START + 100 * S);
        assert_eq!(
            judgement(&survey, 2).health,
            Some(Health::Impaired),
            "one error listing"
        );
        if incomplete {
            fixture.world.volume(volume(1), unvalued());
        }
        let survey = surveyed(&mut fixture, START + 110 * S);
        let first = judgement(&survey, 2);
        assert_eq!(first.health, Some(Health::Lost), "the first lost reading");
        assert!(
            first.others > 0 && first.complete != incomplete,
            "{first:?}"
        );
        let next = surveyed(&mut fixture, START + 120 * S);
        (first, state(&survey, 2), state(&next, 2))
    };
    let (first, at_first, at_second) = history(true);
    assert!(!first.confirmed, "{first:?}");
    assert_eq!(
        (at_first, at_second),
        (unconfirmed(), unconfirmed()),
        "the unvalued neighbor keeps both lost readings incomplete"
    );
    let (first, at_first, at_second) = history(false);
    assert!(
        first.confirmed,
        "a complete view of a full run confirms: {first:?}"
    );
    assert_eq!((at_first, at_second), (held(), held()));
}

/// WATERMARK beside ANSWERED-STORE: shard 2's record holds a version whose bytes do not decode between two that
/// do. The loop reads the newest and holds its mark. When the store then returns the undecodable version, a read
/// at or below the mark, shard 2 reads the regression in place of a `Codec` error and the client withdraws. The
/// census read of that tick succeeded, so the regression alone leaves the store unanswered and the tick's store
/// flag clear. On every later tick each shard reads withdrawn and the store reads unanswered.
#[test]
fn an_undecodable_shard_record_below_its_mark_is_a_regression_that_withdraws_the_client() {
    let mut fixture = roomy_fixture(6, 2);
    let mut twin = roomy_fixture(6, 2);
    let key = Key::Shard(id(2));
    for store in [&fixture.store, &twin.store] {
        let good = store.0.borrow().current(&key).unwrap().value.clone();
        garble(store, key);
        let expect = store.0.borrow().current(&key).unwrap().version;
        let write = Write::Exact {
            expect,
            value: good,
        };
        let committed = store.clone().write(&key, &write);
        assert!(matches!(committed, Outcome::Committed(_)));
    }
    surveyed(&mut twin, START);
    twin.world.log.borrow_mut().clear();
    surveyed(&mut twin, START + 10 * S);
    let index = reads(&twin.world).iter().position(|seen| *seen == key);
    let survey = surveyed(&mut fixture, START);
    assert_eq!(unobserved(&survey, 2), None);
    for _ in 0..index.unwrap() {
        fixture.store.schedule(Arm::Pass);
    }
    fixture.store.schedule(Arm::StaleCurrentRead);
    let survey = surveyed(&mut fixture, START + 10 * S);
    let regressed = StoreError::Regression(crate::storage::store::Regression::Value(key));
    assert_eq!(unobserved(&survey, 2), Some(regressed));
    assert!(
        !survey.observation().answered,
        "a regression leaves the store read unanswered"
    );
    assert!(!survey.observation().complete.store);
    for step in 2..5 {
        let survey = surveyed(&mut fixture, START + step * 10 * S);
        assert!(!survey.observation().answered, "step {step}");
        for number in 1..=2 {
            let error = unobserved(&survey, number);
            assert_eq!(error, Some(StoreError::Withdrawn), "step {step}");
        }
    }
}

/// Adds shard 3 to the directory with a shard record whose active volume `volume(3)` the store holds no record of.
/// With `recorded`, the volume's record, its attach and its listing row exist as for the other shards.
fn third_shard(fixture: &mut Fixture, recorded: bool) {
    let mut listing = super::directory::listing(6, 3);
    listing.hosts = fixture.listing.as_ref().unwrap().hosts.clone();
    fixture.listing = Some(listing);
    let third = ShardRecord {
        shard: id(3),
        active: volume(3),
        owner: owner_of(3, 6),
        spare: None,
        ..crate::storage::store_tests::record()
    };
    let open = Client::open(AsProvisioner(fixture.store.clone()), MemLog::default());
    Reconciler::new(open.unwrap())
        .create_shard_witnessed(third)
        .unwrap();
    if recorded {
        provision(&fixture.store, volume(3));
        let attached = reconciler(&fixture.store).record_attach(volume(3), third.owner, ERA);
        attached.unwrap();
        fixture.world.volume(volume(3), in_use());
    }
}

/// A shard record whose active volume has no record in the store: the store answered the read with an absence, so
/// a loop that starts beside that shard leaves warm-up on the tick a loop whose volume record exists does. The
/// shard stays unread with the store blocker, and the tick's store flag stays clear.
#[test]
fn warm_up_ends_beside_a_shard_whose_active_volume_has_no_record() {
    let mut fixture = roomy_fixture(6, 2);
    let mut control = roomy_fixture(6, 2);
    third_shard(&mut fixture, false);
    third_shard(&mut control, true);
    let mut warm = 0;
    for step in 0..30 {
        let now_us = START + step * 10 * S;
        let survey = surveyed(&mut fixture, now_us);
        let expected = surveyed(&mut control, now_us);
        let warming = survey.plan().holds.warm_up;
        assert_eq!(warming, expected.plan().holds.warm_up, "step {step}");
        warm += u64::from(warming);
        let answered = survey.observation().answered;
        assert!(
            answered,
            "step {step}: the store answered the volume read with an absence"
        );
        assert!(!survey.observation().complete.store, "step {step}");
        let error = unobserved(&survey, 3);
        assert_eq!(error, Some(StoreError::Absent), "step {step}");
    }
    assert!((1..10).contains(&warm), "{warm} ticks in warm-up");
}

/// A call whose directory admission fails takes its numbered tick, so a complete retry at the same instant shares
/// that tick and earns no credit for it: at a loop's first call, and on the first call of a new tick of a warmed
/// loop. The run then needs two more complete views before the loss provisions.
#[test]
fn a_retry_at_the_instant_of_a_failed_directory_read_earns_no_credit() {
    let mut fixture = roomy_fixture(6, 2);
    fixture.world.volume(volume(2), error());
    let refused = (fixture.zone).survey(Err(Unreachable), &mut fixture.world, START);
    assert!(refused.observation().zone.is_err());
    let survey = surveyed(&mut fixture, START);
    assert_eq!(judgement(&survey, 2).streak, 0, "a retry at the first call");
    let survey = surveyed(&mut fixture, START + 10 * S);
    assert_eq!(judgement(&survey, 2).streak, 1, "the next tick");

    let mut fixture = roomy_fixture(6, 2);
    fixture.world.volume(volume(2), error());
    warmed(&mut fixture);
    let refused = (fixture.zone).survey(Err(Unreachable), &mut fixture.world, START + 100 * S);
    assert!(refused.observation().zone.is_err());
    let survey = surveyed(&mut fixture, START + 100 * S);
    assert_eq!(
        judgement(&survey, 2).streak,
        0,
        "a retry at the failed call's instant"
    );
    let survey = surveyed(&mut fixture, START + 110 * S);
    assert_eq!(judgement(&survey, 2).streak, 1);
    assert_eq!(state(&survey, 2), unconfirmed(), "one complete view");
    let survey = surveyed(&mut fixture, START + 120 * S);
    assert_eq!(state(&survey, 2), replacing(), "two complete views");
}

/// A listed shard in `issuers` whose own read fails keeps its membership, and the call reads its receipt no second
/// time beside a shard that needs the lookups. The read fails at the active volume, before the receipt, or at the
/// created replacement, after it; meanwhile the receipt has reached `Created`.
#[test]
fn a_listed_issuer_whose_read_fails_keeps_its_membership_unread() {
    for (passes, receipt_reads) in [(3, 0), (7, 1)] {
        let mut fixture = roomy_fixture(6, 2);
        let mut reconciler = reconciler(&fixture.store);
        let gate = StandbyGate::qualified();
        let evidence = (volume(1), Health::Lost);
        reconciler
            .replacement(&gate, id(1), evidence, 0, layout())
            .unwrap();
        fixture.world.volume(volume(2), error());
        warmed(&mut fixture);
        assert!(fixture.zone.issuers.contains(&id(1)));
        let created = reconciler.create_replacement(&gate, id(1), 0, &mut Provisioner::default());
        assert!(created.is_ok(), "{created:?}");
        for _ in 0..passes {
            fixture.store.schedule(Arm::Pass);
        }
        fixture.store.schedule(Arm::Unavailable);
        fixture.world.log.borrow_mut().clear();
        let survey = surveyed(&mut fixture, START + 100 * S);
        let shards = &survey.observation().zone.as_ref().unwrap().shards;
        assert!(shards[0].records.is_err(), "shard 1 is unread");
        let read = reads(&fixture.world);
        let receipts = read.iter().filter(|key| **key == Key::Replacement(id(1)));
        let count = receipts.count();
        let case = format!("{passes} passes: receipt reads of the listed issuer {read:?}");
        assert_eq!(count, receipt_reads, "{case}");
        let kept = fixture.zone.issuers.contains(&id(1));
        assert!(
            kept,
            "{passes} passes: the unread shard keeps its membership"
        );
    }
}

/// On a call that skips the lookups every judgement reads incomplete, and its `others` counts only the volumes the
/// read records name, which all read available here, so it is 0. That holds beside an unnamed cache volume that
/// reads impaired, which the status's count carries, beside one that reads unvalued, and beside one that reads
/// available.
#[test]
fn a_call_without_lookups_judges_no_view_complete_beside_an_unnamed_volume() {
    let cases = [
        (impaired(), Some(1)),
        (unvalued(), Some(0)),
        (in_use(), Some(0)),
    ];
    for (listed, counted) in cases {
        let mut fixture = roomy_fixture(6, 2);
        provision(&fixture.store, orphan());
        fixture.world.volume(orphan(), listed);
        let survey = warmed(&mut fixture);
        let view = survey.observation().zone.as_ref().unwrap();
        assert_eq!(view.unnamed, counted, "{listed:?}");
        for number in [1, 2] {
            let judged = judgement(&survey, number);
            let case = format!("{listed:?}, shard {number}: {judged:?}");
            assert_eq!((judged.others, judged.complete), (0, false), "{case}");
        }
    }
}

fn records_of(survey: &Survey, number: u32) -> &ShardRecords {
    let shards = &survey.observation().zone.as_ref().unwrap().shards;
    let view = shards.iter().find(|view| view.shard == id(number)).unwrap();
    view.records.as_ref().unwrap().as_ref().unwrap()
}

fn unrecorded(fixture: &Fixture, number: u32, provider: &mut Provisioner) -> VolumeId {
    let mut reconciler = reconciler(&fixture.store);
    let gate = StandbyGate::qualified();
    let evidence = (volume(number), Health::Lost);
    reconciler
        .replacement(&gate, id(number), evidence, 0, layout())
        .unwrap();
    for _ in 0..4 {
        fixture.store.schedule(Arm::Pass);
    }
    fixture.store.schedule(Arm::Unavailable);
    let created = reconciler.create_replacement(&gate, id(number), 0, provider);
    assert!(created.is_err(), "the receipt's created write fails");
    let made = provider.created.last().unwrap().1;
    let receipt = owner(&fixture.store).read::<Receipt>(Key::Replacement(id(number)));
    let receipt = receipt.unwrap().value().clone();
    assert_eq!((receipt.phase, receipt.held), (Phase::Issued, false));
    let record = owner(&fixture.store).read::<VolumeRecord>(Key::Volume(made));
    let record = record.unwrap().value().clone();
    assert_eq!(
        (record.shard, record.state),
        (Some(id(number)), VolumeState::Provisioning)
    );
    made
}

fn issued() -> (ShardState, Option<Blocker>) {
    let phase = Phase::Issued;
    (ShardState::Replacing { phase }, None)
}

#[test]
fn an_issued_receipt_s_recorded_volume_stays_out_of_its_own_shard_s_count() {
    let rows = [
        creating(),
        condition(ListedVolumeState::Creating, VolumeStatus::Impaired),
        error(),
    ];
    for row in rows {
        let mut fixture = roomy_fixture(6, 2);
        let made = unrecorded(&fixture, 2, &mut Provisioner::default());
        fixture.world.volume(made, row);
        fixture.world.volume(volume(2), error());
        let survey = warmed(&mut fixture);
        let own = judgement(&survey, 2);
        assert_eq!(
            (own.health, own.others, own.complete, own.confirmed),
            (Some(Health::Lost), 0, true, true),
            "{row:?}"
        );
        assert!(!hold_due(records_of(&survey, 2), false), "{row:?}");
        assert_eq!(state(&survey, 2), issued(), "{row:?}");
        let other = judgement(&survey, 1);
        assert_eq!((other.others, other.complete), (2, true), "{row:?}");
        let view = survey.observation().zone.as_ref().unwrap();
        assert_eq!(view.unnamed, Some(1), "{row:?}");
    }
}

#[test]
fn an_issued_receipt_s_recorded_volume_with_no_status_value_leaves_its_own_shard_s_view_complete() {
    let mut fixture = roomy_fixture(6, 2);
    let made = unrecorded(&fixture, 2, &mut Provisioner::default());
    let row = condition(ListedVolumeState::Creating, VolumeStatus::InsufficientData);
    fixture.world.volume(made, row);
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    let own = judgement(&survey, 2);
    assert_eq!(
        (own.health, own.others, own.complete, own.confirmed),
        (Some(Health::Lost), 0, true, true)
    );
    assert_eq!(state(&survey, 2), issued());
    let other = judgement(&survey, 1);
    assert_eq!((other.others, other.complete), (1, false));
    let view = survey.observation().zone.as_ref().unwrap();
    assert_eq!(view.unnamed, Some(0));
}

fn name_shard_2(store: &Shared, volume: VolumeId, state: VolumeState) {
    let mut reconciler = reconciler(store);
    reconciler
        .provision(
            id(2),
            volume,
            layout(),
            crate::failover::records::Reach::Shared,
        )
        .unwrap();
    let mut client = owner(store);
    let read = client.read::<VolumeRecord>(Key::Volume(volume)).unwrap();
    let next = VolumeRecord {
        state,
        ..read.value().clone()
    };
    client.replace(&read, next).unwrap();
}

#[test]
fn every_other_volume_counts_beside_an_issued_receipt_s_recorded_volume() {
    type Plant = fn(&Shared);
    let cases: [(&str, Plant, usize); 5] = [
        (
            "a record that names no shard",
            |store| provision(store, orphan()),
            1,
        ),
        (
            "a record that names another shard",
            |store| {
                let mut reconciler = reconciler(store);
                reconciler
                    .provision(
                        id(1),
                        orphan(),
                        layout(),
                        crate::failover::records::Reach::Shared,
                    )
                    .unwrap();
            },
            1,
        ),
        (
            "the record of a volume that a flip of the shard displaced",
            |store| name_shard_2(store, orphan(), VolumeState::Active),
            1,
        ),
        (
            "a fresh record that names the shard",
            |store| name_shard_2(store, orphan(), VolumeState::Fresh),
            1,
        ),
        (
            "a second provisioning record that names the shard",
            |store| name_shard_2(store, orphan(), VolumeState::Provisioning),
            2,
        ),
    ];
    for (case, plant, others) in cases {
        let mut fixture = roomy_fixture(6, 2);
        let made = unrecorded(&fixture, 2, &mut Provisioner::default());
        plant(&fixture.store);
        fixture.world.volume(made, creating());
        fixture.world.volume(orphan(), impaired());
        fixture.world.volume(volume(2), error());
        let survey = warmed(&mut fixture);
        let own = judgement(&survey, 2);
        assert_eq!(
            (own.others, own.complete, own.confirmed),
            (others, true, true),
            "{case}"
        );
        assert!(hold_due(records_of(&survey, 2), false), "{case}");
        assert_eq!(judgement(&survey, 1).others, 3, "{case}");
    }
}

#[test]
fn a_provisioning_record_that_names_a_shard_counts_beside_its_open_or_created_receipt() {
    for create in [false, true] {
        let mut fixture = roomy_fixture(6, 2);
        let mut reconciler = reconciler(&fixture.store);
        let gate = StandbyGate::qualified();
        let evidence = (volume(2), Health::Lost);
        reconciler
            .replacement(&gate, id(2), evidence, 0, layout())
            .unwrap();
        let mut provider = Provisioner::default();
        let phase = match create {
            false => Phase::Open,
            true => {
                let created = reconciler.create_replacement(&gate, id(2), 0, &mut provider);
                let made = created.unwrap().value().volume;
                fixture.world.volume(made, creating());
                Phase::Created(made)
            }
        };
        name_shard_2(&fixture.store, orphan(), VolumeState::Provisioning);
        fixture.world.volume(orphan(), impaired());
        fixture.world.volume(volume(2), error());
        let survey = warmed(&mut fixture);
        assert_eq!(state(&survey, 2), (ShardState::Replacing { phase }, None));
        let own = judgement(&survey, 2);
        assert_eq!(
            (own.others, own.complete, own.confirmed),
            (1, true, true),
            "{phase:?}"
        );
        assert!(hold_due(records_of(&survey, 2), false), "{phase:?}");
    }
}

#[test]
fn a_provisioning_record_counts_for_the_shard_it_names_beside_an_issued_receipt_of_no_later_generation()
 {
    let mut fixture = roomy_fixture(6, 2);
    let made = unrecorded(&fixture, 2, &mut Provisioner::default());
    let spare = fixture.spare();
    let read = owner(&fixture.store).read::<ShardRecord>(Key::Shard(id(2)));
    let target = Target::of(read.unwrap().value());
    let mut reconciler = reconciler(&fixture.store);
    reconciler
        .flip(&StandbyGate::qualified(), id(2), target)
        .unwrap();
    let shard = owner(&fixture.store).read::<ShardRecord>(Key::Shard(id(2)));
    let shard = *shard.unwrap().value();
    let receipt = owner(&fixture.store).read::<Receipt>(Key::Replacement(id(2)));
    let receipt = receipt.unwrap().value().clone();
    assert_eq!((shard.active, receipt.phase), (spare, Phase::Issued));
    assert_eq!(receipt.request.generation, shard.generation);
    fixture.world.volume(spare, in_use());
    fixture.world.volume(made, creating());
    fixture.world.volume(volume(1), error());
    let survey = warmed(&mut fixture);
    let own = judgement(&survey, 2);
    assert_eq!((own.others, own.complete), (2, true));
    let other = judgement(&survey, 1);
    assert_eq!((other.others, other.complete), (1, true));
    assert_eq!(state(&survey, 1), held());
}

#[test]
fn two_shards_that_lose_their_volumes_beside_issued_receipts_each_hold_the_other() {
    let mut fixture = roomy_fixture(6, 2);
    let mut provider = Provisioner::default();
    let first = unrecorded(&fixture, 1, &mut provider);
    let second = unrecorded(&fixture, 2, &mut provider);
    assert_ne!(first, second);
    for listed in [first, second] {
        fixture.world.volume(listed, creating());
    }
    for number in [1, 2] {
        fixture.world.volume(volume(number), error());
    }
    let survey = warmed(&mut fixture);
    for number in [1, 2] {
        let judged = judgement(&survey, number);
        assert_eq!(
            (
                judged.health,
                judged.others,
                judged.complete,
                judged.confirmed
            ),
            (Some(Health::Lost), 2, true, true),
            "shard {number}"
        );
        assert!(
            hold_due(records_of(&survey, number), false),
            "shard {number}"
        );
        assert_eq!(state(&survey, number), issued(), "shard {number}");
    }
}

fn lone_loss_beside_an_unread_neighbor(
    ticks: u64,
    unread: impl Fn(u64) -> bool,
) -> Vec<(ShardState, Option<Blocker>)> {
    let mut fixture = roomy_fixture(6, 2);
    fixture.world.volume(volume(2), error());
    let survey = warmed(&mut fixture);
    assert_eq!(
        state(&survey, 2),
        replacing(),
        "the warm-up decides the loss"
    );
    let mut states = Vec::new();
    for step in 0..ticks {
        let number = 11 + step;
        if unread(step) {
            let ahead = if number % 2 == 1 { 1 } else { 4 };
            for _ in 0..ahead {
                fixture.store.schedule(Arm::Pass);
            }
            fixture.store.schedule(Arm::Unavailable);
        }
        let survey = surveyed(&mut fixture, START + (100 + step * 10) * S);
        let left = unobserved(&survey, 1).is_some();
        assert_eq!(left, unread(step), "step {step}: shard 1 unread");
        states.push(state(&survey, 2));
    }
    states
}

#[test]
fn a_lone_loss_is_decided_only_on_the_second_of_two_ticks_in_a_row_that_read_the_whole_zone() {
    let decided = |unread: fn(u64) -> bool| {
        let states = lone_loss_beside_an_unread_neighbor(40, unread);
        (states.iter())
            .filter(|state| **state == replacing())
            .count()
    };
    assert_eq!(decided(|_| false), 40, "every tick reads both shards");
    assert_eq!(
        decided(|step| step % 3 == 0),
        13,
        "two whole ticks in three: steps 2, 5, ..., 38 each follow a whole tick"
    );
    assert_eq!(
        decided(|step| step % 2 == 0),
        0,
        "every second tick leaves shard 1 unread: no whole tick follows a whole tick"
    );
}
