use std::collections::BTreeSet;

use crate::failover::loss::{CreateError, Decision, Health, Phase, Provider, Receipt, SettleError};
use crate::failover::reconcile::{
    Fence, Flip, OperatorRelease, ReconcileError, Reconciler, Settle, StandbyGate,
};
use crate::failover::records::{
    EventKind, Host, Layout, Record, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::report::VolumeEntry;
use crate::failover::report::alarm_tests::controls::slot as at;
use crate::failover::report::status::{CREATES, Create, DECISIONS, Decided};
use crate::failover::retire::Target;
use crate::failover::serving::State as Serving;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict, records};
use crate::failover::zone_loop::config::ZoneConfig;
use crate::failover::zone_loop::deploy::Predecessor;
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
use crate::failover::zone_loop::plan::{Step, Survey, hold_due};
use crate::failover::zone_loop::replace::Replaced;
use crate::failover::zone_loop::sources::AttachReply;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::sim::{Arm, AsReconciler, MemLog, Shared};
use crate::storage::store::{Key, Tracked};

use super::actuate::{After, Cell, Faults, Hook, plant_volume, reconciler_client, shard, stored};
use super::observe::{S, condition, entry, error, in_use, volume};
use super::survey::{replaced_shards, state_of};
use super::wide_record::{NARROW_END, chain_ending_at};
use super::world::{AttachFault, Event, Provisioner, UNITS};

pub(super) fn warning() -> crate::failover::zone_loop::evidence::VolumeCondition {
    condition(ListedVolumeState::InUse, VolumeStatus::Warning)
}

pub(super) fn receipt(cell: &Cell, number: u32) -> Option<Receipt> {
    let key = Key::Replacement(shard(number));
    let item = cell.store().0.borrow().current(&key).cloned();
    item.map(|item| Receipt::decode(&item.value).unwrap())
}

pub(super) fn record_of(cell: &Cell, volume: VolumeId) -> VolumeRecord {
    stored(cell.store(), Key::Volume(volume))
}

fn effects(outcomes: &[Outcome]) -> Vec<Replaced> {
    let advanced = outcomes
        .iter()
        .filter(|outcome| outcome.verdict == Verdict::Advance);
    advanced.filter_map(|outcome| outcome.replaced).collect()
}

fn made(cell: &Cell) -> Vec<(String, VolumeId)> {
    cell.fixture.world.provider.created.clone()
}

/// Shard 1's record before its loss, with shard 2's record at the same time.
pub(super) struct Lost {
    record: ShardRecord,
    other: ShardRecord,
}

impl core::ops::Deref for Lost {
    type Target = ShardRecord;

    fn deref(&self) -> &ShardRecord {
        &self.record
    }
}

/// A designated two-shard zone whose shard 1 then reads its active volume in `error`.
pub(super) fn lost_zone() -> (Cell, Lost) {
    let mut cell = Cell::new(4, 2);
    cell.run_until(80, Cell::designated);
    let lost = Lost {
        record: cell.shard(1),
        other: cell.shard(2),
    };
    cell.fixture.world.volume(volume(1), error());
    (cell, lost)
}

pub(super) fn flipped(cell: &Cell, lost: &ShardRecord) -> bool {
    cell.shard(1).generation > lost.generation
}

pub(super) const FLIP_TICKS: usize = 200;

pub(super) const FENCE_TICKS: usize = 62;

/// The provider calls of the loop's world.
fn calls(cell: &Cell) -> usize {
    cell.fixture.world.provider.calls
}

/// The attach requests the world received for `volume`, whatever the reply.
pub(super) fn attach_requests(cell: &Cell, volume: VolumeId) -> usize {
    let calls = cell.attach_calls();
    calls.iter().filter(|(sent, _)| *sent == volume).count()
}

/// The CREATE-AFTER-ISSUE and FLIP-ENTRY oracle over the store: the provider made one volume, under the receipt's
/// token, the store committed one flip in the zone, from the lost generation, to the volume the receipt records as
/// created, shard 2 kept the generation and
/// active volume it held before the loss, and the flip found the displaced volume retired. With `cut`, the process
/// stopped after the flip committed and before the displaced volume's retired state, and that volume reads active
/// and named by no shard, since a restarted loop has no memory of the flip.
fn replaced_once(cell: &Cell, lost: &Lost, cut: bool) -> Result<(), String> {
    let now = cell.shard(1);
    if now.generation.get() != lost.generation.get() + 1 {
        return Err(format!(
            "generation {} from {}",
            now.generation.get(),
            lost.generation.get()
        ));
    }
    let made = made(cell);
    if made.len() != 1 {
        return Err(format!("made {made:?}"));
    }
    let flips = cell.store().0.borrow().flips.clone();
    if flips != [lost.generation.get()] {
        return Err(format!("committed flips from generations {flips:?}"));
    }
    let receipt = receipt(cell, 1).ok_or("no receipt")?;
    if receipt.phase != Phase::Created(now.active) || made[0].1 != now.active {
        return Err(format!("receipt {receipt:?}, active {:?}", now.active));
    }
    if receipt.token() != made[0].0 {
        return Err(format!("token {} made the volume", made[0].0));
    }
    let displaced = record_of(cell, lost.active).state;
    let other = cell.shard(2);
    let expected = match cut {
        true => VolumeState::Active,
        false => VolumeState::Retired,
    };
    if displaced != expected || other.active == lost.active {
        return Err(format!("displaced volume {displaced:?}"));
    }
    if (other.generation, other.active) != (lost.other.generation, lost.other.active) {
        return Err(format!("shard 2 moved to {other:?}"));
    }
    Ok(())
}

/// An isolated loss records its intent, creates one volume under the receipt's token, records and requests the
/// replacement's attach for the shard's owner, verifies the attachment, names the spare and flips once with the
/// displaced volume detached, then retires the displaced volume in the records.
#[test]
fn an_isolated_loss_flips_once_to_one_verified_replacement() {
    let (mut cell, lost) = lost_zone();
    let outcomes = cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    let steps = effects(&outcomes);
    let kinds: Vec<&str> = steps
        .iter()
        .map(|effect| match effect {
            Replaced::Decided(_) => "decide",
            Replaced::Created(_) => "create",
            Replaced::Recorded => "record",
            Replaced::Requested(_) => "attach",
            Replaced::Named => "name",
            Replaced::Sealed => "seal",
            Replaced::Fenced(_) => "fence",
            Replaced::Flipped => "flip",
            Replaced::Settled(_) | Replaced::Latched | Replaced::Abandoned | Replaced::Rejected => {
                "other"
            }
        })
        .collect();
    assert_eq!(
        kinds,
        ["decide", "create", "record", "attach", "name", "flip"]
    );
    replaced_once(&cell, &lost, false).unwrap();
    let now = cell.shard(1);
    assert_eq!((now.owner, now.attempts), (lost.owner, 0));
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    let listed = cell
        .fixture
        .world
        .volumes
        .iter()
        .find(|row| row.volume == lost.active);
    assert!(
        listed.unwrap().attachments.is_empty(),
        "the flip follows the displaced volume's detach"
    );
    cell.clean();
    for _ in 0..10 {
        cell.tick();
    }
    replaced_once(&cell, &lost, false).unwrap();
    let events = &cell.zone.telemetry.events;
    assert_eq!(events.decisions[at(DECISIONS, Decided::Provision)], 1);
    assert_eq!(events.creates[at(CREATES, Create::Created)], 1);
}

#[test]
fn a_flip_s_fence_detaches_an_unbound_entry_by_the_row_of_a_host_in_another_zone() {
    let (mut cell, lost) = lost_zone();
    let elsewhere = lost.standby.unwrap();
    let own = super::directory::instance(elsewhere.get());
    plant_volume(&cell, 1, |held| {
        let seq = held.live(elsewhere).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = None;
    });
    let listing = cell.fixture.listing.as_mut().unwrap();
    let mut rows = listing.hosts.iter_mut();
    let row = rows.find(|row| row.host == elsewhere).unwrap();
    row.placement.zone = crate::failover::standbys::Zone(2);
    cell.restart();
    let outcomes = cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    let foreign = |outcome: &&Outcome| outcome.verdict == Verdict::Alarm(Reason::Foreign);
    assert_eq!(outcomes.iter().find(foreign), None);
    let event = Event::Detach(lost.active, own);
    assert!(cell.fixture.world.events().contains(&event));
    replaced_once(&cell, &lost, false).unwrap();
}

/// IDEMPOTENT-PROVISIONING under a crash: the loop's store client or provider fails at each of the replacement's effects in turn,
/// as a lost reply that committed, one that did not and a plain pass. In one run the process restarts and a second
/// loop runs beside it; in the other the same loop survives the fault. Each run ends in one generation advance and
/// one volume of one token. The displaced volume ends retired in every run but the ones whose restart falls after
/// the flip committed and before the displaced volume's retired state, which leave it active; the test reads that
/// cut from the store on the tick of the restart, and at least one run reaches it.
#[test]
fn a_crash_at_every_replacement_effect_with_a_second_loop_flips_once() {
    let prepared = || {
        let (cell, lost) = lost_zone();
        cell.faults.borrow_mut().sites.clear();
        (cell, lost)
    };
    let (mut baseline, lost) = prepared();
    baseline.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    replaced_once(&baseline, &lost, false).unwrap();
    let effects = baseline.faults.borrow().effects();
    assert!(effects >= 8, "{effects} effects");
    let arms = [
        Arm::Pass,
        Arm::Timeout { commit: true },
        Arm::Timeout { commit: false },
    ];
    let mut failures = Vec::new();
    let mut cuts = 0;
    for at in 0..effects {
        for (arm, survives) in arms.into_iter().flat_map(|arm| [(arm, false), (arm, true)]) {
            let (mut cell, lost) = prepared();
            {
                let mut faults = cell.faults.borrow_mut();
                faults.at = Some((at, arm));
                faults.survives = survives;
            }
            let quiet = Faults::default();
            let (hook, after) = (Hook::default(), After::default());
            let mut second = Cell::open(&cell.fixture, &quiet, &hook, &after, &cell.bounds);
            let gate = StandbyGate::qualified();
            let mut ticks = 0;
            let mut cut = false;
            let done = |cell: &Cell| (survives || cell.restarts > 0) && flipped(cell, &lost);
            while ticks < 2 * FLIP_TICKS && !done(&cell) {
                let restarts = cell.restarts;
                cell.tick();
                ticks += 1;
                if cell.restarts == 0 {
                    continue;
                }
                if restarts == 0 {
                    let retired = record_of(&cell, lost.active).state == VolumeState::Retired;
                    cut = flipped(&cell, &lost) && !retired;
                }
                let directory = Ok(cell.fixture.directory());
                let now_us = cell.now_us - 5 * S;
                let theirs = second.survey(directory, &mut cell.fixture.world, now_us);
                let world = &mut cell.fixture.world;
                second.actuate(&gate, &theirs, now_us, world).unwrap();
            }
            for _ in 0..4 {
                cell.tick();
            }
            let mut result = replaced_once(&cell, &lost, cut);
            let restarts = usize::from(!survives);
            if result.is_ok() && cell.restarts != restarts {
                result = Err(format!("{} restarts", cell.restarts));
            }
            if result.is_ok() && !(cell.breaks.is_empty() && cell.fixture.world.breaks.is_empty()) {
                result = Err(format!("{:?} {:?}", cell.breaks, cell.fixture.world.breaks));
            }
            if result.is_ok() && !cell.fixture.early.borrow().is_empty() {
                result = Err(format!("{:?}", cell.fixture.early.borrow()));
            }
            if let Err(why) = result {
                failures.push(format!(
                    "effect {at} under {arm:?}, survives {survives}: {why}"
                ));
            }
            cuts += usize::from(cut);
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(
        cuts > 0,
        "no run stopped between the flip and the retirement"
    );
}

/// CORRELATED-HOLD: shard 1's loss beside shard 2's impaired volume latches a held receipt, and nothing is created
/// while the hold stands, after the other volume recovers too. Only the operator's release lets the replacement run.
/// The same latch follows a transient warning on the shard's own named spare that its receipt did not create, and
/// the hold outlives the warning until the release.
#[test]
fn a_correlated_loss_holds_until_the_operator_releases_it() {
    for own_spare in [false, true] {
        let (mut cell, lost) = lost_zone();
        let beside = if own_spare {
            let spare = own_spare_of(&cell);
            cell.fixture.world.volume(spare, warning());
            spare
        } else {
            cell.fixture.world.volume(volume(2), warning());
            volume(2)
        };
        let lost = match own_spare {
            true => Lost {
                record: cell.shard(1),
                other: cell.shard(2),
            },
            false => lost,
        };
        for _ in 0..10 {
            cell.tick();
        }
        let held = receipt(&cell, 1).expect("the hold latches a receipt");
        assert!(held.held, "own spare {own_spare}: {held:?}");
        let store = cell.store().0.borrow();
        let versions = store.versions(&Key::Replacement(shard(1)));
        let unheld = (versions.iter())
            .map(|item| Receipt::decode(&item.value).unwrap())
            .find(|version| !version.held);
        assert_eq!(
            unheld, None,
            "the receipt starts held, in its first version"
        );
        drop(store);
        let decided = cell.zone.telemetry.events.decisions[at(DECISIONS, Decided::Hold)];
        assert!(decided > 0, "the hold's decision reaches the status events");
        assert_eq!(calls(&cell), 0);
        cell.fixture.world.volume(beside, in_use());
        let (survey, _) = cell.tick();
        let held_state = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
        let plan = survey
            .plan()
            .shards
            .iter()
            .find(|plan| plan.shard == shard(1))
            .unwrap();
        assert_eq!(
            (plan.state, plan.blocker),
            held_state,
            "own spare {own_spare}"
        );
        for _ in 0..10 {
            cell.tick();
        }
        assert!(receipt(&cell, 1).unwrap().held);
        assert_eq!(calls(&cell), 0, "nothing is created under the hold");
        assert_eq!(cell.shard(1).generation, lost.generation);
        let mut operator = Reconciler::new(reconciler_client(cell.store()));
        let released = operator.release_hold(&OperatorRelease::diagnosed(), held.request);
        assert!(released.unwrap().value().released);
        if own_spare {
            let mut refused = 0;
            for _ in 0..20 {
                let (_, outcomes) = cell.tick();
                refused += (outcomes.iter())
                    .filter(|outcome| outcome.verdict == Verdict::Alarm(Reason::Spare))
                    .count();
            }
            assert!(
                refused > 0,
                "a spare the receipt did not create blocks the flip"
            );
            assert_eq!(cell.shard(1).generation, lost.generation);
            assert_eq!(flip_breach(&cell, &lost), None);
            break;
        }
        cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
        replaced_once(&cell, &lost, false).unwrap();
    }
}

/// Names a provisioned volume shard 1's spare, attached by host 3, as a spare its receipt did not create.
pub(super) fn own_spare_of(cell: &Cell) -> VolumeId {
    own_spare_on(cell, crate::failover::sim::host(3))
}

/// Names a provisioned volume shard 1's spare, attached by `host`, as a spare its receipt did not create.
fn own_spare_on(cell: &Cell, host: Host) -> VolumeId {
    let spare = VolumeId::new("vol-0f").unwrap();
    let mut reconciler = Reconciler::new(reconciler_client(cell.store()));
    let layout = crate::failover::sim::layout();
    reconciler
        .provision(
            shard(1),
            spare,
            layout,
            crate::failover::records::Reach::Shared,
        )
        .unwrap();
    let attached = reconciler.record_attach(spare, host, crate::failover::records::ERA);
    let target = crate::failover::retire::Target::of(&cell.shard(1));
    reconciler
        .add_spare(shard(1), target, &attached.unwrap())
        .unwrap();
    spare
}

/// HOST-LOSS-KEEPS-VOLUME: an owner host lost with its volume available writes no receipt, calls no provider and
/// flips nothing.
#[test]
fn a_lost_owner_host_starts_no_replacement() {
    let mut cell = Cell::new(4, 2);
    cell.run_until(80, Cell::designated);
    let before = cell.shard(1);
    cell.lose(before.owner.get());
    for _ in 0..30 {
        let (survey, _) = cell.tick();
        let replaces = |step: &Step| matches!(step, Step::Replace { .. });
        assert!(!survey.plan().steps.iter().any(replaces));
    }
    assert!(receipt(&cell, 1).is_none());
    assert_eq!(calls(&cell), 0);
    assert_eq!(cell.shard(1).active, before.active);
}

/// IDEMPOTENT-PROVISIONING with bounded attempts: an unknown create repeats the same token after the settle time, and
/// a failed create opens the next attempt, whose create waits its backoff; an attempt past `create_attempts_max`
/// calls no provider.
#[test]
fn creates_repeat_their_token_and_back_off_within_the_attempt_bound() {
    let tick_us = 10 * S;
    let (mut cell, lost) = lost_zone();
    cell.fixture.world.provider.lose = 1;
    let mut created = Vec::new();
    let mut verdicts = Vec::new();
    for _ in 0..FLIP_TICKS {
        let (_, outcomes) = cell.tick();
        for outcome in outcomes {
            if let Some(Replaced::Created(result)) = outcome.replaced {
                created.push((cell.now_us, result));
                verdicts.push(outcome.verdict);
            }
        }
        if flipped(&cell, &lost) {
            break;
        }
    }
    let results: Vec<Result<(), CreateError>> = created.iter().map(|&(_, result)| result).collect();
    assert_eq!(results, [Err(CreateError::Unknown), Ok(())]);
    assert_eq!(
        verdicts,
        [Verdict::Wait(Reason::Unknown), Verdict::Advance],
        "the create reads unknown once and then advances under the same token"
    );
    let events = &cell.zone.telemetry.events;
    assert_eq!(events.creates[at(CREATES, Create::Unknown)], 1);
    assert_eq!(events.creates[at(CREATES, Create::Created)], 1);
    let settle_us = cell.bounds.config().create_settle_us;
    let gap = created[1].0 - created[0].0;
    assert!(
        (settle_us..settle_us + tick_us).contains(&gap),
        "the unknown create repeats its token on the first tick after {settle_us} us, not after {gap} us"
    );
    replaced_once(&cell, &lost, false).unwrap();

    let (mut cell, lost) = lost_zone();
    let max = cell.bounds.config().create_attempts_max;
    let mut sent = Vec::new();
    let mut exhausted = 0;
    for _ in 0..200 {
        let (_, outcomes) = cell.tick();
        for outcome in outcomes {
            if let Some(Replaced::Created(result)) = outcome.replaced {
                sent.push((cell.now_us, result));
            }
            exhausted += usize::from(outcome.verdict == Verdict::Alarm(Reason::Attempts));
        }
        if let Some(held) = receipt(&cell, 1) {
            let token = held.token();
            let failed = &mut cell.fixture.world.provider.failed;
            if !failed.contains(&token) {
                failed.push(token);
            }
        }
    }
    let attempts = receipt(&cell, 1).unwrap().attempt;
    assert_eq!(attempts, max + 1, "each failed create raised the attempt");
    assert_eq!(sent.len() as u32, max, "{sent:?}");
    assert_eq!(calls(&cell) as u32, max, "no provider call past the bound");
    assert!(exhausted > 0, "the attempt past the bound raises Attempts");
    assert!(
        sent.iter()
            .all(|(_, result)| *result == Err(CreateError::Failed))
    );
    let events = &cell.zone.telemetry.events;
    assert_eq!(events.creates[at(CREATES, Create::Failed)], max);
    let config = cell.bounds.config();
    for (pair, failures) in sent.windows(2).zip(0u32..) {
        let wait = crate::failover::zone_loop::actuate::backoff_us(
            config.create_backoff_us,
            config.create_backoff_max_us,
            failures,
        );
        let gap = pair[1].0 - pair[0].0;
        assert!((wait..wait + tick_us).contains(&gap), "{sent:?}");
    }
    assert!(made(&cell).is_empty());
    assert_eq!(cell.shard(1).generation, lost.generation);
    cell.clean();
}

/// Runs ticks until the receipt of shard 1 records a created volume, and returns that volume.
fn created(cell: &mut Cell) -> VolumeId {
    for _ in 0..40 {
        cell.tick();
        if let Some(volume) = receipt(cell, 1).and_then(|held| held.phase.volume()) {
            return volume;
        }
    }
    panic!("no create within 40 ticks");
}

/// What a call that makes no store or provider request leaves equal: the stored shard and active-volume records,
/// the census, the length of the world's event log, and the provider's creates and settling reads.
fn requests_made(cell: &Cell) -> impl PartialEq + std::fmt::Debug + use<> {
    let now = cell.snapshot();
    let world = &cell.fixture.world;
    let provider = (world.provider.calls, world.provider.reads);
    (now.shards, now.census, world.events().len(), provider)
}

/// TICK-ORDER: `observe` revokes the survey on entry, so `actuate` skips the due provider create.
#[test]
fn actuate_makes_no_provider_call_on_a_refused_survey_whose_create_is_due() {
    use crate::failover::zone_loop::actuate::Discard;
    let (mut first, _) = lost_zone();
    let mut ticks = 0;
    while calls(&first) == 0 {
        assert!(ticks < 80, "no create within 80 ticks");
        first.tick();
        ticks += 1;
    }
    assert_eq!(calls(&first), 1);

    let (mut cell, _) = lost_zone();
    for _ in 1..ticks {
        cell.tick();
    }
    let due = cell.survey();
    let replacing = |step: &Step| matches!(step, Step::Replace { .. });
    assert!(due.plan().steps.iter().any(replacing));
    let directory = Ok(cell.fixture.directory());
    let observed = (cell.zone).observe(directory, &mut cell.fixture.world, cell.now_us);
    assert!(observed.zone.is_ok());
    let before = requests_made(&cell);
    assert_eq!(calls(&cell), 0);
    let gate = StandbyGate::qualified();
    let world = &mut cell.fixture.world;
    let refused = cell.zone.actuate(&gate, &due, cell.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    assert_eq!(requests_made(&cell), before);
}

/// Sets the status and the layout tag of `volume`'s row of the zone listing.
fn relist(cell: &mut Cell, volume: VolumeId, status: VolumeStatus, tag: Option<Layout>) {
    let mut rows = cell.fixture.world.volumes.iter_mut();
    let row = rows.find(|row| row.volume == volume).unwrap();
    (row.condition.status, row.layout) = (status, tag);
}

/// TICK-ORDER beside LAYOUT-LISTED, ahead of each of the four effects that check gates: the attach record, the
/// attach request, the naming and the flip. The step reads the replacement's health from the loop's volume memory
/// and its capacity and layout tag from the survey's listing. A loop whose replacement lists `Ok` under the tag of
/// its layout makes the row's effect on its survey. A survey lists the replacement `Warning` under that tag, and
/// an `observe` at the same time, over the same directory and reports, lists it `Ok` with no tag. Neither listing
/// admits the effect: a twin loop that takes its own survey of the same history and actuates it with no later
/// `observe` waits `Unhealthy`, and the loop's next survey raises the `Layout` alarm of a row with no tag. The
/// later `observe` revokes the first survey, so its actuation is refused with no store or provider request and
/// leaves the replacement's record, the attach requests and the shard record as they stood.
#[test]
fn a_created_replacement_s_step_pairs_no_later_listing_s_health_with_its_survey_s_layout() {
    use crate::failover::records::LayoutRefusal;
    use crate::failover::zone_loop::actuate::Discard;
    use crate::failover::zone_loop::observe::Observation;
    use crate::failover::zone_loop::sources::AttachReply;
    type Reach = fn(&mut Cell) -> VolumeId;
    let gate = StandbyGate::qualified();
    let accepted = Replaced::Requested(AttachReply::Accepted);
    let stages: [(&str, Reach, Replaced); 4] = [
        ("attach record", created, Replaced::Recorded),
        ("attach request", recorded, accepted),
        ("naming", attached, Replaced::Named),
        ("flip", fenced, Replaced::Flipped),
    ];
    for (stage, reach, effect) in stages {
        let staged = |status: VolumeStatus| {
            let (mut cell, lost) = lost_zone();
            let replacement = reach(&mut cell);
            let held = crate::failover::sim::layout();
            relist(&mut cell, replacement, status, Some(held));
            let survey = cell.survey();
            (cell, lost, replacement, survey)
        };
        let listed = |observation: &Observation, volume: VolumeId| {
            let view = observation.zone.as_ref().unwrap();
            let mut rows = view.volumes.as_ref().unwrap().iter();
            let row = rows.find(|row| row.volume == volume).unwrap();
            (row.condition.status, row.units, row.layout)
        };
        let stands = |cell: &Cell, volume: VolumeId| {
            let requested = cell.attach_calls().len();
            (record_of(cell, volume), cell.shard(1), requested)
        };
        let replaced = |outcomes: &[Outcome]| {
            let replaces = |outcome: &&Outcome| matches!(outcome.step, Step::Replace { .. });
            let step = outcomes.iter().find(replaces);
            step.map(|outcome| (outcome.verdict, outcome.replaced))
        };

        let (mut control, _, _, survey) = staged(VolumeStatus::Ok);
        let outcomes = control.actuate(&survey);
        let made = Some((Verdict::Advance, Some(effect)));
        assert_eq!(replaced(&outcomes), made, "{stage}");

        let (mut twin, _, replacement, survey) = staged(VolumeStatus::Warning);
        let before = stands(&twin, replacement);
        let outcomes = twin.actuate(&survey);
        let unhealthy = match effect {
            Replaced::Flipped => Some((Verdict::Alarm(Reason::Fence), None)),
            _ => Some((Verdict::Wait(Reason::Unhealthy), None)),
        };
        assert_eq!(replaced(&outcomes), unhealthy, "{stage}");
        assert_eq!(stands(&twin, replacement), before, "{stage}");

        let (mut cell, lost, replacement, survey) = staged(VolumeStatus::Warning);
        let held = crate::failover::sim::layout();
        let warning = (VolumeStatus::Warning, UNITS, Some(held));
        assert_eq!(
            listed(survey.observation(), replacement),
            warning,
            "{stage}"
        );
        let health = cell.zone.volumes.health(replacement, cell.zone.ticks);
        assert_eq!(health, Some(Health::Impaired), "{stage}");
        let replaces = |step: &Step| matches!(step, Step::Replace { .. });
        assert!(survey.plan().steps.iter().any(replaces), "{stage}");
        relist(&mut cell, replacement, VolumeStatus::Ok, None);
        let directory = Ok(cell.fixture.directory());
        let observed = (cell.zone).observe(directory, &mut cell.fixture.world, cell.now_us);
        let tagless = (VolumeStatus::Ok, UNITS, None);
        assert_eq!(listed(&observed, replacement), tagless, "{stage}");
        let health = cell.zone.volumes.health(replacement, cell.zone.ticks);
        assert_eq!(health, Some(Health::Available), "{stage}");
        let before = (requests_made(&cell), stands(&cell, replacement));
        let world = &mut cell.fixture.world;
        let refused = cell.zone.actuate(&gate, &survey, cell.now_us, world);
        assert_eq!(refused.err(), Some(Discard::Superseded), "{stage}");
        let after = (requests_made(&cell), stands(&cell, replacement));
        assert_eq!(after, before, "{stage}");

        let (next, outcomes) = cell.tick();
        assert_eq!(listed(next.observation(), replacement), tagless, "{stage}");
        let clause = LayoutRefusal::Tag { listed: None };
        let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
        assert_eq!(replaced(&outcomes), Some((alarm, None)), "{stage}");
        assert_eq!(stands(&cell, replacement), before.1, "{stage}");
        assert_eq!(cell.shard(1).generation, lost.generation, "{stage}");
    }
}

/// TICK-ORDER beside ABANDON-ENTRY: the abandon of a created replacement reads the replacement's loss from the
/// loop's volume memory and the run of complete views from the survey. A survey lists the replacement in `error`
/// for the first time, which reads impaired, so a twin loop that takes its own survey of the same history and
/// actuates it with no later `observe` waits `Unhealthy`. An `observe` half a tick later lists the replacement in `error` again, which reads lost. That
/// `observe` revokes the survey, so its actuation is refused with no store or provider request and keeps the
/// replacement unretired and the receipt at its first attempt.
#[test]
fn a_created_replacement_s_abandon_reads_no_later_listing_s_loss() {
    use crate::failover::zone_loop::actuate::Discard;
    let staged = || {
        let (mut cell, _) = lost_zone();
        let replacement = created(&mut cell);
        cell.fixture.world.volume(replacement, error());
        let survey = cell.survey();
        (cell, replacement, survey)
    };
    let stands = |cell: &Cell, volume: VolumeId| (record_of(cell, volume), receipt(cell, 1));

    let (mut twin, replacement, survey) = staged();
    let before = stands(&twin, replacement);
    let outcomes = twin.actuate(&survey);
    let unhealthy = Some(Verdict::Wait(Reason::Unhealthy));
    assert_eq!(replace_verdict(&outcomes), unhealthy);
    assert_eq!(stands(&twin, replacement), before);

    let (mut cell, replacement, survey) = staged();
    let health = |cell: &Cell| cell.zone.volumes.health(replacement, cell.zone.ticks);
    assert_eq!(health(&cell), Some(Health::Impaired));
    cell.now_us += cell.bounds.config().tick_us.div_ceil(2);
    let directory = Ok(cell.fixture.directory());
    let observed = (cell.zone).observe(directory, &mut cell.fixture.world, cell.now_us);
    assert!(observed.zone.is_ok());
    assert_eq!(health(&cell), Some(Health::Lost));
    let before = (requests_made(&cell), stands(&cell, replacement));
    assert!(before.1.0.state < VolumeState::Retired);
    let gate = StandbyGate::qualified();
    let world = &mut cell.fixture.world;
    let refused = cell.zone.actuate(&gate, &survey, cell.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    assert_eq!((requests_made(&cell), stands(&cell, replacement)), before);

    let outcomes = cell.run_until(4, |cell| {
        record_of(cell, replacement).state == VolumeState::Retired
    });
    let abandoned = |outcome: &Outcome| outcome.replaced == Some(Replaced::Abandoned);
    assert_eq!(
        outcomes.iter().filter(|outcome| abandoned(outcome)).count(),
        1
    );
}

/// FLIP-ENTRY oracle: the shard advanced its generation to a volume other than the one its receipt records as
/// created.
fn flip_breach(cell: &Cell, lost: &ShardRecord) -> Option<VolumeId> {
    flip_breach_of(&cell.shard(1), cell, lost)
}

/// ABANDON-ENTRY oracle: the receipt stands past its first attempt while a volume an earlier attempt made never read
/// lost in the zone listing (`seen_lost`).
fn abandon_breach(cell: &Cell, seen_lost: &BTreeSet<VolumeId>) -> Option<VolumeId> {
    let held = receipt(cell, 1)?;
    let made = made(cell);
    let earlier = made.iter().filter(|(token, _)| *token != held.token());
    earlier
        .map(|&(_, volume)| volume)
        .find(|volume| !seen_lost.contains(volume))
}

/// Runs ticks until shard 1's record names its receipt's created volume spare, and returns that volume.
pub(super) fn named(cell: &mut Cell) -> VolumeId {
    for _ in 0..60 {
        cell.tick();
        let made = receipt(cell, 1).and_then(|held| held.phase.volume());
        if let Some((spare, _)) = cell.shard(1).spare
            && Some(spare) == made
        {
            return spare;
        }
    }
    panic!("no spare named within 60 ticks");
}

/// `fenced` returns shard 1's named spare when the next survey can flip it.
pub(super) fn fenced(cell: &mut Cell) -> VolumeId {
    let spare = named(cell);
    let settle_us = cell.bounds.config().detach_settle_us;
    for _ in 0..FLIP_TICKS {
        let kept = cell.zone.fence_kept(shard(1)).flatten();
        if kept.is_some_and(|at| cell.now_us >= at + settle_us) {
            return spare;
        }
        cell.tick();
    }
    panic!("no fence settled within {FLIP_TICKS} ticks");
}

/// VERIFY-BEFORE-NAMING: a replacement whose attachment listing shows a foreign instance, before its naming as spare
/// and after it, is retired in the records and raises `Foreign`; it is never named or flipped, also after the foreign
/// attachment leaves. Skipping the listing check for a named spare fails the second case, which flips.
#[test]
fn a_wrongly_attached_replacement_is_never_promoted() {
    for after_naming in [false, true] {
        let (mut cell, lost) = lost_zone();
        let replacement = match after_naming {
            true => named(&mut cell),
            false => created(&mut cell),
        };
        let foreign = crate::failover::attachments::InstanceId::new("i-0000beef").unwrap();
        let shard_key = Key::Shard(shard(1));
        let versions = cell.store().0.borrow().versions(&shard_key).len();
        cell.fixture.world.attach(replacement, foreign);
        let mut alarms = 0;
        for _ in 0..20 {
            let (_, outcomes) = cell.tick();
            alarms += (outcomes.iter())
                .filter(|outcome| outcome.verdict == Verdict::Alarm(Reason::Foreign))
                .count();
        }
        assert!(alarms > 0, "after naming {after_naming}");
        if !after_naming {
            let store = cell.store().0.borrow();
            let later = &store.versions(&shard_key)[versions..];
            let named = later.iter().any(|item| {
                let record = ShardRecord::decode(&item.value).unwrap();
                record.spare.is_some_and(|(spare, _)| spare == replacement)
            });
            assert!(
                !named,
                "no committed shard version names the foreign-attached volume"
            );
        }
        assert_eq!(
            record_of(&cell, replacement).state,
            VolumeState::Retired,
            "after naming {after_naming}"
        );
        assert_eq!(cell.shard(1).spare, None);
        assert_eq!(cell.shard(1).generation, lost.generation);
        cell.fixture.world.detach(replacement, foreign);
        for _ in 0..40 {
            cell.tick();
        }
        assert_eq!(
            cell.shard(1).generation,
            lost.generation,
            "after naming {after_naming}"
        );
        assert_eq!(cell.shard(1).spare, None);
        assert_eq!(flip_breach(&cell, &lost), None);
        let held = receipt(&cell, 1).unwrap();
        assert_eq!((held.attempt, held.phase), (1, Phase::Created(replacement)));
    }
}

/// ABANDON-ENTRY: a replacement that reads impaired is left as it is, and one that reads lost is retired and its
/// receipt moves to the next attempt, whose token makes a second volume that the shard flips to. Under a held
/// receipt a lost replacement is neither retired nor abandoned. The planted control raises the attempt with no loss
/// observed and the oracle names the volume; a flip to a volume the receipt did not create is named by the flip
/// oracle.
#[test]
fn a_lost_replacement_is_abandoned_only_on_its_observed_loss_under_an_unheld_receipt() {
    let (mut cell, lost) = lost_zone();
    let first = created(&mut cell);
    let mut seen_lost = BTreeSet::new();
    cell.fixture.world.volume(first, warning());
    for _ in 0..10 {
        cell.tick();
    }
    assert_eq!(
        receipt(&cell, 1).unwrap().attempt,
        1,
        "an impaired replacement stays"
    );
    assert_eq!(record_of(&cell, first).state, VolumeState::Provisioning);
    cell.fixture.world.volume(first, error());
    let needed = cell.bounds.config().loss_ticks;
    let mut errors = 0;
    for _ in 0..FLIP_TICKS {
        cell.tick();
        errors += 1;
        if errors >= needed {
            seen_lost.insert(first);
        }
        let retired = record_of(&cell, first).state == VolumeState::Retired;
        let advanced = receipt(&cell, 1).unwrap().attempt > 1;
        assert_eq!(
            early(errors, needed, retired || advanced),
            None,
            "the abandon waits for the loop to read the volume lost"
        );
        if flipped(&cell, &lost) {
            break;
        }
    }
    assert_eq!(early(1, needed, true), Some(1), "the planted control");
    assert_eq!(record_of(&cell, first).state, VolumeState::Retired);
    let held = receipt(&cell, 1).unwrap();
    assert_eq!(held.attempt, 2);
    assert_eq!(made(&cell).len(), 2);
    assert_eq!(held.phase, Phase::Created(cell.shard(1).active));
    assert_eq!(abandon_breach(&cell, &seen_lost), None);
    assert_eq!(flip_breach(&cell, &lost), None);
    assert_eq!(
        abandon_breach(&cell, &BTreeSet::new()),
        Some(first),
        "the planted control"
    );
    let mut planted = cell.shard(1);
    planted.active = first;
    assert_eq!(
        flip_breach_of(&planted, &cell, &lost),
        Some(first),
        "the planted control"
    );

    let (mut cell, lost) = lost_zone();
    let first = created(&mut cell);
    cell.fixture.world.volume(volume(2), warning());
    let holds = |cell: &Cell| cell.zone.telemetry.events.decisions[at(DECISIONS, Decided::Hold)];
    let before = holds(&cell);
    for _ in 0..4 {
        cell.tick();
    }
    assert!(receipt(&cell, 1).unwrap().held);
    assert_eq!(
        holds(&cell),
        before + 1,
        "the latch's decision reaches the status events once"
    );
    cell.fixture.world.volume(volume(2), in_use());
    cell.fixture.world.volume(first, error());
    for _ in 0..10 {
        cell.tick();
    }
    let held = receipt(&cell, 1).unwrap();
    assert_eq!((held.attempt, held.phase), (1, Phase::Created(first)));
    assert_ne!(
        record_of(&cell, first).state,
        VolumeState::Retired,
        "a held receipt keeps its volume"
    );
    assert_eq!(cell.shard(1).generation, lost.generation);
}

fn flip_breach_of(now: &ShardRecord, cell: &Cell, lost: &ShardRecord) -> Option<VolumeId> {
    let made = receipt(cell, 1).and_then(|held| held.phase.volume());
    (now.generation > lost.generation && Some(now.active) != made).then_some(now.active)
}

/// ABANDON-ENTRY oracle per tick: the number of error listings of the replacement when the loop retired it or
/// advanced its receipt before `needed` such listings let the loop read it lost.
fn early(errors: u32, needed: u32, abandoned: bool) -> Option<u32> {
    (abandoned && errors < needed).then_some(errors)
}

/// LOSS-NEEDS-EVIDENCE across the receipt: once the receipt opens, a tick whose evidence no longer reads the loss
/// takes no further effect, and the replacement resumes when the loss reads again on complete views.
#[test]
fn an_open_receipt_advances_only_while_the_loss_still_reads() {
    let (mut cell, lost) = lost_zone();
    for _ in 0..20 {
        cell.tick();
        if receipt(&cell, 1).is_some() {
            break;
        }
    }
    assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Open);
    cell.fixture.world.volume(volume(1), in_use());
    let mut unconfirmed = 0;
    for _ in 0..10 {
        let (_, outcomes) = cell.tick();
        unconfirmed += (outcomes.iter())
            .filter(|outcome| outcome.verdict == Verdict::Wait(Reason::Unconfirmed))
            .count();
    }
    assert!(unconfirmed > 0);
    assert_eq!(calls(&cell), 0, "no create without the loss");
    cell.fixture.world.volume(volume(1), error());
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    replaced_once(&cell, &lost, false).unwrap();

    let (mut cell, lost) = lost_zone();
    let replacement = created(&mut cell);
    cell.fixture.world.volume(volume(1), in_use());
    for _ in 0..10 {
        cell.tick();
    }
    assert_eq!(
        record_of(&cell, replacement).state,
        VolumeState::Provisioning
    );
    assert_eq!(
        (cell.shard(1).spare, cell.shard(1).generation),
        (None, lost.generation)
    );
}

/// Two loops that survey and act on every tick from the loss on flip the shard once to one volume of one token.
#[test]
fn two_loops_replacing_one_shard_flip_it_once() {
    let (mut cell, lost) = lost_zone();
    let quiet = Faults::default();
    let (hook, after) = (Hook::default(), After::default());
    let mut second = Cell::open(&cell.fixture, &quiet, &hook, &after, &cell.bounds);
    let gate = StandbyGate::qualified();
    for _ in 0..FLIP_TICKS {
        let directory = Ok(cell.fixture.directory());
        let theirs = second.survey(directory, &mut cell.fixture.world, cell.now_us);
        let world = &mut cell.fixture.world;
        second.actuate(&gate, &theirs, cell.now_us, world).unwrap();
        cell.tick();
        if flipped(&cell, &lost) {
            break;
        }
    }
    for _ in 0..4 {
        cell.tick();
    }
    replaced_once(&cell, &lost, false).unwrap();
    cell.clean();
}

/// Every phase of the tick feeds the status's events, the enrollment and attach steps and the
/// replacement's decision and create, and the next tick's part carries the counts.
#[test]
fn each_phase_of_the_tick_feeds_the_status_events() {
    use crate::failover::report::status::{ATTACHES, AttachOutcome, RESERVATIONS, Reservation};
    let (mut cell, lost) = lost_zone();
    cell.fixture.waiting = true;
    let events = cell.zone.telemetry.events;
    assert_eq!(
        events.reservations[at(RESERVATIONS, Reservation::Reserved)],
        2
    );
    assert_eq!(events.attaches[at(ATTACHES, AttachOutcome::Recorded)], 2);
    assert_eq!(events.attaches[at(ATTACHES, AttachOutcome::Requested)], 2);
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    let directory = Ok(cell.fixture.directory());
    let part = cell
        .zone
        .tick(directory, &mut cell.fixture.world, cell.now_us)
        .part;
    assert_eq!(part.events.decisions[at(DECISIONS, Decided::Provision)], 1);
    assert_eq!(part.events.creates[at(CREATES, Create::Created)], 1);
    assert_eq!(
        part.events.attaches[at(ATTACHES, AttachOutcome::Requested)],
        3
    );
    assert_eq!(
        part.events.attaches[at(ATTACHES, AttachOutcome::Recorded)],
        3,
        "the replacement's attach record"
    );
    assert_eq!(part.events, cell.zone.telemetry.events);
}

/// A reconciler over the cell's store beside the loop's own, as a second loop or the operator.
pub(super) fn peer(cell: &Cell) -> Reconciler<AsReconciler<Shared>, MemLog> {
    Reconciler::new(reconciler_client(cell.store()))
}

pub(super) fn peer_flip(
    cell: &Cell,
    target: Target,
    spare: (VolumeId, Host),
) -> Result<Flip, ReconcileError> {
    let mut peer = peer(cell);
    let peers = cell.fixture.directory().peers();
    let gate = StandbyGate::qualified();
    let witness = peer.displacement(&gate, shard(1), target, spare, &peers, &[])?;
    let listings = witness.emptied([S, 2 * S]);
    let timing = Settle {
        requested: 0,
        settle: S,
    };
    let fence = Fence {
        witness: &witness,
        listings: &listings,
        timing,
    };
    peer.flip_to(&gate, fence)
}

/// Ticks until shard 1's replacement record holds its attach event, and returns the replacement.
pub(super) fn recorded(cell: &mut Cell) -> VolumeId {
    for _ in 0..40 {
        let (_, outcomes) = cell.tick();
        let recorded = |outcome: &Outcome| outcome.replaced == Some(Replaced::Recorded);
        if outcomes.iter().any(recorded) {
            return receipt(cell, 1)
                .and_then(|held| held.phase.volume())
                .unwrap();
        }
    }
    panic!("no attach record within 40 ticks");
}

pub(super) fn attached(cell: &mut Cell) -> VolumeId {
    let replacement = recorded(cell);
    for _ in 0..40 {
        let own = cell
            .fixture
            .world
            .volumes
            .iter()
            .any(|listed| listed.volume == replacement && !listed.attachments.is_empty());
        if own {
            assert_eq!(cell.shard(1).spare, None);
            return replacement;
        }
        let survey = cell.survey();
        let advances = survey
            .plan()
            .steps
            .iter()
            .any(|step| matches!(step, Step::Replace { .. }));
        assert!(advances, "the replacement's attach request is planned");
        cell.actuate(&survey);
        cell.now_us += 10 * S;
    }
    panic!("no attachment of the replacement within 40 surveys");
}

/// ABANDON-ENTRY with a hold that latches after the survey: the loop surveys an unheld receipt whose created volume
/// reads lost, another reconciler latches the hold, and the actuation of that survey keeps the volume unretired, the
/// receipt at its attempt and the generation unchanged.
#[test]
fn a_hold_latched_after_the_survey_keeps_the_lost_replacement() {
    let (mut cell, lost) = lost_zone();
    let first = created(&mut cell);
    cell.fixture.world.volume(first, error());
    for _ in 1..cell.bounds.config().loss_ticks {
        cell.tick();
    }
    let survey = cell.survey();
    let held = receipt(&cell, 1).unwrap();
    let latched = peer(&cell).latch(&StandbyGate::qualified(), held.request);
    assert!(latched.unwrap().value().held);
    let outcomes = cell.actuate(&survey);
    let verdict = (outcomes.iter())
        .find(|outcome| matches!(outcome.step, Step::Replace { .. }))
        .map(|outcome| outcome.verdict);
    assert_eq!(verdict, Some(Verdict::Wait(Reason::Held)));
    assert_ne!(record_of(&cell, first).state, VolumeState::Retired);
    let now = receipt(&cell, 1).unwrap();
    assert_eq!(
        (now.attempt, now.phase, now.held),
        (1, Phase::Created(first), true)
    );
    assert_eq!(cell.shard(1).generation, lost.generation);
}

/// CREATE-AFTER-ISSUE with a stale survey: the loop surveys its receipt's last admitted attempt, a second reconciler
/// fails that attempt, and the actuation of the survey, with this loop's create timers cleared, sends no create for
/// the attempt past `create_attempts_max`.
#[test]
fn a_create_on_a_stale_survey_sends_no_attempt_past_the_bound() {
    let (mut cell, _lost) = lost_zone();
    let max = cell.bounds.config().create_attempts_max;
    for _ in 0..200 {
        let held = receipt(&cell, 1);
        if held
            .as_ref()
            .is_some_and(|held| held.attempt == max && held.phase == Phase::Open)
        {
            break;
        }
        if let Some(held) = held {
            cell.fixture.world.provider.failed.push(held.token());
        }
        cell.tick();
    }
    let open = receipt(&cell, 1).unwrap();
    assert_eq!((open.attempt, open.phase), (max, Phase::Open));
    let survey = cell.survey();
    cell.zone.creates.clear();
    let mut failing = Provisioner::default();
    failing.failed.push(open.token());
    let failed =
        peer(&cell).create_replacement(&StandbyGate::qualified(), shard(1), 0, &mut failing);
    assert_eq!(
        failed.err(),
        Some(ReconcileError::Create(CreateError::Failed))
    );
    let before = calls(&cell);
    let outcomes = cell.actuate(&survey);
    let replaced = (outcomes.iter()).find(|outcome| matches!(outcome.step, Step::Replace { .. }));
    assert_eq!(
        replaced.map(|outcome| outcome.verdict),
        Some(Verdict::Wait(Reason::Moved))
    );
    assert_eq!(calls(&cell), before, "no create of attempt {}", max + 1);
    let now = receipt(&cell, 1).unwrap();
    assert_eq!((now.attempt, now.phase), (max + 1, Phase::Open));
}

pub(super) fn open_with(
    cell: &mut Cell,
    lost: &ShardRecord,
    layout: Layout,
    released: bool,
) -> Receipt {
    open_at(cell, lost, (layout, 1), released)
}

pub(super) fn open_at(
    cell: &mut Cell,
    lost: &ShardRecord,
    (layout, attempt): (Layout, u32),
    released: bool,
) -> Receipt {
    let evidence = (lost.active, crate::failover::loss::Health::Lost);
    let Decision::Provision(request) = crate::failover::loss::decide(lost, evidence, 0) else {
        panic!("the loss of the shard provisions");
    };
    let open = Receipt {
        request,
        layout,
        attempt,
        phase: Phase::Open,
        held: false,
        released,
        fence: None,
        cause: crate::failover::loss::Cause::Loss,
        judged: None,
    };
    reconciler_client(cell.store())
        .create(Key::Replacement(lost.shard), open.clone())
        .unwrap();
    open
}

fn alarms(cell: &mut Cell, alarm: Verdict) -> bool {
    (0..40).any(|_| replace_verdict(&cell.tick().1) == Some(alarm))
}

/// REPLACE for an open receipt whose layout `Layout::check_created` refuses: each tick's step raises the refusal
/// before budget allocation.
#[test]
fn an_open_receipt_of_a_layout_the_created_rule_refuses_alarms_ahead_of_the_budget() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let (slots, entries) = (u64::from(held.slots), u64::from(held.entries));
    let units = crate::failover::records::prefix_floor(slots, entries).unwrap();
    let refused = open_with(&mut cell, &lost, Layout { units, ..held }, false);
    let clause = refused.layout.check_created().unwrap_err();
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    assert!(alarms(&mut cell, alarm));
    for _ in 0..3 {
        let (_, outcomes) = cell.tick();
        assert_eq!(replace_verdict(&outcomes), Some(alarm));
        assert!(cell.zone.tried.is_empty(), "{:?}", cell.zone.tried);
    }
    assert_eq!(calls(&cell), 0);
    assert_eq!(receipt(&cell, 1), Some(refused));
}

/// When the open receipt's layout exceeds the provider's limit, each tick's step raises the provider's refusal.
#[test]
fn a_layout_the_provider_refuses_keeps_the_loop_s_receipt_open() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let open = open_with(&mut cell, &lost, held, false);
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: held.units,
        max: held.units - 1,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    assert!(alarms(&mut cell, alarm));
    for _ in 0..3 {
        let (_, outcomes) = cell.tick();
        assert_eq!(replace_verdict(&outcomes), Some(alarm));
    }
    assert_eq!(calls(&cell), 0);
    assert_eq!(receipt(&cell, 1), Some(open));
}

/// Stores shard 1's receipt for the loss of `lost`, issued at attempt 1 for `layout`, through an open receipt
/// and the issue write over it.
fn issued_with(cell: &mut Cell, lost: &ShardRecord, layout: Layout) -> Receipt {
    issued_at(cell, lost, layout, false)
}

/// Stores the receipt of `lost`'s shard for the loss of `lost`, issued at attempt 1 for `layout` and `released`
/// as given, through an open receipt and the issue write over it.
pub(super) fn issued_at(
    cell: &mut Cell,
    lost: &ShardRecord,
    layout: Layout,
    released: bool,
) -> Receipt {
    let open = open_with(cell, lost, layout, released);
    let issued = Receipt {
        phase: Phase::Issued,
        ..open
    };
    let mut client = reconciler_client(cell.store());
    let key = Key::Replacement(lost.shard);
    let read = client.read::<Receipt>(key).unwrap();
    client.replace(&read, issued.clone()).unwrap();
    issued
}

fn settling_reads(cell: &Cell) -> usize {
    cell.fixture.world.provider.reads
}

/// Each settling read among `outcomes`, with its step's verdict.
fn settled(outcomes: &[Outcome]) -> Vec<(Verdict, Result<Option<VolumeId>, SettleError>)> {
    let read = |outcome: &Outcome| match outcome.replaced {
        Some(Replaced::Settled(answer)) => Some((outcome.verdict, answer)),
        _ => None,
    };
    outcomes.iter().filter_map(read).collect()
}

#[test]
fn the_loop_settles_an_issued_receipt_of_a_refused_layout_by_its_read_and_keeps_the_volume_unattached()
 {
    let (mut cell, lost) = lost_zone();
    cell.fixture.waiting = true;
    let held = crate::failover::sim::layout();
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    let issued = issued_with(&mut cell, &lost, wide);
    let attaches = cell.attach_calls().len();
    let tagged = VolumeId::new("vol-0c0").unwrap();
    let provider = &mut cell.fixture.world.provider;
    provider.volume_units = Some(held.units + 2);
    assert_eq!(provider.admits(&held), Ok(()));
    provider.created.push((issued.token(), tagged));
    provider.unread = 1;
    let unread = Verdict::Alarm(Reason::Step(ReconcileError::Settle(SettleError::Unread)));
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: wide.units,
        max: held.units,
    };
    let refused = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    let mut reads = Vec::new();
    let mut alarmed = 0;
    for _ in 0..80 {
        let (_, outcomes) = cell.tick();
        for read in settled(&outcomes) {
            reads.push((cell.now_us, read));
        }
        alarmed += usize::from(replace_verdict(&outcomes) == Some(refused));
    }
    let answers: Vec<_> = reads.iter().map(|&(_, read)| read).collect();
    assert_eq!(
        answers,
        [
            (unread, Err(SettleError::Unread)),
            (Verdict::Advance, Ok(Some(tagged)))
        ]
    );
    let settle_us = cell.bounds.config().create_settle_us;
    let gap = reads[1].0 - reads[0].0;
    assert!((settle_us..settle_us + 10 * S).contains(&gap), "{gap}");
    let created = Receipt {
        phase: Phase::Created(tagged),
        ..issued.clone()
    };
    assert_eq!(receipt(&cell, 1), Some(created));
    assert!(alarmed > 3, "{alarmed}");
    let record = record_of(&cell, tagged);
    assert_eq!((record.shard, record.layout), (Some(shard(1)), wide));
    assert!(record.events.is_empty(), "{:?}", record.events);
    assert_eq!(cell.attach_calls().len(), attaches);
    let now = cell.shard(1);
    assert_eq!(
        (now.generation, now.active, now.spare),
        (lost.generation, lost.active, lost.spare)
    );
    let provider = &cell.fixture.world.provider;
    assert_eq!((provider.calls, provider.reads), (0, 2));
    assert_eq!(provider.settles, vec![(issued.token(), wide); 2]);
    let events = &cell.zone.telemetry.events;
    assert_eq!(events.creates, [0; CREATES.len()]);
    cell.clean();
}

/// Two volumes under the issued token: each settling read raises the `Settle(Ambiguous)` alarm and counts one
/// `Create` step error, the reads stand `create_settle_us` or more apart, and after every tick the receipt
/// equals the issued one, with zero creates sent and the shard at its lost generation.
#[test]
fn an_ambiguous_settling_read_alarms_at_each_read_and_keeps_the_receipt_issued() {
    use crate::failover::report::status::{STEP_ERRORS, StepError};
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let issued = issued_with(&mut cell, &lost, held);
    let provider = &mut cell.fixture.world.provider;
    provider.volume_units = Some(held.units + 1);
    for name in ["vol-0c0", "vol-0c1"] {
        let tagged = VolumeId::new(name).unwrap();
        provider.created.push((issued.token(), tagged));
    }
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Settle(SettleError::Ambiguous)));
    let mut reads = Vec::new();
    for _ in 0..60 {
        let (_, outcomes) = cell.tick();
        for read in settled(&outcomes) {
            assert_eq!(read, (alarm, Err(SettleError::Ambiguous)));
            reads.push(cell.now_us);
        }
        assert_eq!(receipt(&cell, 1), Some(issued.clone()));
    }
    assert!(reads.len() >= 2, "{reads:?}");
    assert_eq!((calls(&cell), settling_reads(&cell)), (0, reads.len()));
    let settle_us = cell.bounds.config().create_settle_us;
    for pair in reads.windows(2) {
        assert!(pair[1] - pair[0] >= settle_us, "{reads:?}");
    }
    let events = &cell.zone.telemetry.events;
    assert_eq!(
        events.errors[at(STEP_ERRORS, StepError::Create)] as usize,
        reads.len()
    );
    assert_eq!(events.creates, [0; CREATES.len()]);
    assert_eq!(cell.shard(1).generation, lost.generation);
    cell.clean();
}

#[test]
fn two_empty_settling_reads_a_settle_time_apart_open_the_next_attempt_which_the_provider_refuses() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let issued = issued_with(&mut cell, &lost, held);
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let reopened = Receipt {
        attempt: 2,
        phase: Phase::Open,
        ..issued.clone()
    };
    let mut reads = Vec::new();
    for _ in 0..80 {
        let (_, outcomes) = cell.tick();
        for read in settled(&outcomes) {
            reads.push((cell.now_us, read, receipt(&cell, 1)));
        }
        if receipt(&cell, 1).as_ref() == Some(&reopened) {
            break;
        }
    }
    let waits = (Verdict::Wait(Reason::Settling), Ok(None));
    let seen: Vec<_> = reads
        .iter()
        .map(|(_, read, held)| (*read, held.clone()))
        .collect();
    assert_eq!(
        seen,
        [(waits, Some(issued)), (waits, Some(reopened.clone()))]
    );
    let settle_us = cell.bounds.config().create_settle_us;
    assert!(reads[1].0 - reads[0].0 >= settle_us, "{reads:?}");
    let events = &cell.zone.telemetry.events;
    assert_eq!(events.creates, [0; CREATES.len()]);
    assert_eq!(
        events.errors,
        [0; crate::failover::report::status::STEP_ERRORS.len()]
    );
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: held.units,
        max: held.units - 1,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    assert!(alarms(&mut cell, alarm));
    assert_eq!(receipt(&cell, 1), Some(reopened));
    assert_eq!((calls(&cell), settling_reads(&cell)), (0, 2));
    assert!(made(&cell).is_empty());
    cell.clean();
}

#[test]
fn a_volume_that_lists_after_an_empty_settling_read_is_recorded_at_the_issued_attempt() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    let issued = issued_with(&mut cell, &lost, wide);
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    let tagged = VolumeId::new("vol-0c0").unwrap();
    let mut reads = Vec::new();
    for _ in 0..80 {
        let (_, outcomes) = cell.tick();
        let read = settled(&outcomes);
        if !read.is_empty() && reads.is_empty() {
            assert_eq!(receipt(&cell, 1), Some(issued.clone()));
            let provider = &mut cell.fixture.world.provider;
            provider.created.push((issued.token(), tagged));
        }
        reads.extend(read);
    }
    assert_eq!(
        reads,
        [
            (Verdict::Wait(Reason::Settling), Ok(None)),
            (Verdict::Advance, Ok(Some(tagged)))
        ]
    );
    let created = Receipt {
        phase: Phase::Created(tagged),
        ..issued
    };
    assert_eq!(receipt(&cell, 1), Some(created));
    assert_eq!((calls(&cell), settling_reads(&cell)), (0, 2));
    cell.clean();
}

#[test]
fn an_unconfirmed_answer_of_the_provider_itself_alarms_at_each_read() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let issued = issued_with(&mut cell, &lost, held);
    let provider = &mut cell.fixture.world.provider;
    provider.volume_units = Some(held.units + 1);
    provider.refuses = Some(SettleError::Unconfirmed);
    let unconfirmed = ReconcileError::Settle(SettleError::Unconfirmed);
    let alarm = Verdict::Alarm(Reason::Step(unconfirmed));
    let mut reads = 0;
    for _ in 0..80 {
        let (_, outcomes) = cell.tick();
        for read in settled(&outcomes) {
            assert_eq!(read, (alarm, Err(SettleError::Unconfirmed)));
            reads += 1;
        }
        assert_eq!(receipt(&cell, 1), Some(issued.clone()));
    }
    assert!(reads >= 2, "{reads}");
    assert_eq!((calls(&cell), settling_reads(&cell)), (0, reads));
    cell.clean();
}

#[test]
fn the_confirming_read_waits_a_settle_time_from_the_survey_after_the_first_empty_read() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    issued_with(&mut cell, &lost, held);
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let mut reads = Vec::new();
    for _ in 0..80 {
        let surveyed_us = cell.now_us;
        let (_, outcomes) = cell.tick();
        if !settled(&outcomes).is_empty() {
            reads.push((surveyed_us, cell.now_us));
        }
    }
    assert_eq!(reads.len(), 2, "{reads:?}");
    let settle_us = cell.bounds.config().create_settle_us;
    let (next_survey_us, confirming_us) = (reads[0].1, reads[1].0);
    assert!(next_survey_us > reads[0].0, "{reads:?}");
    assert!(confirming_us - next_survey_us >= settle_us, "{reads:?}");
    cell.clean();
}

/// The first survey after the empty read starts the `create_settle_us` interval. A survey 5 s short of the
/// interval's end still yields `Wait(Reason::Settling)` when actuated at the boundary; a survey at the boundary
/// triggers the confirming read.
#[test]
fn the_confirming_read_is_timed_by_surveys_and_not_by_actuations() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let issued = issued_with(&mut cell, &lost, held);
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let waits = (Verdict::Wait(Reason::Settling), Ok(None));
    assert_eq!(next_settling_read(&mut cell), waits);
    cell.now_us += 20 * S;
    let returned_us = cell.now_us;
    let settle_us = cell.bounds.config().create_settle_us;
    let boundary_us = returned_us + settle_us;
    while cell.now_us + 10 * S < boundary_us - 5 * S {
        let (_, outcomes) = cell.tick();
        assert_eq!(settled(&outcomes), [], "{}", cell.now_us);
    }
    cell.now_us = boundary_us - 5 * S;
    let survey = cell.survey();
    cell.now_us = boundary_us;
    let outcomes = cell.actuate(&survey);
    assert_eq!(settled(&outcomes), []);
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Wait(Reason::Settling))
    );
    assert_eq!(receipt(&cell, 1), Some(issued.clone()));
    let (_, outcomes) = cell.tick();
    assert_eq!(settled(&outcomes), [waits]);
    let reopened = Receipt {
        attempt: 2,
        phase: Phase::Open,
        ..issued
    };
    assert_eq!(receipt(&cell, 1), Some(reopened));
    assert_eq!(settling_reads(&cell), 2);
}

/// `next_settling_read` panics if 120 ticks elapse before a settling read.
pub(super) fn next_settling_read(
    cell: &mut Cell,
) -> (Verdict, Result<Option<VolumeId>, SettleError>) {
    for _ in 0..120 {
        let (_, outcomes) = cell.tick();
        if let Some(&read) = settled(&outcomes).first() {
            return read;
        }
    }
    panic!("no settling read within 120 ticks");
}

#[test]
fn an_empty_read_of_one_attempt_confirms_no_read_of_the_next_attempt() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let issued = issued_with(&mut cell, &lost, held);
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let waits = (Verdict::Wait(Reason::Settling), Ok(None));
    assert_eq!(next_settling_read(&mut cell), waits);
    assert_eq!(receipt(&cell, 1), Some(issued.clone()));
    let second = Receipt {
        attempt: 2,
        ..issued.clone()
    };
    let reopened = Receipt {
        phase: Phase::Open,
        ..second.clone()
    };
    let mut client = reconciler_client(cell.store());
    let read = client.read::<Receipt>(Key::Replacement(shard(1))).unwrap();
    let open = client.replace(&read, reopened).unwrap();
    client.replace(&open, second.clone()).unwrap();
    assert_eq!(next_settling_read(&mut cell), waits);
    assert_eq!(receipt(&cell, 1), Some(second.clone()));
    assert_eq!(next_settling_read(&mut cell), waits);
    let third = Receipt {
        attempt: 3,
        phase: Phase::Open,
        ..second
    };
    assert_eq!(receipt(&cell, 1), Some(third));
    assert_eq!((calls(&cell), settling_reads(&cell)), (0, 3));
}

#[test]
fn a_restarted_loop_confirms_an_empty_read_by_two_reads_of_its_own() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let issued = issued_with(&mut cell, &lost, held);
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let waits = (Verdict::Wait(Reason::Settling), Ok(None));
    assert_eq!(next_settling_read(&mut cell), waits);
    cell.restart();
    assert_eq!(next_settling_read(&mut cell), waits);
    assert_eq!(receipt(&cell, 1), Some(issued.clone()));
    assert_eq!(next_settling_read(&mut cell), waits);
    let reopened = Receipt {
        attempt: 2,
        phase: Phase::Open,
        ..issued
    };
    assert_eq!(receipt(&cell, 1), Some(reopened));
    assert_eq!((calls(&cell), settling_reads(&cell)), (0, 3));
}

/// Rebuilding the loop after an empty settling read preserves the issued receipt at attempt 1. Each run's status
/// counts that receipt as issued.
#[test]
fn a_loop_rebuilt_after_each_empty_read_keeps_the_receipt_issued_and_counts_it_in_each_status() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let issued = issued_with(&mut cell, &lost, held);
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let waits = (Verdict::Wait(Reason::Settling), Ok(None));
    for run in 1..=5 {
        assert_eq!(next_settling_read(&mut cell), waits, "run {run}");
        assert_eq!(receipt(&cell, 1), Some(issued.clone()), "run {run}");
        assert_eq!(part_of(&mut cell).receipts, [0, 1, 0, 0], "run {run}");
        cell.restart();
    }
    assert_eq!((calls(&cell), settling_reads(&cell)), (0, 5));
}

#[test]
fn a_loop_rebuilt_inside_each_settle_time_fires_replacement_issued_and_one_run_keeps_it_silent() {
    use crate::failover::report::alarm_tests::controls::{self, Twin};
    use crate::failover::report::alarm_tests::{fired_on_boots, fired_on_parts, window_of};
    let window = window_of("replacement-issued");
    let history = |rebuilt: bool| {
        let (mut cell, lost) = lost_zone();
        let held = crate::failover::sim::layout();
        let issued = issued_with(&mut cell, &lost, held);
        cell.fixture.world.provider.volume_units = Some(held.units + 1);
        let config = cell.bounds.config();
        let settle_ticks = usize::try_from(config.create_settle_us / config.tick_us).unwrap();
        let mut boots = vec![Vec::new()];
        for tick in 0..window + 2 * settle_ticks {
            if rebuilt && tick > 0 && tick % (settle_ticks / 2) == 0 {
                cell.restart();
                boots.push(Vec::new());
            }
            cell.tick();
            boots.last_mut().unwrap().push(part_of(&mut cell));
        }
        (boots, receipt(&cell, 1), issued, settling_reads(&cell))
    };
    let first = |boots: &[Vec<crate::failover::report::status::ZonePart>], statuses: usize| {
        let mut left = statuses;
        let mut kept = Vec::new();
        for boot in boots {
            let taken = left.min(boot.len());
            kept.push(boot[..taken].to_vec());
            left -= taken;
        }
        kept
    };
    let (boots, kept, issued, reads) = history(true);
    assert!(boots.len() > 8, "{}", boots.len());
    assert_eq!(
        fired_on_boots("replacement-issued", &first(&boots, window - 1)),
        0
    );
    assert_eq!(
        fired_on_boots("replacement-issued", &first(&boots, window)),
        1
    );
    assert_eq!(fired_on_boots("replacement-issued", &boots), 1);
    let rebuilt = boots.concat();
    assert_eq!(kept, Some(issued));
    assert!(reads >= 4, "{reads}");
    let (once, kept, issued, reads) = history(false);
    let once = once.concat();
    let reopened = Receipt {
        attempt: 2,
        phase: Phase::Open,
        ..issued
    };
    assert_eq!((kept, reads), (Some(reopened), 2));
    for (at, (fault, clean)) in rebuilt.iter().zip(&once).enumerate() {
        assert_eq!(fault.receipts, [0, 1, 0, 0], "status {at}");
        assert!(fault.flags.store && clean.flags.store, "status {at}");
    }
    let twin = Twin {
        fault: rebuilt[window - 1].receipts[1],
        clean: once[window - 1].receipts[1],
    };
    assert_eq!(twin, controls::replacement_issued());
    assert_eq!(
        fired_on_parts("replacement-issued", &rebuilt[..window - 1]),
        0
    );
    assert_eq!(fired_on_parts("replacement-issued", &rebuilt[..window]), 1);
    assert_eq!(fired_on_parts("replacement-issued", &rebuilt), 1);
    assert_eq!(fired_on_parts("replacement-issued", &once), 0);
}

#[test]
fn a_held_issued_receipt_counts_under_held_alone_and_keeps_replacement_issued_silent() {
    use crate::failover::report::alarm_tests::{fired_on_parts, window_of};
    let window = window_of("replacement-issued");
    let (mut cell, lost) = lost_zone();
    let layout = crate::failover::sim::layout();
    let issued = issued_with(&mut cell, &lost, layout);
    let held = Receipt {
        held: true,
        ..issued
    };
    let mut client = reconciler_client(cell.store());
    let read = client.read::<Receipt>(Key::Replacement(shard(1))).unwrap();
    client.replace(&read, held.clone()).unwrap();
    let mut parts = Vec::new();
    for _ in 0..window + 2 {
        cell.tick();
        parts.push(part_of(&mut cell));
    }
    assert_eq!(receipt(&cell, 1), Some(held));
    assert_eq!(fired_on_parts("replacement-issued", &parts), 0);
    assert_eq!(fired_on_parts("replacement-held", &parts), 1);
    for (at, part) in parts.iter().enumerate() {
        assert_eq!(part.receipts, [0, 0, 0, 1], "status {at}");
        assert!(part.flags.store, "status {at}");
    }
}

/// REPLACE's unit rule beside the row `replacement-created-past-window`, at `replacements_inflight_max = 1`. The
/// listing takes shard 1's loss back while its receipt stands created, and shard 2's volume then reads lost alone.
/// Each round is one tick of the loop: its survey gives the round's status and the plan the round actuates, so a
/// history holds every status from the create on and the loop counts one tick a round. A loop rebuilt inside the
/// loss stage's bound begins the stage's interval again at each start (FENCE-STAGE in `zone_loop::replace`), so no
/// run of it withdraws the attempt: attempt 1 stays created and unheld, each status under no hold counts it,
/// shard 1 keeps the plan's one `Replace` step and shard 2 gets no receipt. Shard 2 is the loss that waits for
/// the unit: behind the loss run's count of readings, its row of each survey under no hold reads `Replacing` at
/// `Open` with no blocker. A new loop's first statuses stand
/// under the warm-up hold and move the row's run neither way, so the row fires on the status under no hold that
/// fills its window and on none before. Each loop that started anew stands under warm-up on its first round; a
/// round under warm-up plans no step at all, and its status counts the receipt as a status under no hold does,
/// on each round that read its store, so the monitor and not the builder leaves it out of the run. Each such
/// loop holds a witness of that: one status under warm-up whose own survey read its store and shard 1's created
/// receipt, and that status carries the store flag and the count. The clean twin
/// is one run of the loop, which withdraws the attempt once
/// the stage has stood its bound (`ZoneLoop::withdraws`): as many statuses count the receipt as the bound holds
/// ticks, the first status that counts none is the one behind the round that withdraws the attempt, whose survey
/// read the receipt created at attempt 1 and whose actuation left it open at attempt 2, the receipt then reads
/// open at attempt 2, the survey behind the freed unit starts shard 2's receipt,
/// unheld, which stands behind every later round to the history's end under the request that shard 2's opening
/// record gives, its namespace, its shard and the next generation, and the row
/// stays silent. Shard 2's record is provisioned one generation above shard 1's, ahead of the fence and the
/// designation, so the request of one shard is none of the
/// other's. The row stays silent as well where the active volume reads no status value on the tick of the
/// bound, which breaks the run of healthy readings and moves the withdrawal back by the loss run's count. The
/// window stands above the stage's ticks, the loss run and one tick for the clock's two readings together. At the
/// default times the two counts read 90 and 92, which the case holds against the statuses it observed.
/// The row counts statuses and no receipts: the rebuilt history with each count of 1 read as 2, which two unheld
/// created receipts of one zone give, fires on the same status, the one that fills the window, and a rise to 3
/// behind the firing raises nothing more. The counts of 2 and 3 are numbers that the case writes over the loop's
/// statuses: at the bound of one replacement in flight this fixture gives a zone no second created receipt.
/// Behind the firing a further boot of the writer that opens with a
/// complete zero under the warm-up flag leaves the firing standing, so the window of unheld counts behind it
/// raises nothing; one that opens with the clean twin's own zero, unheld and with its store read, ends the firing,
/// and the row fires again on the status that fills the window anew and not one status short. That boot's ticks
/// begin at 1, or at the tick of a new loop's first status under no hold, as they do where the monitor accepted
/// none of the boot's statuses under warm-up. Each history ends
/// with no break of the fixture's plan, order and world checks (`Cell::clean`).
#[test]
fn a_loop_rebuilt_inside_the_loss_stage_s_bound_fires_replacement_created_past_window_and_one_run_withdraws_the_attempt()
 {
    use super::config::bounds;
    use super::observe::Fixture;
    use super::observe::unvalued;
    use super::slot_host::part_tick;
    use super::survey::with_room;
    use crate::failover::report::alarm_tests::controls::{self, Twin};
    use crate::failover::report::alarm_tests::{fired_on_boots, window_of};
    use crate::failover::report::status::{RECEIPTS, ReceiptCount, ZonePart};
    use crate::failover::zone_loop::evidence::loss_run;
    use crate::storage::store_tests::record;
    const ROW: &str = "replacement-created-past-window";
    let window = window_of(ROW);
    let created_at = at(RECEIPTS, ReceiptCount::Created);
    let evaluated =
        |part: &ZonePart| !(part.flags.warm_up || part.flags.zone_host || part.flags.operator);
    let history = |rebuilt: bool, breaks: bool| {
        let apart = |number: u32| {
            let opens = record().generation.get() + u64::from(number == 2);
            crate::net::ownership::ShardGeneration::new(opens).unwrap()
        };
        let fixture = with_room(Fixture::opening(4, 2, apart), 4, 2);
        let mut cell = Cell::over(fixture, 4, 2, true, bounds());
        cell.run_until(80, Cell::designated);
        cell.fixture.world.volume(volume(1), error());
        let config = cell.bounds.config();
        assert_eq!(config.replacements_inflight_max, 1);
        let stage = usize::try_from(cell.bounds.fence_us() / config.tick_us).unwrap();
        let needed = usize::try_from(loss_run(config.loss_ticks)).unwrap();
        let opening: ShardRecord = stored(cell.store(), Key::Shard(shard(2)));
        assert_ne!(
            opening.generation,
            cell.shard(1).generation,
            "the two shards open at distinct generations"
        );
        let expected = crate::failover::loss::Request {
            namespace: opening.namespace,
            shard: shard(2),
            generation: crate::net::ownership::ShardGeneration::new(opening.generation.get() + 1)
                .unwrap(),
        };
        let made = created(&mut cell);
        cell.fixture.world.volume(volume(2), error());
        let rounds = if rebuilt { 3 * window } else { window };
        let mut boots = vec![Vec::new()];
        let (mut freed, mut started, mut sides) = (None, None, None);
        let mut witnessed = vec![false];
        for round in 0..rounds {
            if rebuilt && round > 0 && round % (stage / 2) == 0 {
                cell.restart();
                boots.push(Vec::new());
                witnessed.push(false);
            }
            let read = match breaks && round + 1 == stage {
                true => unvalued(),
                false => in_use(),
            };
            cell.fixture.world.volume(volume(1), read);
            let tick = part_tick(&mut cell);
            let surveyed = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
            cell.actuate(&tick.survey);
            cell.after_actuate();
            if rebuilt {
                let steps = replaced_shards(tick.survey.plan());
                let waits = steps.is_empty() && !evaluated(&tick.part);
                assert!(steps == [1] || waits, "round {round}: {steps:?}");
                let warming = tick.part.flags.warm_up;
                let anew = round > 0 && round % (stage / 2) == 0;
                assert!(
                    !anew || warming,
                    "round {round}: a loop that started anew stands under warm-up"
                );
                assert!(
                    !warming || tick.survey.plan().steps.is_empty(),
                    "round {round}: {:?} under warm-up",
                    tick.survey.plan().steps
                );
                let observed = tick.survey.observation();
                let view = observed.zone.as_ref().ok();
                let first =
                    view.and_then(|view| view.shards.iter().find(|row| row.shard == shard(1)));
                let records = first.and_then(|row| row.records.as_ref().ok()?.as_ref());
                let counts = records
                    .and_then(|records| records.receipt.as_ref())
                    .is_some_and(|held| {
                        !held.held && held.phase == Phase::Created(made) && held.attempt == 1
                    });
                let read = observed.complete.store && counts;
                if read {
                    assert!(
                        tick.part.flags.store,
                        "round {round}: the status carries the survey's read of its store"
                    );
                }
                if tick.part.flags.store {
                    assert_eq!(tick.part.receipts[created_at], 1, "round {round}");
                }
                *witnessed.last_mut().unwrap() |= warming && read;
                assert_eq!(receipt(&cell, 2), None, "round {round}");
                if evaluated(&tick.part) && round + 1 >= needed {
                    let waiting = (ShardState::Replacing { phase: Phase::Open }, None);
                    assert_eq!(state_of(tick.survey.plan(), 2), waiting, "round {round}");
                }
            }
            let stands = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
            let withdrawn = stands.is_some_and(|(attempt, _)| attempt > 1);
            if withdrawn && freed.is_none() {
                sides = Some((surveyed, stands));
            }
            freed = freed.or(withdrawn.then_some(round));
            let second = receipt(&cell, 2);
            let request = second.as_ref().map(|held| held.request);
            assert!(
                request == Some(expected) || (started.is_none() && request.is_none()),
                "round {round}: shard 2's receipt stands from its start under the request of its record, and \
                 reads {request:?}"
            );
            started = started.or(second.map(|held| (round, held.held)));
            boots.last_mut().unwrap().push(tick.part);
        }
        let kept = receipt(&cell, 1).unwrap();
        let kept = (kept.attempt, kept.phase, kept.held, kept.released);
        cell.clean();
        assert!(
            !rebuilt || witnessed[1..].iter().all(|&seen| seen),
            "each loop that started anew holds a status under warm-up whose survey read the created receipt: \
             {witnessed:?}"
        );
        (boots, kept, (freed, started, sides), (made, stage, needed))
    };
    let first = |boots: &[Vec<ZonePart>], runs: usize| {
        let mut left = runs;
        let mut kept = Vec::new();
        for boot in boots {
            let taken = (boot.iter())
                .take_while(|part| {
                    let takes = left > 0;
                    left -= usize::from(takes && evaluated(part));
                    takes
                })
                .count();
            kept.push(boot[..taken].to_vec());
        }
        kept
    };
    let (boots, kept, second, (made, stage, needed)) = history(true, false);
    assert!(boots.len() > 3, "{}", boots.len());
    assert_eq!(kept, (1, Phase::Created(made), false, false));
    assert_eq!(second, (None, None, None));
    let rebuilt = boots.concat();
    let runs: Vec<&ZonePart> = rebuilt.iter().filter(|part| evaluated(part)).collect();
    assert!(window < runs.len() && runs.len() < rebuilt.len());
    for (at, part) in runs.iter().enumerate() {
        assert_eq!(part.receipts[created_at], 1, "status {at}");
        assert!(part.flags.store, "status {at}");
    }
    assert_eq!(fired_on_boots(ROW, &first(&boots, window - 1)), 0);
    assert_eq!(fired_on_boots(ROW, &first(&boots, window)), 1);
    assert_eq!(fired_on_boots(ROW, &boots), 1);
    let counting = |behind: u32| {
        let mut left = window;
        let mut counted = boots.clone();
        for part in counted.iter_mut().flatten() {
            let fills = left > 0;
            left -= usize::from(fills && evaluated(part));
            part.receipts[created_at] *= if fills { 2 } else { behind };
        }
        counted
    };
    assert_eq!(fired_on_boots(ROW, &first(&counting(2), window - 1)), 0);
    assert_eq!(fired_on_boots(ROW, &first(&counting(2), window)), 1);
    assert_eq!(fired_on_boots(ROW, &counting(3)), 1);
    let behind_the_firing = |opens: &ZonePart, counts: usize, from: u64| {
        let unheld = runs[..counts].iter().map(|&part| part.clone());
        let mut boot: Vec<ZonePart> = std::iter::once(opens.clone()).chain(unheld).collect();
        (from..)
            .zip(&mut boot)
            .for_each(|(tick, part)| part.tick = tick);
        fired_on_boots(ROW, &[first(&boots, window), vec![boot]].concat())
    };
    let past = boots[1].iter().find(|part| evaluated(part)).unwrap().tick;
    assert!(
        past > 1,
        "a new boot's first status under no hold stands behind its warm-up: {past}"
    );

    for (breaks, late) in [(false, 0), (true, needed)] {
        let (once, kept, second, (made, _, _)) = history(false, breaks);
        let once = once.concat();
        assert!(once.iter().all(evaluated), "{breaks}");
        assert_eq!(fired_on_boots(ROW, std::slice::from_ref(&once)), 0);
        let stood = (once.iter())
            .take_while(|part| part.receipts[created_at] == 1)
            .count();
        assert_eq!(stood, stage + late, "{breaks}");
        assert_eq!(
            (breaks, stood),
            if breaks { (true, 92) } else { (false, 90) },
            "the default pair of the runbook's section, 90 statuses and 92"
        );
        let twin = Twin {
            fault: runs[window - 1].receipts[created_at],
            clean: once[stood].receipts[created_at],
        };
        assert_eq!(twin, controls::replacement_created_past_window());
        let zero = &once[stood];
        assert!(
            zero.flags.store,
            "{breaks}: the zero behind the withdrawal read its store"
        );
        let mut warm = zero.clone();
        warm.flags.warm_up = true;
        assert_eq!(behind_the_firing(&warm, window, 1), 1, "{breaks}");
        for from in [1, past] {
            assert_eq!(
                behind_the_firing(zero, window - 1, from),
                1,
                "{breaks} {from}"
            );
            assert_eq!(behind_the_firing(zero, window, from), 2, "{breaks} {from}");
        }
        assert_eq!(kept, (2, Phase::Open, false, false), "{breaks}");
        let (freed, started, sides) = second;
        let freed = freed.expect("the run withdraws the attempt");
        assert_eq!(
            stood,
            freed + 1,
            "{breaks}: the first status that counts none is the one behind the round that withdraws the attempt"
        );
        assert_eq!(
            sides,
            Some((Some((1, Phase::Created(made))), Some((2, Phase::Open)))),
            "{breaks}: shard 1's receipt reads created at attempt 1 at that round's survey and open at attempt 2 \
             behind its actuation"
        );
        assert_eq!(
            started,
            Some((freed + 1, false)),
            "{breaks}: the survey behind the freed unit starts shard 2's receipt, unheld"
        );
    }
    assert!(stage + needed + 1 < window, "{stage} + {needed} + 1");
}

/// The confirming read's raise write leaves the receipt unchanged. The next settling read commits the raise. The
/// provider then admits the layout, and attempt 2's create follows that read by `create_backoff_us`, the wait
/// after one failure.
#[test]
fn a_raise_whose_write_fails_counts_once_for_the_next_attempt_s_backoff() {
    let tick_us = 10 * S;
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let issued = issued_with(&mut cell, &lost, held);
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let waits = (Verdict::Wait(Reason::Settling), Ok(None));
    assert_eq!(next_settling_read(&mut cell), waits);
    fail_next_write_to(&cell, Key::Replacement(shard(1)), None);
    let (unknown, answer) = next_settling_read(&mut cell);
    assert_eq!(
        (unknown, answer),
        (Verdict::Wait(Reason::Unknown), Ok(None))
    );
    assert!(cell.hook.borrow().is_none(), "the raise write ran");
    cell.faults.borrow_mut().at = None;
    assert_eq!(receipt(&cell, 1), Some(issued.clone()));
    assert_eq!(next_settling_read(&mut cell), waits);
    let raised_us = cell.now_us;
    let reopened = Receipt {
        attempt: 2,
        phase: Phase::Open,
        ..issued
    };
    assert_eq!(receipt(&cell, 1), Some(reopened));
    cell.fixture.world.provider.volume_units = None;
    let mut created_us = None;
    for _ in 0..80 {
        let (_, outcomes) = cell.tick();
        if effects(&outcomes)
            .iter()
            .any(|effect| matches!(effect, Replaced::Created(_)))
        {
            created_us = Some(cell.now_us);
            break;
        }
    }
    let config = cell.bounds.config();
    let wait = crate::failover::zone_loop::actuate::backoff_us(
        config.create_backoff_us,
        config.create_backoff_max_us,
        0,
    );
    let gap = created_us.expect("attempt 2 sends its create") - raised_us;
    assert!((wait..wait + tick_us).contains(&gap), "{gap}");
    assert_eq!(settling_reads(&cell), 3);
}

#[test]
fn a_refused_layout_stops_a_recorded_and_an_attached_replacement_ahead_of_the_request_and_the_naming()
 {
    for requested in [false, true] {
        let (mut cell, lost) = lost_zone();
        cell.fixture.waiting = true;
        let replacement = match requested {
            true => attached(&mut cell),
            false => recorded(&mut cell),
        };
        let held = crate::failover::sim::layout();
        (cell.fixture.world).shape(replacement, held.units + 1, Some(held));
        let clause = crate::failover::records::LayoutRefusal::TooWide {
            units: held.units,
            max: held.units - 1,
        };
        let refused = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
        let attaches = cell.attach_calls().len();
        let mut alarmed = 0;
        for _ in 0..10 {
            let (_, outcomes) = cell.tick();
            alarmed += usize::from(replace_verdict(&outcomes) == Some(refused));
            let quiet = outcomes.iter().all(|outcome| outcome.replaced.is_none());
            assert!(quiet, "requested {requested}");
        }
        assert!(alarmed > 3, "requested {requested}: {alarmed}");
        assert_eq!(cell.attach_calls().len(), attaches, "requested {requested}");
        let now = cell.shard(1);
        assert_eq!((now.generation, now.spare), (lost.generation, None));
        assert!(record_of(&cell, replacement).state < VolumeState::Retired);
        if !requested {
            continue;
        }
        let survey = cell.survey();
        let foreign = crate::failover::attachments::InstanceId::new("i-0000beef").unwrap();
        cell.fixture.world.attach(replacement, foreign);
        let outcomes = cell.actuate(&survey);
        let rejected = |outcome: &Outcome| outcome.replaced == Some(Replaced::Rejected);
        assert!(outcomes.iter().any(rejected), "requested {requested}");
        assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
        assert_eq!(cell.shard(1).generation, lost.generation);
    }
}

#[test]
fn a_refused_layout_alarms_while_the_replacement_s_attachment_listing_fails() {
    let (mut cell, lost) = lost_zone();
    let replacement = named(&mut cell);
    let held = crate::failover::sim::layout();
    (cell.fixture.world).shape(replacement, held.units + 1, Some(held));
    cell.fixture.world.faults.attachments = true;
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: held.units,
        max: held.units - 1,
    };
    let refused = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    let mut alarmed = 0;
    for _ in 0..10 {
        let (_, outcomes) = cell.tick();
        alarmed += usize::from(replace_verdict(&outcomes) == Some(refused));
    }
    assert!(alarmed > 3, "{alarmed}");
    let now = cell.shard(1);
    assert_eq!(now.generation, lost.generation);
    assert_eq!(now.spare.map(|(spare, _)| spare), Some(replacement));
    assert!(record_of(&cell, replacement).state < VolumeState::Retired);
}

#[test]
fn a_named_spare_of_a_refused_layout_is_not_flipped_and_is_retired_on_a_foreign_attachment() {
    let (mut cell, lost) = lost_zone();
    let replacement = named(&mut cell);
    let held = crate::failover::sim::layout();
    (cell.fixture.world).shape(replacement, held.units + 1, Some(held));
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: held.units,
        max: held.units - 1,
    };
    let refused = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    let mut alarmed = 0;
    for _ in 0..10 {
        let (_, outcomes) = cell.tick();
        alarmed += usize::from(replace_verdict(&outcomes) == Some(refused));
    }
    assert!(alarmed > 3, "{alarmed}");
    let now = cell.shard(1);
    assert_eq!(now.generation, lost.generation);
    assert_eq!(now.spare.map(|(spare, _)| spare), Some(replacement));
    assert!(record_of(&cell, replacement).state < VolumeState::Retired);
    let foreign = crate::failover::attachments::InstanceId::new("i-0000beef").unwrap();
    cell.fixture.world.attach(replacement, foreign);
    for _ in 0..20 {
        cell.tick();
    }
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    assert_eq!(cell.shard(1).spare, None);
    assert_eq!(cell.shard(1).generation, lost.generation);
    assert_eq!(flip_breach(&cell, &lost), None);
}

/// LAYOUT-LISTED under a provider whose present capacity refuses the receipt's layout for a new create: the
/// created replacement lists with the capacity and the layout tag its own create gave it, which hold the layout,
/// so the loop records and requests its attach, names it and flips to it once, with no `Layout` alarm.
#[test]
fn a_replacement_listed_with_enough_capacity_is_attached_and_flipped_under_a_changed_spec() {
    let (mut cell, lost) = lost_zone();
    let replacement = created(&mut cell);
    let held = crate::failover::sim::layout();
    let provider = &mut cell.fixture.world.provider;
    provider.volume_units = Some(held.units + 1);
    assert!(provider.admits(&held).is_err(), "the present spec refuses");
    let listed = |cell: &Cell| {
        let mut rows = cell.fixture.world.volumes.iter();
        let row = rows.find(|row| row.volume == replacement).unwrap();
        (row.units, row.layout)
    };
    assert_eq!(listed(&cell), (UNITS, Some(held)));
    let mut verdicts = Vec::new();
    for _ in 0..FLIP_TICKS {
        let (_, outcomes) = cell.tick();
        verdicts.extend(replace_verdict(&outcomes));
        if flipped(&cell, &lost) {
            break;
        }
    }
    let refused = |verdict: &Verdict| {
        matches!(
            verdict,
            Verdict::Alarm(Reason::Step(ReconcileError::Layout(_)))
        )
    };
    assert!(!verdicts.iter().any(refused), "{verdicts:?}");
    let requested = cell.attach_calls();
    assert!(requested.iter().any(|(volume, _)| *volume == replacement));
    assert_eq!(replaced_once(&cell, &lost, false), Ok(()));
    assert_eq!(cell.shard(1).active, replacement);
    assert_eq!(calls(&cell), 1, "the one create that made the volume");
}

/// LAYOUT-LISTED's three refusals of a created replacement that holds no attach event: a listed capacity that
/// leaves the layout fewer than two payload units, a row with no layout tag and a row whose tag states another
/// layout. Each raises its `Layout` alarm on the ticks it stands, with no attach record, attach request, naming
/// or flip, and the same loop flips once to the replacement after its row lists a capacity and a tag that hold
/// the layout.
#[test]
fn a_replacement_listed_too_small_or_under_another_layout_tag_is_refused_with_its_alarm() {
    use crate::failover::records::LayoutRefusal;
    let held = crate::failover::sim::layout();
    let other = Layout {
        entries: held.entries + 1,
        ..held
    };
    let floor = held.units + crate::storage::PAYLOAD_UNIT_MIN;
    let too_wide = LayoutRefusal::TooWide {
        units: held.units,
        max: held.units - 1,
    };
    let cases = [
        (floor - 1, Some(held), too_wide),
        (UNITS, None, LayoutRefusal::Tag { listed: None }),
        (
            UNITS,
            Some(other),
            LayoutRefusal::Tag {
                listed: Some(other),
            },
        ),
    ];
    for (units, tag, clause) in cases {
        let (mut cell, lost) = lost_zone();
        cell.fixture.waiting = true;
        let replacement = created(&mut cell);
        cell.fixture.world.shape(replacement, units, tag);
        let refused = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
        let attaches = cell.attach_calls().len();
        let mut alarmed = 0;
        for _ in 0..10 {
            let (_, outcomes) = cell.tick();
            alarmed += usize::from(replace_verdict(&outcomes) == Some(refused));
            let quiet = outcomes.iter().all(|outcome| outcome.replaced.is_none());
            assert!(quiet, "{clause:?}");
        }
        assert!(alarmed > 3, "{clause:?}: {alarmed}");
        assert_eq!(cell.attach_calls().len(), attaches, "{clause:?}");
        let record = record_of(&cell, replacement);
        assert!(record.events.is_empty(), "{clause:?}: {:?}", record.events);
        let now = cell.shard(1);
        assert_eq!((now.generation, now.spare), (lost.generation, None));
        cell.fixture.world.shape(replacement, floor, Some(held));
        cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
        assert_eq!(replaced_once(&cell, &lost, false), Ok(()), "{clause:?}");
    }
}

/// REPLACE at `replacements_inflight_max = 1`: shard 1's created receipt, whose replacement lists too small for
/// its layout, raises its `Layout` alarm on each tick with no attach of that volume, holds no in-flight unit and
/// gets no host from the plan, and shard 2's replacement starts, creates its volume and flips.
#[test]
fn a_created_receipt_its_listing_refuses_leaves_the_zone_s_one_unit_to_the_next_shard() {
    let mut cell = Cell::new(4, 2);
    cell.run_until(80, Cell::designated);
    assert_eq!(cell.bounds.config().replacements_inflight_max, 1);
    let before = [cell.shard(1), cell.shard(2)];
    let held = crate::failover::sim::layout();
    open_with(&mut cell, &before[0], held, true);
    cell.fixture.world.volume(before[0].active, error());
    let stopped = created(&mut cell);
    (cell.fixture.world).shape(stopped, held.units + 1, Some(held));
    let kept = receipt(&cell, 1).unwrap();
    assert_eq!(kept.phase, Phase::Created(stopped));
    cell.fixture.world.volume(before[1].active, error());
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: held.units,
        max: held.units - 1,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    let mut alarmed = 0;
    for _ in 0..300 {
        if let Some(latched) = receipt(&cell, 2).filter(|latched| latched.held) {
            let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), latched.request);
            assert!(released.unwrap().value().released);
        }
        let (_, outcomes) = cell.tick();
        for outcome in outcomes.iter().filter(|o| o.step.shard() == shard(1)) {
            let Step::Replace { host, .. } = outcome.step else {
                continue;
            };
            assert_eq!(host, None, "the stopped receipt reserves no host");
            alarmed += usize::from(outcome.verdict == alarm);
        }
        if cell.shard(2).generation > before[1].generation {
            break;
        }
    }
    let second = receipt(&cell, 2).expect("shard 2's receipt");
    let now = cell.shard(2);
    assert_eq!(now.generation.get(), before[1].generation.get() + 1);
    assert_eq!(second.phase, Phase::Created(now.active));
    assert!(alarmed > 3, "{alarmed} alarms of shard 1");
    assert_eq!(receipt(&cell, 1), Some(kept));
    let record = record_of(&cell, stopped);
    assert!(record.events.is_empty(), "{:?}", record.events);
    let requested = cell.attach_calls();
    assert!(requested.iter().all(|(volume, _)| *volume != stopped));
    let first = cell.shard(1);
    assert_eq!(
        (first.generation, first.active, first.spare),
        (before[0].generation, before[0].active, before[0].spare)
    );
}

/// ONE-ATTEMPT beside LAYOUT-LISTED at `writes_per_tick = 1` and `calls_per_tick = 1`: on the tick whose one
/// write and one call shard 1's create takes, shard 2's created receipt, whose replacement lists too small,
/// still raises its `Layout` alarm.
#[test]
fn a_refused_listing_raises_its_alarm_on_a_tick_whose_budgets_are_spent() {
    let mut config = super::config::config_of(8);
    config.writes_per_tick = 1;
    config.replacements_inflight_max = 2;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap().with_calls(1));
    cell.run_until(400, Cell::designated);
    assert!(cell.designated());
    let before = [cell.shard(1), cell.shard(2)];
    let held = crate::failover::sim::layout();
    open_with(&mut cell, &before[1], held, true);
    cell.fixture.world.volume(before[1].active, error());
    let made = |cell: &Cell| receipt(cell, 2).and_then(|held| held.phase.volume());
    cell.run_until(400, |cell| made(cell).is_some());
    let stopped = made(&cell).expect("shard 2's create");
    (cell.fixture.world).shape(stopped, held.units + 1, Some(held));
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: held.units,
        max: held.units - 1,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    open_with(&mut cell, &before[0], held, true);
    cell.fixture.world.volume(before[0].active, error());
    let mut beside_a_create = None;
    for _ in 0..400 {
        let (_, outcomes) = cell.tick();
        let of = |number: u32| {
            let replace = |outcome: &&Outcome| {
                outcome.step.shard() == shard(number)
                    && matches!(outcome.step, Step::Replace { .. })
            };
            outcomes.iter().find(replace).copied()
        };
        let created =
            of(1).is_some_and(|first| matches!(first.replaced, Some(Replaced::Created(_))));
        if created {
            beside_a_create = of(2).map(|second| second.verdict);
            break;
        }
    }
    assert_eq!(beside_a_create, Some(alarm));
    assert!(record_of(&cell, stopped).events.is_empty());
}

/// For a created receipt, the replace step checks the listed layout even when the replacement reports
/// `VolumeStatus::InsufficientData`.
#[test]
fn a_refused_listing_alarms_on_each_tick_its_replacement_reads_no_status_value() {
    let (mut cell, lost) = lost_zone();
    let replacement = created(&mut cell);
    let held = crate::failover::sim::layout();
    let unvalued = condition(ListedVolumeState::Available, VolumeStatus::InsufficientData);
    cell.fixture.world.volume(replacement, unvalued);
    for _ in 0..3 {
        let (_, outcomes) = cell.tick();
        let waits = Some(Verdict::Wait(Reason::Unhealthy));
        assert_eq!(replace_verdict(&outcomes), waits);
    }
    (cell.fixture.world).shape(replacement, held.units + 1, Some(held));
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: held.units,
        max: held.units - 1,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    for tick in 0..10 {
        let (_, outcomes) = cell.tick();
        assert_eq!(replace_verdict(&outcomes), Some(alarm), "tick {tick}");
        let quiet = outcomes.iter().all(|outcome| outcome.replaced.is_none());
        assert!(quiet, "tick {tick}");
    }
    assert!(record_of(&cell, replacement).events.is_empty());
    assert!(
        cell.attach_calls()
            .iter()
            .all(|(volume, _)| *volume != replacement)
    );
    let now = cell.shard(1);
    assert_eq!((now.generation, now.spare), (lost.generation, None));
}

/// SETTLE-AFTER-REFUSAL beside another issued receipt: two shards hold released, issued receipts of a layout the
/// provider refuses, and the volume each token made lists with no status value and has no record. Each shard's
/// view then reads incomplete, since the other shard's issued create may have made a volume with no record, and
/// each receipt's settling read runs on such a view: both receipts record their volumes, with one read each and
/// no create.
#[test]
fn two_issued_receipts_of_a_refused_layout_each_settle_beside_the_other_s_unrecorded_volume() {
    let mut cell = Cell::new(4, 2);
    cell.run_until(80, Cell::designated);
    let before = [cell.shard(1), cell.shard(2)];
    let held = crate::failover::sim::layout();
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    let unvalued = condition(ListedVolumeState::Available, VolumeStatus::InsufficientData);
    let mut issued = Vec::new();
    for (at, record) in before.iter().enumerate() {
        let receipt = issued_at(&mut cell, record, wide, true);
        let made = VolumeId::new(&format!("vol-0c{at}")).unwrap();
        let world = &mut cell.fixture.world;
        world.provider.created.push((receipt.token(), made));
        world.volume(made, unvalued);
        world.shape(made, held.units + 2, Some(wide));
        world.volume(record.active, error());
        issued.push((receipt, made));
    }
    let mut unconfirmed = 0;
    for _ in 0..120 {
        let (survey, outcomes) = cell.tick();
        let view = survey.observation().zone.as_ref().unwrap();
        for outcome in &outcomes {
            let Some(Replaced::Settled(answer)) = outcome.replaced else {
                continue;
            };
            assert_eq!(outcome.verdict, Verdict::Advance, "{answer:?}");
            let judged = records(view, outcome.step.shard()).unwrap().judgement;
            unconfirmed += usize::from(!judged.complete);
        }
        let created =
            |number| receipt(&cell, number).is_some_and(|held| held.phase.volume().is_some());
        if created(1) && created(2) {
            break;
        }
    }
    for (number, (receipt_issued, made)) in (1..).zip(&issued) {
        let created = Receipt {
            phase: Phase::Created(*made),
            ..receipt_issued.clone()
        };
        assert_eq!(receipt(&cell, number), Some(created), "shard {number}");
        let record = record_of(&cell, *made);
        assert_eq!((record.shard, record.layout), (Some(shard(number)), wide));
    }
    assert_eq!(
        unconfirmed, 2,
        "each settling read ran on an incomplete view"
    );
    let provider = &cell.fixture.world.provider;
    assert_eq!((provider.calls, provider.reads), (0, 2));
    for (now, held) in [cell.shard(1), cell.shard(2)].iter().zip(&before) {
        assert_eq!((now.generation, now.active), (held.generation, held.active));
    }
}

/// LOSS-NEEDS-EVIDENCE for a step admitted for its settling read alone: shard 1's issued receipt stands over an
/// active volume that reads in use again, so no survey admits its loss, and the provider refuses the layout to the
/// kept-call read (`ZoneLoop::calls`) and to the replace step and then admits it to the create step. The create step's create reaches no provider: the step
/// waits `Unknown`, the provider counts zero creates and zero settling reads, and the receipt stays issued.
#[test]
fn a_step_admitted_for_its_settling_read_sends_no_create_without_the_loss() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let issued = issued_with(&mut cell, &lost, held);
    cell.fixture.world.volume(lost.active, in_use());
    let mut waited = 0;
    for _ in 0..20 {
        cell.fixture.world.provider.refuse_next.set(2);
        let (_, outcomes) = cell.tick();
        let verdict = replace_verdict(&outcomes);
        waited += usize::from(verdict == Some(Verdict::Wait(Reason::Unknown)));
        assert!(outcomes.iter().all(|outcome| outcome.replaced.is_none()));
        cell.fixture.world.provider.refuse_next.set(0);
    }
    assert!(waited > 3, "{waited}");
    let provider = &cell.fixture.world.provider;
    assert_eq!((provider.calls, provider.reads), (0, 0));
    assert!(made(&cell).is_empty());
    assert_eq!(receipt(&cell, 1), Some(issued));
}

/// CORRELATED-HOLD for a step admitted for its settling read alone: shard 1's unreleased issued receipt of a
/// layout the provider refuses stands over an active volume that reads in use again, beside shard 2's volume in
/// `warning`. The step passes the create step zero peers, so the receipt takes its one settling read, records the
/// token's volume and reads held on no tick.
#[test]
fn a_settling_read_over_a_recovered_volume_latches_no_hold_beside_an_impaired_peer() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    let issued = issued_with(&mut cell, &lost, wide);
    assert!(!issued.released);
    let tagged = VolumeId::new("vol-0c0").unwrap();
    let world = &mut cell.fixture.world;
    world.provider.created.push((issued.token(), tagged));
    world.volume(lost.active, in_use());
    world.volume(lost.other.active, warning());
    for _ in 0..40 {
        let (survey, _) = cell.tick();
        let view = survey.observation().zone.as_ref().unwrap();
        let judged = records(view, shard(1)).unwrap().judgement;
        assert_eq!(judged.others, 1, "the peer reads impaired");
        let now = receipt(&cell, 1).unwrap();
        assert!(!now.held, "{now:?}");
        if now.phase != Phase::Issued {
            break;
        }
    }
    let created = Receipt {
        phase: Phase::Created(tagged),
        ..issued
    };
    assert_eq!(receipt(&cell, 1), Some(created.clone()));
    let provider = &cell.fixture.world.provider;
    assert_eq!((provider.calls, provider.reads), (0, 1));
    let world = &mut cell.fixture.world;
    world.volume(
        tagged,
        condition(ListedVolumeState::Available, VolumeStatus::Ok),
    );
    world.shape(tagged, UNITS, Some(wide));
    for _ in 0..3 {
        let (_, outcomes) = cell.tick();
        let waits = Some(Verdict::Wait(Reason::Unconfirmed));
        assert_eq!(replace_verdict(&outcomes), waits);
    }
    cell.fixture.world.shape(tagged, UNITS, None);
    let clause = crate::failover::records::LayoutRefusal::Tag { listed: None };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    for tick in 0..5 {
        let (_, outcomes) = cell.tick();
        assert_eq!(replace_verdict(&outcomes), Some(alarm), "tick {tick}");
    }
    assert_eq!(receipt(&cell, 1), Some(created));
    assert!(record_of(&cell, tagged).events.is_empty());
}

/// On a survey that admits the loss the replace step asks the provider nothing: the one refusal the provider
/// holds reaches the create step, which takes it for an issued receipt's settling read, so the provider counts
/// one settling read and zero creates.
#[test]
fn an_admitted_step_leaves_the_provider_s_refusal_to_the_create_step() {
    let (mut cell, lost) = lost_zone();
    let held = crate::failover::sim::layout();
    let issued = issued_with(&mut cell, &lost, held);
    let needed = crate::failover::zone_loop::evidence::loss_run(cell.bounds.config().loss_ticks);
    let mut admitted = false;
    for _ in 0..40 {
        let survey = cell.survey();
        let view = survey.observation().zone.as_ref().unwrap();
        let judged = records(view, shard(1)).unwrap().judgement;
        admitted = crate::failover::zone_loop::plan::complete_loss(&judged, needed);
        cell.fixture
            .world
            .provider
            .refuse_next
            .set(usize::from(admitted));
        cell.actuate(&survey);
        cell.after_actuate();
        if admitted {
            break;
        }
    }
    assert!(admitted, "a survey admits the loss");
    let provider = &cell.fixture.world.provider;
    assert_eq!((provider.calls, provider.reads), (0, 1));
    assert_eq!(provider.refuse_next.get(), 0);
    assert_eq!(receipt(&cell, 1), Some(issued));
}

/// CALL-ROTATION for issued receipts at `calls_per_tick = 2` with a settle time of one tick: three released
/// issued receipts of a refused layout are due on every tick, and the tokens of shards 1 and 2 list two volumes
/// each, so their reads end `Ambiguous` for good. The first tick's two calls go to shards 1 and 2 and shard 3
/// waits `Budget`; on a later tick shard 3, not yet called for, runs ahead of them and records its volume.
#[test]
fn an_issued_token_behind_two_ambiguous_ones_takes_its_turn_at_two_calls_a_tick() {
    let mut config = super::config::config_of(8);
    config.create_settle_us = config.tick_us;
    let mut cell = Cell::with(6, 3, true, config.validate().unwrap().with_calls(2));
    cell.run_until(400, Cell::designated);
    assert!(cell.designated());
    let before = [cell.shard(1), cell.shard(2), cell.shard(3)];
    let held = crate::failover::sim::layout();
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    let unvalued = condition(ListedVolumeState::Available, VolumeStatus::InsufficientData);
    let mut last = None;
    for (at, record) in before.iter().enumerate() {
        let issued = issued_at(&mut cell, record, wide, true);
        let copies = if at < 2 { 2 } else { 1 };
        for copy in 0..copies {
            let made = VolumeId::new(&format!("vol-0c{at}{copy}")).unwrap();
            let world = &mut cell.fixture.world;
            world.provider.created.push((issued.token(), made));
            world.volume(made, unvalued);
            world.shape(made, held.units + 2, Some(wide));
            last = Some((issued.clone(), made));
        }
        cell.fixture.world.volume(record.active, error());
    }
    let (third, made) = last.unwrap();
    let ambiguous = Err(SettleError::Ambiguous);
    let mut reads = [0_usize; 3];
    let mut waited = 0;
    for _ in 0..40 {
        let (_, outcomes) = cell.tick();
        let mut settled = Vec::new();
        for outcome in &outcomes {
            let number = outcome.step.shard().get();
            match outcome.replaced {
                Some(Replaced::Settled(answer)) => settled.push((number, answer)),
                _ if number == 3 && outcome.verdict == Verdict::Wait(Reason::Budget) => waited += 1,
                _ => {}
            }
        }
        assert!(settled.len() <= 2, "{settled:?}");
        for (number, answer) in settled {
            reads[number as usize - 1] += 1;
            assert_eq!(answer == ambiguous, number < 3, "shard {number}");
        }
        if receipt(&cell, 3).is_some_and(|held| held.phase != Phase::Issued) {
            break;
        }
    }
    let created = Receipt {
        phase: Phase::Created(made),
        ..third
    };
    assert_eq!(receipt(&cell, 3), Some(created));
    assert!(waited > 0, "shard 3 waited behind the two earlier tokens");
    assert_eq!(reads[2], 1);
    assert!(reads[0] > 0 && reads[1] > 0, "{reads:?}");
    for number in [1, 2] {
        assert_eq!(receipt(&cell, number).unwrap().phase, Phase::Issued);
    }
}

fn between_two_issued_tokens(unanswered: bool) -> ([usize; 3], usize) {
    let mut config = super::config::config_of(8);
    config.create_settle_us = 2 * config.tick_us;
    if unanswered {
        config.attach_settle_us = config.tick_us;
    }
    let mut cell = Cell::with(6, 3, true, config.validate().unwrap().with_calls(1));
    cell.run_until(400, Cell::designated);
    assert!(cell.designated());
    let before = [cell.shard(1), cell.shard(2), cell.shard(3)];
    let held = crate::failover::sim::layout();
    open_with(&mut cell, &before[1], held, true);
    cell.fixture.world.volume(before[1].active, error());
    let recorded = |outcome: &Outcome| outcome.replaced == Some(Replaced::Recorded);
    cell.run_until(40, |cell| {
        let made = receipt(cell, 2).and_then(|held| held.phase.volume());
        made.is_some_and(|made| !record_of(cell, made).events.is_empty())
    });
    let replacement = receipt(&cell, 2).and_then(|held| held.phase.volume());
    let replacement = replacement.expect("shard 2's created volume");
    assert_eq!(record_of(&cell, replacement).events.len(), 1);
    assert_eq!(attach_requests(&cell, replacement), 0);
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    cell.fixture.world.provider.refuses = Some(SettleError::Ambiguous);
    for record in [&before[0], &before[2]] {
        issued_at(&mut cell, record, wide, true);
        cell.fixture.world.volume(record.active, error());
    }
    if unanswered {
        let unknown = AttachFault::Unknown { attached: false };
        cell.fixture.world.faults.attach.extend([unknown; 12]);
    }
    let mut reads = [0_usize; 3];
    let mut requested = 0;
    for _ in 0..12 {
        let (_, outcomes) = cell.tick();
        assert!(!outcomes.iter().any(recorded));
        for outcome in &outcomes {
            let number = outcome.step.shard().get() as usize;
            match outcome.replaced {
                Some(Replaced::Settled(answer)) => {
                    assert_eq!(answer, Err(SettleError::Ambiguous), "shard {number}");
                    reads[number - 1] += 1;
                }
                Some(Replaced::Requested(_)) => requested += 1,
                _ => {}
            }
        }
    }
    assert_eq!(attach_requests(&cell, replacement), requested);
    assert_eq!(reads[1], 0);
    (reads, requested)
}

/// CALL-ROTATION: With `calls_per_tick = 1` and `create_settle_us = 2 * tick_us`, shard 2's created replacement
/// sends one attach request in 12 ticks while shards 1 and 3 each receive `Err(SettleError::Ambiguous)` on at
/// least two settling reads.
#[test]
fn a_created_replacement_between_two_issued_tokens_takes_its_turn_at_one_call_a_tick() {
    let (reads, requested) = between_two_issued_tokens(false);
    assert_eq!(requested, 1, "{reads:?}");
    assert!(reads[0] > 1 && reads[2] > 1, "{reads:?}");
    assert!(reads[0].abs_diff(reads[2]) <= 1, "{reads:?}");
}

#[test]
fn a_created_replacement_whose_attach_is_due_on_each_tick_takes_one_call_in_three() {
    let (reads, requested) = between_two_issued_tokens(true);
    assert!(requested >= 3, "{requested} requests, reads {reads:?}");
    assert!(reads[0] >= 3 && reads[2] >= 3, "{reads:?}");
}

/// CREATE-AFTER-ISSUE at `calls_per_tick = 1`: shard 1's receipt read fails inside the actuation, ahead of the
/// provider, and shard 2's issued token takes its settling read on the same tick.
#[test]
fn a_step_that_fails_ahead_of_the_provider_leaves_its_call_to_a_later_token() {
    let config = super::config::config_of(8);
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap().with_calls(1));
    cell.run_until(400, Cell::designated);
    assert!(cell.designated());
    let before = [cell.shard(1), cell.shard(2)];
    let held = crate::failover::sim::layout();
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    let mut second = None;
    for record in &before {
        second = Some(issued_at(&mut cell, record, wide, true));
        cell.fixture.world.volume(record.active, error());
    }
    let second = second.unwrap();
    let made = VolumeId::new("vol-0c9").unwrap();
    let world = &mut cell.fixture.world;
    world.provider.created.push((second.token(), made));
    let survey = cell.survey();
    cell.faults.borrow_mut().unread = Some(Key::Replacement(shard(1)));
    let outcomes = cell.actuate(&survey);
    cell.faults.borrow_mut().unread = None;
    let of = |number: u32| {
        let replace = |outcome: &&Outcome| {
            outcome.step.shard() == shard(number) && matches!(outcome.step, Step::Replace { .. })
        };
        outcomes.iter().find(replace).copied().unwrap()
    };
    assert_eq!(of(1).verdict, Verdict::Wait(Reason::Store));
    assert_eq!(of(1).replaced, None);
    assert_eq!(of(2).replaced, Some(Replaced::Settled(Ok(Some(made)))));
    let provider = &cell.fixture.world.provider;
    assert_eq!((provider.calls, provider.reads), (0, 1));
    assert_eq!(receipt(&cell, 2).unwrap().phase, Phase::Created(made));
    assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Issued);
}

/// WRITE-YIELD: With `writes_per_tick = 1`, the fixture arms a retirement-write failure for shard 1's rejected
/// replacement on every tick while its row's capacity alternates between refused and admitted. Shard 2's
/// generation increases by one within twelve ticks.
#[test]
fn a_failing_rejection_yields_its_write_while_its_listing_verdict_alternates() {
    let mut config = super::config::config_of(8);
    config.writes_per_tick = 1;
    config.replacements_inflight_max = 2;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap());
    cell.run_until(400, Cell::designated);
    assert!(cell.designated());
    let before = [cell.shard(1), cell.shard(2)];
    let held = crate::failover::sim::layout();
    open_with(&mut cell, &before[0], held, true);
    cell.fixture.world.volume(before[0].active, error());
    let replacement = attached(&mut cell);
    let foreign = crate::failover::attachments::InstanceId::new("i-0000beef").unwrap();
    cell.fixture.world.attach(replacement, foreign);
    open_with(&mut cell, &before[1], held, true);
    cell.fixture.world.volume(before[1].active, error());
    let mut advanced = 0;
    for tick in 0..12 + FENCE_TICKS {
        if cell.shard(2).generation > before[1].generation {
            break;
        }
        let units = if tick % 2 == 0 { UNITS } else { held.units + 1 };
        cell.fixture.world.shape(replacement, units, Some(held));
        fail_next_write_to(&cell, Key::Volume(replacement), None);
        let (_, outcomes) = cell.tick();
        let second = |outcome: &&Outcome| {
            outcome.step.shard() == shard(2) && matches!(outcome.step, Step::Replace { .. })
        };
        let second = outcomes.iter().find(second);
        advanced += usize::from(second.is_some_and(|step| step.verdict == Verdict::Advance));
    }
    assert!(advanced >= 5, "{advanced} advances of shard 2");
    assert_eq!(
        cell.shard(2).generation.get(),
        before[1].generation.get() + 1
    );
    assert!(record_of(&cell, replacement).state < VolumeState::Retired);
    assert_eq!(cell.shard(1).generation, before[0].generation);
}

/// REPLACE and the deploy phase: a created replacement that holds its attach event names its host on the plan's
/// step, which the deploy phase reads as a designation; once its row of the listing refuses its layout the step
/// names no host and the plan designates nothing, while the step still raises the `Layout` alarm.
#[test]
fn a_refused_replacement_with_an_attach_event_names_no_host_and_designates_nothing() {
    let (mut cell, _) = lost_zone();
    cell.fixture.waiting = true;
    let replacement = recorded(&mut cell);
    let attacher = record_of(&cell, replacement).events[0].host;
    let host_of = |survey: &Survey| {
        survey.plan().steps.iter().find_map(|step| match *step {
            Step::Replace { host, .. } => Some(host),
            _ => None,
        })
    };
    let survey = cell.survey();
    assert_eq!(host_of(&survey), Some(Some(attacher)));
    assert!(cell.zone.designates(&survey));
    cell.actuate(&survey);
    cell.after_actuate();
    let held = crate::failover::sim::layout();
    (cell.fixture.world).shape(replacement, held.units + 1, Some(held));
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: held.units,
        max: held.units - 1,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    let mut alarmed = 0;
    for _ in 0..10 {
        let survey = cell.survey();
        assert_eq!(host_of(&survey), Some(None));
        assert!(!cell.zone.designates(&survey));
        let outcomes = cell.actuate(&survey);
        alarmed += usize::from(replace_verdict(&outcomes) == Some(alarm));
        cell.after_actuate();
    }
    assert!(alarmed > 3, "{alarmed}");
    assert_eq!(record_of(&cell, replacement).events[0].host, attacher);
}

/// At `replacements_inflight_max = 1` the provider refuses shard 1's open receipt and admits shard 2's layout.
/// The loop repeatedly raises `TooWide` for shard 1 and preserves its open receipt while shard 2's create proceeds.
#[test]
fn a_receipt_behind_one_the_provider_refuses_gets_its_create() {
    let mut cell = Cell::new(4, 2);
    cell.run_until(80, Cell::designated);
    assert_eq!(cell.bounds.config().replacements_inflight_max, 1);
    let before = [cell.shard(1), cell.shard(2)];
    let held = crate::failover::sim::layout();
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    assert_eq!(wide.check_created(), Ok(()));
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    let refused = open_with(&mut cell, &before[0], wide, true);
    for record in &before {
        cell.fixture.world.volume(record.active, error());
    }
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: wide.units,
        max: held.units,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    let mut alarmed = 0;
    for _ in 0..200 {
        if let Some(latched) = receipt(&cell, 2).filter(|latched| latched.held) {
            let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), latched.request);
            assert!(released.unwrap().value().released);
        }
        let (_, outcomes) = cell.tick();
        let first = |outcome: &&Outcome| outcome.step.shard() == shard(1);
        alarmed += (outcomes.iter().filter(first))
            .filter(|outcome| outcome.verdict == alarm)
            .count();
        if receipt(&cell, 2).is_some_and(|second| second.phase != Phase::Open) {
            break;
        }
    }
    let second = receipt(&cell, 2).unwrap();
    assert_ne!(second.phase, Phase::Open, "shard 2's create: {second:?}");
    assert!(alarmed > 1, "{alarmed} alarms of shard 1");
    assert_eq!(receipt(&cell, 1), Some(refused));
    let tokens: Vec<String> = (made(&cell).into_iter()).map(|(token, _)| token).collect();
    assert_eq!(tokens, [second.token()]);
}

#[test]
fn the_first_survey_over_a_receipt_the_loop_latched_under_a_refused_layout_gives_its_unit_to_the_next_shard()
 {
    let mut cell = Cell::new(4, 2);
    cell.run_until(80, Cell::designated);
    assert_eq!(cell.bounds.config().replacements_inflight_max, 1);
    let before = [cell.shard(1), cell.shard(2)];
    let held = crate::failover::sim::layout();
    let narrow = Layout {
        units: held.units - 1,
        ..held
    };
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    assert_eq!(narrow.check_created(), Ok(()));
    assert_eq!(wide.check_created(), Ok(()));
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    assert!(cell.fixture.world.admits(&wide).is_err());
    assert_eq!(cell.fixture.world.admits(&held), Ok(()));
    assert_eq!(cell.fixture.world.admits(&narrow), Ok(()));
    open_with(&mut cell, &before[1], narrow, false);
    for record in &before {
        cell.fixture.world.volume(record.active, error());
    }
    let mut opened = false;
    for _ in 0..40 {
        let survey = cell.survey();
        let starts = (survey.plan().steps.iter())
            .any(|step| matches!(step, Step::Replace { shard: at, .. } if *at == shard(1)));
        if starts && !opened {
            open_with(&mut cell, &before[0], wide, false);
            opened = true;
        }
        cell.actuate(&survey);
        cell.after_actuate();
        let latched = receipt(&cell, 2).is_some_and(|second| second.held);
        if receipt(&cell, 1).is_some_and(|first| first.held) && latched {
            break;
        }
    }
    let first = receipt(&cell, 1).expect("the loop latches shard 1's receipt");
    assert_eq!(
        (first.phase, first.held, first.layout),
        (Phase::Open, true, wide)
    );
    for number in [1, 2] {
        let request = receipt(&cell, number).unwrap().request;
        let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
        assert!(released.unwrap().value().released, "shard {number}");
    }
    let key = Key::Replacement(shard(1));
    let reads = |events: &[Event]| {
        let read = events.iter().filter(|event| **event == Event::Read(key));
        read.count()
    };
    let before = cell.fixture.world.events();
    let started = before.iter().rposition(|event| *event == Event::Write(key));
    let started = started.expect("the loop's latch of shard 1's receipt");
    assert_eq!(
        reads(&before[started..]),
        0,
        "the loop reads shard 1's receipt between its start and the survey"
    );
    let survey = cell.survey();
    let surveyed = cell.fixture.world.events();
    assert_eq!(
        reads(&surveyed[before.len()..]),
        1,
        "the survey reads shard 1's receipt"
    );
    let replaces = |number: u32| {
        (survey.plan().steps.iter())
            .any(|step| matches!(step, Step::Replace { shard: at, .. } if *at == shard(number)))
    };
    assert!(
        replaces(1),
        "shard 1's refused receipt keeps its alarm step"
    );
    assert!(
        replaces(2),
        "shard 1's kept refusal leaves the one unit to shard 2: {:?}",
        survey.plan().steps
    );
    let outcomes = cell.actuate(&survey);
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: wide.units,
        max: held.units,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    let of = |number: u32| {
        (outcomes.iter())
            .find(|outcome| outcome.step.shard() == shard(number))
            .map(|outcome| outcome.verdict)
    };
    assert_eq!(of(1), Some(alarm));
    assert_ne!(
        receipt(&cell, 2).unwrap().phase,
        Phase::Open,
        "shard 2's create"
    );
}

/// Shard 1's create consumes the tick's only write and call.
#[test]
fn a_refused_layout_raises_its_alarm_on_a_tick_whose_budgets_are_spent() {
    let mut config = super::config::config_of(8);
    config.writes_per_tick = 1;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap().with_calls(1));
    cell.run_until(400, Cell::designated);
    assert!(cell.designated());
    let before = [cell.shard(1), cell.shard(2)];
    let held = crate::failover::sim::layout();
    let (slots, entries) = (u64::from(held.slots), u64::from(held.entries));
    let units = crate::failover::records::prefix_floor(slots, entries).unwrap();
    let refused = open_with(&mut cell, &before[1], Layout { units, ..held }, true);
    let clause = refused.layout.check_created().unwrap_err();
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    for record in &before {
        cell.fixture.world.volume(record.active, error());
    }
    let mut beside_a_create = None;
    for _ in 0..400 {
        if let Some(latched) = receipt(&cell, 1).filter(|latched| latched.held) {
            let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), latched.request);
            assert!(released.unwrap().value().released);
        }
        let (_, outcomes) = cell.tick();
        let of = |number: u32| {
            let replace = |outcome: &&Outcome| {
                outcome.step.shard() == shard(number)
                    && matches!(outcome.step, Step::Replace { .. })
            };
            outcomes.iter().find(replace).copied()
        };
        let created =
            of(1).is_some_and(|first| matches!(first.replaced, Some(Replaced::Created(_))));
        if created {
            beside_a_create = of(2).map(|second| second.verdict);
            break;
        }
    }
    assert_eq!(beside_a_create, Some(alarm));
    assert!(
        cell.zone
            .tried
            .iter()
            .all(|(step, ..)| step.shard() != shard(2))
    );
    assert_eq!(receipt(&cell, 2), Some(refused));
}

/// Shard 1's create consumes the tick's only write and call.
#[test]
fn an_attempt_past_the_limit_raises_its_alarm_on_a_tick_whose_budgets_are_spent() {
    let mut config = super::config::config_of(8);
    config.writes_per_tick = 1;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap().with_calls(1));
    cell.run_until(400, Cell::designated);
    assert!(cell.designated());
    let before = [cell.shard(1), cell.shard(2)];
    let held = crate::failover::sim::layout();
    let limit = cell.bounds.config().create_attempts_max;
    let past = open_at(&mut cell, &before[1], (held, limit + 1), true);
    open_with(&mut cell, &before[0], held, true);
    for record in &before {
        cell.fixture.world.volume(record.active, error());
    }
    let mut beside_a_create = None;
    for _ in 0..400 {
        let (_, outcomes) = cell.tick();
        assert!(cell.zone.tried.is_empty(), "{:?}", cell.zone.tried);
        let of = |number: u32| {
            let replace = |outcome: &&Outcome| {
                outcome.step.shard() == shard(number)
                    && matches!(outcome.step, Step::Replace { .. })
            };
            outcomes.iter().find(replace).copied()
        };
        let created =
            of(1).is_some_and(|first| matches!(first.replaced, Some(Replaced::Created(_))));
        if created {
            beside_a_create = of(2).map(|second| second.verdict);
            break;
        }
    }
    assert_eq!(beside_a_create, Some(Verdict::Alarm(Reason::Attempts)));
    assert_eq!(receipt(&cell, 2), Some(past));
}

/// Shard 1's TooWide alarm leaves the tick's single write available for shard 2's create.
#[test]
fn a_step_that_only_raises_an_alarm_is_no_tried_step() {
    let mut config = super::config::config_of(8);
    config.writes_per_tick = 1;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap().with_calls(1));
    cell.run_until(400, Cell::designated);
    assert!(cell.designated());
    let before = [cell.shard(1), cell.shard(2)];
    let held = crate::failover::sim::layout();
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    let refused = open_with(&mut cell, &before[0], wide, true);
    for record in &before {
        cell.fixture.world.volume(record.active, error());
    }
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: wide.units,
        max: held.units,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    let mut alarmed = 0;
    for _ in 0..400 {
        if let Some(latched) = receipt(&cell, 2).filter(|latched| latched.held) {
            let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), latched.request);
            assert!(released.unwrap().value().released);
        }
        let (_, outcomes) = cell.tick();
        let first = |outcome: &&Outcome| outcome.step.shard() == shard(1);
        alarmed += (outcomes.iter().filter(first))
            .filter(|outcome| outcome.verdict == alarm)
            .count();
        let tried = &cell.zone.tried;
        assert!(
            tried.iter().all(|(step, ..)| step.shard() != shard(1)),
            "{tried:?} after {alarmed} alarms"
        );
        if receipt(&cell, 2).is_some_and(|second| second.phase != Phase::Open) {
            break;
        }
    }
    let second = receipt(&cell, 2).unwrap();
    assert_ne!(second.phase, Phase::Open, "shard 2's create: {second:?}");
    assert!(alarmed > 1, "{alarmed} alarms of shard 1");
    assert_eq!(receipt(&cell, 1), Some(refused));
}

/// CORRELATED-HOLD's latch with a stale survey: the loop surveys an open receipt beside an impaired volume, another
/// reconciler latches the hold and the operator releases it, and the actuation of that survey calls no provider and
/// leaves the released receipt open.
#[test]
fn a_latch_on_a_stale_survey_never_reaches_the_provider() {
    let (mut cell, _lost) = lost_zone();
    for _ in 0..20 {
        cell.tick();
        if receipt(&cell, 1).is_some() {
            break;
        }
    }
    let open = receipt(&cell, 1).unwrap();
    assert_eq!(open.phase, Phase::Open);
    cell.fixture.world.volume(volume(2), warning());
    let survey = cell.survey();
    let mut operator = peer(&cell);
    operator
        .latch(&StandbyGate::qualified(), open.request)
        .unwrap();
    let released = operator.release_hold(&OperatorRelease::diagnosed(), open.request);
    assert!(released.unwrap().value().released);
    let records = survey.observation().zone.as_ref().unwrap().shards[0]
        .records
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert!(
        records.judgement.others > 0 && records.judgement.confirmed,
        "the survey reads the correlated loss that plans the latch"
    );
    let outcomes = cell.actuate(&survey);
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Wait(Reason::Moved))
    );
    assert!(effects(&outcomes).is_empty());
    assert_eq!(calls(&cell), 0);
    let now = receipt(&cell, 1).unwrap();
    assert_eq!(
        (now.phase, now.held, now.released),
        (Phase::Open, false, true)
    );
}

/// FLIP-ENTRY at the flip's own shard read: `Reconciler::flip_to` refuses a shard record that names another spare
/// than the one the caller verified, before any write, and flips to the verified one.
#[test]
fn the_flip_activates_only_the_verified_spare() {
    let (mut cell, lost) = lost_zone();
    let spare = named(&mut cell);
    let record = cell.shard(1);
    let (_, host) = record.spare.unwrap();
    let target = crate::failover::retire::Target::of(&record);
    let other = VolumeId::new("vol-0f").unwrap();
    let refused = peer_flip(&cell, target, (other, host));
    assert_eq!(refused.err(), Some(ReconcileError::Conflict));
    assert_eq!(cell.shard(1).generation, lost.generation);
    assert!(peer_flip(&cell, target, (spare, host)).is_ok());
    assert_eq!(cell.shard(1).active, spare);
}

/// When host evidence is `Lost` for the host named in the replacement's attach event, the loop retires the
/// unnamed replacement and opens the receipt's next attempt.
#[test]
fn a_lost_attaching_host_ends_the_attempt_of_an_unnamed_replacement() {
    let (mut cell, lost) = lost_zone();
    let replacement = recorded(&mut cell);
    let attacher = record_of(&cell, replacement).events[0].host;
    cell.lose(attacher.get());
    let retired = |cell: &Cell| record_of(cell, replacement).state == VolumeState::Retired;
    let outcomes = cell.run_until(30, retired);
    assert_eq!(effects(&outcomes), [Replaced::Abandoned]);
    let alarm = |outcome: &Outcome| matches!(outcome.verdict, Verdict::Alarm(_));
    assert!(!outcomes.iter().any(alarm), "{outcomes:?}");
    let next = receipt(&cell, 1).unwrap();
    assert_eq!(
        (next.attempt, next.phase, next.held),
        (2, Phase::Open, false)
    );
    assert_eq!(attach_requests(&cell, replacement), 0);
    assert_eq!(cell.shard(1).spare, None);
    assert_eq!(cell.shard(1).generation, lost.generation);
    cell.clean();
}

/// VERIFY-BEFORE-NAMING for the record: a fresh replacement record whose history holds more than its attaching
/// host's one attach event takes no attach request and raises a step conflict.
#[test]
fn a_replacement_record_of_another_shape_takes_no_attach() {
    let (mut cell, lost) = lost_zone();
    let replacement = recorded(&mut cell);
    let mut client = reconciler_client(cell.store());
    let read = client
        .read::<VolumeRecord>(Key::Volume(replacement))
        .unwrap();
    let mut changed = read.value().clone();
    let attacher = changed.events[0].host;
    let era = changed.events[0].era;
    changed.push(EventKind::Detach, attacher, era).unwrap();
    client.replace(&read, changed).unwrap();
    let before = cell.attach_calls().len();
    let mut alarms = 0;
    for _ in 0..10 {
        let (_, outcomes) = cell.tick();
        let conflict = Verdict::Alarm(Reason::Step(ReconcileError::Conflict));
        alarms += outcomes
            .iter()
            .filter(|outcome| outcome.verdict == conflict)
            .count();
    }
    assert!(alarms > 0);
    let sent = &cell.attach_calls()[before..];
    assert!(
        sent.iter().all(|(volume, _)| *volume != replacement),
        "{sent:?}"
    );
    assert_eq!(cell.shard(1).generation, lost.generation);
}

/// The replacement's host when the owner drains: the attach request and the flip go to the active host of fewest
/// roles, lowest first, at its directory instance. The test counts the roles from the shard records; shard 1's own
/// standby role moves to the new owner with the flip, so it counts no role.
#[test]
fn a_draining_owner_gives_the_replacement_to_the_host_of_fewest_roles() {
    let (mut cell, lost) = lost_zone();
    cell.drain(lost.owner);
    let roles = |host: crate::failover::records::Host| {
        (1..=cell.fixture.shards)
            .map(|number| cell.shard(number))
            .filter(|record| {
                record.owner == host || (record.shard != shard(1) && record.standby == Some(host))
            })
            .count()
    };
    let expected = (1..=cell.fixture.hosts)
        .map(crate::failover::sim::host)
        .filter(|&host| host != lost.owner)
        .min_by_key(|&host| (roles(host), host))
        .unwrap();
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    replaced_once(&cell, &lost, false).unwrap();
    let now = cell.shard(1);
    assert_eq!(now.owner, expected);
    let instance = super::directory::instance(expected.get());
    let sent: Vec<_> = (cell.attach_calls().into_iter())
        .filter(|(volume, _)| *volume == now.active)
        .collect();
    assert_eq!(sent, [(now.active, instance)]);
}

/// The replacement of a draining owner's shard is attached to a host that owns no shard, and the controller's
/// record holds a standing move of that host. With the spare named, each tick's `Replace` step waits `Attacher`
/// and the stored shard record keeps its owner, generation and active volume. The tick after the move's
/// `HostMoved` flips the shard to the spare on that host.
#[test]
fn a_replacement_flips_onto_its_attaching_host_only_after_that_host_s_move_ends() {
    use crate::failover::rollout::{Bounds, Command, MoveId};
    let (mut cell, lost) = lost_zone();
    cell.drain(lost.owner);
    let spare = named(&mut cell);
    let (_, attacher) = cell.shard(1).spare.unwrap();
    let owns = |host| (1..=cell.fixture.shards).any(|number| cell.shard(number).owner == host);
    assert!(!owns(attacher));
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let deadline = core::num::NonZeroU32::new(20_000_000).unwrap();
    assert_eq!(cell.zone.open_served(&gate, bounds, deadline, 100), Ok(()));
    let id = MoveId::new([7; 16]);
    let restored = cell
        .zone
        .rebuild_deploy(Vec::new(), vec![(attacher, id)], None, cell.now_us);
    assert_eq!(restored, Some(Ok(())));
    let named = cell.shard(1);
    let waits = Some(Verdict::Wait(Reason::Attacher));
    for _ in 0..4 {
        let (_, outcomes) = cell.tick();
        assert_eq!(replace_verdict(&outcomes), waits, "{outcomes:?}");
        assert_eq!(cell.shard(1), named);
        let standing: Vec<_> = (cell.zone.gate().unwrap().host_moves())
            .map(|held| (held.host, held.read_us))
            .collect();
        assert_eq!(standing, [(attacher, None)]);
    }
    assert_eq!(cell.zone.open_served(&gate, bounds, deadline, 200), Ok(()));
    for _ in 0..2 {
        let (_, outcomes) = cell.tick();
        assert_eq!(replace_verdict(&outcomes), waits, "{outcomes:?}");
        assert_eq!(cell.shard(1), named);
        assert_eq!(cell.zone.gate().unwrap().host_moves().count(), 0);
    }
    let restored = cell
        .zone
        .rebuild_deploy(Vec::new(), vec![(attacher, id)], None, cell.now_us);
    assert_eq!(restored, Some(Ok(())));
    let (_, outcomes) = cell.tick();
    assert_eq!(replace_verdict(&outcomes), waits, "{outcomes:?}");
    assert_eq!(cell.shard(1), named);
    let ended = Command::HostMoved { host: attacher, id };
    cell.zone.command(ended).unwrap();
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    replaced_once(&cell, &lost, false).unwrap();
    let now = cell.shard(1);
    assert_eq!((now.owner, now.active), (attacher, spare));
}

/// SERVED, for a replacement's flip. A loop names the spare of a draining owner's shard on a host that owns no shard,
/// and the controller's record holds a standing move of that host. A successor loop in a new process under
/// `Controller::Serves` flips nothing from its start: each `Replace` step it runs waits `Attacher` with the stored
/// shard record unchanged, with its phase closed, then open and unrebuilt, then rebuilt with the move restored. The
/// ticks after the move's `HostMoved` flip the shard to the spare on that host.
#[test]
fn a_served_successor_defers_a_flip_onto_a_moved_host_until_its_rebuild_and_the_move_s_end() {
    use crate::failover::rollout::{Bounds, Command, MoveId};
    let (mut cell, lost) = lost_zone();
    cell.drain(lost.owner);
    let spare = named(&mut cell);
    let (_, attacher) = cell.shard(1).spare.unwrap();
    let owns = |host| (1..=cell.fixture.shards).any(|number| cell.shard(number).owner == host);
    assert!(!owns(attacher));
    cell.bounds = cell.bounds.clone().served();
    cell.restart();
    let named = cell.shard(1);
    let waits = Some(Verdict::Wait(Reason::Attacher));
    let waited = |cell: &mut Cell, ticks: usize| {
        let mut last = None;
        for tick in 0..ticks {
            let (_, outcomes) = cell.tick();
            last = replace_verdict(&outcomes);
            assert!(last.is_none() || last == waits, "tick {tick}: {outcomes:?}");
            assert_eq!(cell.shard(1), named, "tick {tick}");
        }
        last
    };
    assert_eq!(waited(&mut cell, 12), waits);
    assert!(cell.zone.gate().is_none());
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let deadline = core::num::NonZeroU32::new(20_000_000).unwrap();
    assert_eq!(
        cell.zone
            .open_deploy(&gate, bounds, deadline, 100, Predecessor::Read),
        Ok(())
    );
    assert_eq!(waited(&mut cell, 2), waits);
    let id = MoveId::new([7; 16]);
    let restored = cell
        .zone
        .rebuild_deploy(Vec::new(), vec![(attacher, id)], None, cell.now_us);
    assert_eq!(restored, Some(Ok(())));
    assert_eq!(waited(&mut cell, 2), waits);
    let ended = Command::HostMoved { host: attacher, id };
    cell.zone.command(ended).unwrap();
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    replaced_once(&cell, &lost, false).unwrap();
    let now = cell.shard(1);
    assert_eq!((now.owner, now.active), (attacher, spare));
}

/// SERVED, for a replacement's flip from a loop under `Controller::Absent`. The loop names the spare of a draining
/// owner's shard on a host that owns no shard. With no `open_deploy` behind the naming, the next ticks flip the
/// shard to the spare on that host. With an `open_deploy` behind it, which the loop refuses `Unserved`, each
/// `Replace` step the loop runs from the refusal waits `Attacher` with the stored shard record unchanged.
#[test]
fn a_loop_no_controller_serves_flips_no_replacement_from_the_open_it_refused() {
    use crate::failover::rollout::Bounds;
    use crate::failover::zone_loop::deploy::OpenRefusal;
    let spared = || {
        let (mut cell, lost) = lost_zone();
        cell.drain(lost.owner);
        let spare = named(&mut cell);
        let (_, attacher) = cell.shard(1).spare.unwrap();
        (cell, lost, spare, attacher)
    };
    let (mut cell, lost, spare, attacher) = spared();
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    replaced_once(&cell, &lost, false).unwrap();
    let now = cell.shard(1);
    assert_eq!((now.owner, now.active), (attacher, spare));

    let (mut cell, _, _, _) = spared();
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let deadline = core::num::NonZeroU32::new(20_000_000).unwrap();
    let opened = cell
        .zone
        .open_deploy(&gate, bounds, deadline, 100, Predecessor::Read);
    assert_eq!(opened, Err(OpenRefusal::Unserved));
    assert!(cell.zone.gate().is_none());
    let named = cell.shard(1);
    let waits = Some(Verdict::Wait(Reason::Attacher));
    let mut last = None;
    for tick in 0..12 {
        let (_, outcomes) = cell.tick();
        last = replace_verdict(&outcomes);
        assert!(last.is_none() || last == waits, "tick {tick}: {outcomes:?}");
        assert_eq!(cell.shard(1), named, "tick {tick}");
    }
    assert_eq!(last, waits);
}

/// LOSS-NEEDS-EVIDENCE per effect: with an open receipt and the active volume still in `error`, a tick whose view is
/// incomplete makes no create, and the first complete tick after it makes none either, since its run of complete
/// views starts again; the create follows once the run reaches its length.
#[test]
fn an_incomplete_view_restarts_the_run_an_open_receipt_needs() {
    let (mut cell, lost) = lost_zone();
    for _ in 0..20 {
        cell.tick();
        if receipt(&cell, 1).is_some() {
            break;
        }
    }
    assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Open);
    let unknown = condition(ListedVolumeState::InUse, VolumeStatus::InsufficientData);
    cell.fixture.world.volume(volume(2), unknown);
    let (_, outcomes) = cell.tick();
    let unconfirmed = |outcomes: &[Outcome]| {
        (outcomes.iter()).any(|outcome| outcome.verdict == Verdict::Wait(Reason::Unconfirmed))
    };
    assert!(unconfirmed(&outcomes));
    assert_eq!(calls(&cell), 0);
    cell.fixture.world.volume(volume(2), in_use());
    let (_, outcomes) = cell.tick();
    assert!(
        unconfirmed(&outcomes),
        "the first complete view after the gap"
    );
    assert_eq!(calls(&cell), 0);
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    replaced_once(&cell, &lost, false).unwrap();
}

/// CORRELATED-HOLD's release: the operator releases the hold while the other volume still reads impaired, and the
/// replacement then runs; a released receipt is never latched again.
#[test]
fn a_released_hold_runs_beside_a_still_impaired_volume() {
    let (mut cell, lost) = lost_zone();
    cell.fixture.world.volume(volume(2), warning());
    for _ in 0..10 {
        cell.tick();
    }
    let held = receipt(&cell, 1).unwrap();
    assert!(held.held);
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), held.request);
    assert!(released.unwrap().value().released);
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    let now = receipt(&cell, 1).unwrap();
    assert!(!now.held && now.released);
    assert_eq!(cell.shard(1).generation.get(), lost.generation.get() + 1);
}

/// CREATE-AFTER-ISSUE's timers start on a provider call alone. An issue write that fails without committing sends no
/// create and starts no settle wait, and the receipt stays open. An issue write that commits with its reply lost
/// sends no create either: the loop holds no acknowledged issue write. In both cases the next tick reads the receipt
/// first and sends the create.
#[test]
fn a_failed_issue_write_starts_no_create_wait() {
    for commit in [false, true] {
        let (mut cell, _lost) = lost_zone();
        for _ in 0..20 {
            cell.tick();
            if receipt(&cell, 1).is_some() {
                break;
            }
        }
        assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Open);
        cell.fault_next(Arm::Timeout { commit });
        cell.tick();
        assert_eq!(
            calls(&cell),
            0,
            "commit {commit}: no create follows the lost reply"
        );
        let phase = match commit {
            true => Phase::Issued,
            false => Phase::Open,
        };
        assert_eq!(receipt(&cell, 1).unwrap().phase, phase);
        cell.tick();
        assert_eq!(
            calls(&cell),
            1,
            "commit {commit}: the create follows on the next tick"
        );
        cell.clean();
    }
}

/// The replacement's attach request keeps its retry time across ticks: after a refused request the next one waits
/// the attach settle time, doubled after each refusal.
#[test]
fn a_refused_replacement_attach_waits_its_backoff() {
    let (mut cell, lost) = lost_zone();
    let replacement = recorded(&mut cell);
    let faults = &mut cell.fixture.world.faults.attach;
    faults.push_back(AttachFault::Refuse);
    faults.push_back(AttachFault::Refuse);
    let mut sent = Vec::new();
    for _ in 0..FLIP_TICKS {
        let before = cell.attach_calls().len();
        let now_us = cell.now_us;
        cell.tick();
        let calls = &cell.attach_calls()[before..];
        if calls.iter().any(|(volume, _)| *volume == replacement) {
            sent.push(now_us);
        }
        if flipped(&cell, &lost) {
            break;
        }
    }
    assert!(sent.len() >= 3, "{sent:?}");
    let config = cell.bounds.config();
    for (refusals, pair) in (1u32..).zip(sent.windows(2).take(2)) {
        let wait = crate::failover::zone_loop::actuate::backoff_us(
            config.attach_settle_us,
            config.attach_stuck_us,
            refusals,
        );
        let gap = pair[1] - pair[0];
        assert!(
            (wait..wait + 10 * S).contains(&gap),
            "{sent:?} after {refusals}"
        );
    }
}

/// The provider double's CREATE-AFTER-ISSUE check: a create whose token no committed receipt version shows issued
/// records a break, and the loop's own creates record none.
#[test]
fn a_create_before_its_issue_write_breaks_the_world() {
    let (mut cell, lost) = lost_zone();
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    replaced_once(&cell, &lost, false).unwrap();
    assert!(cell.fixture.world.breaks.is_empty());
    let mut unissued = receipt(&cell, 1).unwrap();
    unissued.attempt += 1;
    let layout = unissued.layout;
    let _ = Provider::create(&mut cell.fixture.world, &unissued.token(), layout);
    assert_eq!(cell.fixture.world.breaks.len(), 1, "the planted control");

    let (mut cell, _lost) = lost_zone();
    for _ in 0..20 {
        cell.tick();
        if receipt(&cell, 1).is_some() {
            break;
        }
    }
    let open = receipt(&cell, 1).unwrap();
    assert_eq!(open.phase, Phase::Open);
    let _ = Provider::create(&mut cell.fixture.world, &open.token(), open.layout);
    assert_eq!(
        cell.fixture.world.breaks.len(),
        1,
        "a create under the token of a receipt whose every version reads open"
    );
    cell.fault_next(Arm::Timeout { commit: false });
    let lost = cell.calls().create(&open.token(), open.layout);
    assert_eq!(lost, Err(CreateError::Unknown));
    assert_eq!(
        cell.fixture.world.breaks.len(),
        2,
        "a create request that does not land"
    );
}

/// FLIP-ENTRY for a receipt further ahead: a receipt two generations past the shard record's, unheld and issued
/// under a confirmed isolated loss, takes no create, attach or naming and raises a step conflict.
#[test]
fn a_receipt_past_the_next_generation_takes_no_effect() {
    let (mut cell, lost) = lost_zone();
    let ahead = Receipt {
        request: crate::failover::loss::Request {
            namespace: lost.namespace,
            shard: shard(1),
            generation: crate::net::ownership::ShardGeneration::new(lost.generation.get() + 2)
                .unwrap(),
        },
        layout: crate::failover::sim::layout(),
        attempt: 1,
        phase: Phase::Issued,
        held: false,
        released: false,
        fence: None,
        cause: crate::failover::loss::Cause::Loss,
        judged: None,
    };
    let mut client = reconciler_client(cell.store());
    client
        .create(Key::Replacement(shard(1)), ahead.clone())
        .unwrap();
    let mut conflicts = 0;
    for _ in 0..10 {
        let (_, outcomes) = cell.tick();
        let conflict = Verdict::Alarm(Reason::Step(ReconcileError::Conflict));
        conflicts += outcomes
            .iter()
            .filter(|outcome| outcome.verdict == conflict)
            .count();
    }
    assert!(conflicts > 0);
    let errors = cell.zone.telemetry.events.errors;
    let counted = errors[at(
        crate::failover::report::status::STEP_ERRORS,
        crate::failover::report::status::StepError::Conflict,
    )];
    assert_eq!(counted as usize, conflicts, "each conflict counts once");
    assert_eq!(calls(&cell), 0);
    assert_eq!(cell.shard(1).spare, None);
    assert_eq!(receipt(&cell, 1), Some(ahead));
}

/// A superseded receipt that blocks a new one: an issued receipt at the shard record's generation, as an operator's
/// flip to another spare leaves it, makes the next loss raise a step conflict instead of waiting in silence.
#[test]
fn a_superseded_issued_receipt_alarms_on_the_next_loss() {
    let (mut cell, lost) = lost_zone();
    let superseded = Receipt {
        request: crate::failover::loss::Request {
            namespace: lost.namespace,
            shard: shard(1),
            generation: lost.generation,
        },
        layout: crate::failover::sim::layout(),
        attempt: 1,
        phase: Phase::Issued,
        held: false,
        released: false,
        fence: None,
        cause: crate::failover::loss::Cause::Loss,
        judged: None,
    };
    let mut client = reconciler_client(cell.store());
    client
        .create(Key::Replacement(shard(1)), superseded)
        .unwrap();
    let mut conflicts = 0;
    for _ in 0..10 {
        let (_, outcomes) = cell.tick();
        let conflict = Verdict::Alarm(Reason::Step(ReconcileError::Conflict));
        conflicts += outcomes
            .iter()
            .filter(|outcome| outcome.verdict == conflict)
            .count();
    }
    assert!(conflicts > 0);
    assert_eq!(calls(&cell), 0);
    assert_eq!(cell.shard(1).generation, lost.generation);
}

/// CREATE-AFTER-ISSUE's timers belong to one replacement request: after a first replacement flips, a loss of the new
/// active volume in the same loop creates its replacement on the first tick its receipt opens, with no settle wait
/// carried from the earlier token.
#[test]
fn a_second_replacement_of_one_shard_waits_no_earlier_settle_time() {
    let (mut cell, lost) = lost_zone();
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    replaced_once(&cell, &lost, false).unwrap();
    let first = cell.shard(1);
    cell.fixture.world.volume(first.active, error());
    let mut opened = None;
    let mut sent = None;
    for _ in 0..40 {
        cell.tick();
        let held = receipt(&cell, 1).unwrap();
        if held.request.generation > first.generation {
            opened.get_or_insert(cell.now_us);
        }
        if calls(&cell) == 2 {
            sent = Some(cell.now_us);
            break;
        }
    }
    let (opened, sent) = (opened.unwrap(), sent.unwrap());
    assert!(
        sent - opened <= 10 * S,
        "opened at {opened}, created at {sent}"
    );
}

/// ABANDON-ENTRY on a run of complete views: a created volume that reads lost while another named volume's health is
/// unknown is neither retired nor abandoned, and the receipt keeps its attempt, also on the first complete view
/// after the gap; once the run of complete views reaches its length the lost volume is retired and the receipt
/// moves to its next attempt.
#[test]
fn a_lost_replacement_is_retired_only_on_a_complete_view() {
    let (mut cell, _lost) = lost_zone();
    let first = created(&mut cell);
    let unknown = condition(ListedVolumeState::InUse, VolumeStatus::InsufficientData);
    cell.fixture.world.volume(volume(2), unknown);
    cell.fixture.world.volume(first, error());
    for _ in 0..6 {
        cell.tick();
    }
    assert_ne!(record_of(&cell, first).state, VolumeState::Retired);
    let held = receipt(&cell, 1).unwrap();
    assert_eq!((held.attempt, held.phase), (1, Phase::Created(first)));
    cell.fixture.world.volume(volume(2), in_use());
    cell.tick();
    assert_ne!(
        record_of(&cell, first).state,
        VolumeState::Retired,
        "one complete view after the gap is short of the run"
    );
    assert_eq!(receipt(&cell, 1).unwrap().attempt, 1);
    for _ in 0..6 {
        cell.tick();
    }
    assert_eq!(record_of(&cell, first).state, VolumeState::Retired);
    assert!(receipt(&cell, 1).unwrap().attempt >= 2);
}

/// ABANDON-ENTRY after the naming: a replacement the shard record names spare that then reads lost is removed from
/// the spare slot and retired, the receipt moves to its next attempt, and the shard later flips to the second volume.
#[test]
fn a_named_spare_that_reads_lost_is_retired_and_replaced() {
    let (mut cell, lost) = lost_zone();
    let first = named(&mut cell);
    cell.fixture.world.volume(first, error());
    let mut abandoned = false;
    for _ in 0..FLIP_TICKS {
        cell.tick();
        let held = receipt(&cell, 1).unwrap();
        if held.attempt == 2 && !abandoned {
            abandoned = true;
            assert_eq!(cell.shard(1).generation, lost.generation);
            assert_ne!(cell.shard(1).spare.map(|(spare, _)| spare), Some(first));
        }
        if flipped(&cell, &lost) {
            break;
        }
    }
    assert!(abandoned);
    assert_eq!(record_of(&cell, first).state, VolumeState::Retired);
    let now = cell.shard(1);
    assert_ne!(now.active, first);
    assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Created(now.active));
    assert_eq!(flip_breach(&cell, &lost), None);
    cell.clean();
}

/// CORRELATED-HOLD needs the subject's own loss: an open receipt whose active volume reads in use again takes no hold
/// from another volume's impairment, and calls no provider.
#[test]
fn a_peer_impairment_holds_no_receipt_over_a_recovered_volume() {
    let (mut cell, _lost) = lost_zone();
    for _ in 0..20 {
        cell.tick();
        if receipt(&cell, 1).is_some() {
            break;
        }
    }
    assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Open);
    cell.fixture.world.volume(volume(1), in_use());
    cell.fixture.world.volume(volume(2), warning());
    for _ in 0..6 {
        cell.tick();
    }
    let held = receipt(&cell, 1).unwrap();
    assert!(!held.held, "{held:?}");
    assert_eq!(calls(&cell), 0);
}

/// CREATE-AFTER-ISSUE binds the create to the request the step admitted: the loop surveys its open receipt, the
/// stored receipt then changes to an issued attempt 1 of another request, and the actuation of that survey sends no
/// provider call under the other request's token.
#[test]
fn a_create_on_a_stale_survey_sends_no_token_of_another_request() {
    let (mut cell, lost) = lost_zone();
    for _ in 0..20 {
        cell.tick();
        if receipt(&cell, 1).is_some() {
            break;
        }
    }
    let open = receipt(&cell, 1).unwrap();
    assert_eq!((open.attempt, open.phase), (1, Phase::Open));
    let survey = cell.survey();
    let mut other = open.clone();
    other.request.generation =
        crate::net::ownership::ShardGeneration::new(lost.generation.get() + 2).unwrap();
    other.phase = Phase::Issued;
    let mut client = reconciler_client(cell.store());
    let read = client.read::<Receipt>(Key::Replacement(shard(1))).unwrap();
    client.replace(&read, other.clone()).unwrap();
    let outcomes = cell.actuate(&survey);
    let replaced = (outcomes.iter()).find(|outcome| matches!(outcome.step, Step::Replace { .. }));
    assert_eq!(
        replaced.map(|outcome| outcome.verdict),
        Some(Verdict::Wait(Reason::Moved))
    );
    assert_eq!(calls(&cell), 0, "no create under the other request's token");
    assert_eq!(receipt(&cell, 1), Some(other));
}

/// The peer's flip makes the survey stale: the issued request now targets the generation the shard already holds.
#[test]
fn a_create_on_a_stale_survey_sends_no_token_of_a_generation_the_shard_holds() {
    let gate = StandbyGate::qualified();
    let (mut cell, lost) = lost_zone();
    cell.fixture.world.provider.lose = 1;
    for _ in 0..40 {
        cell.tick();
        if calls(&cell) == 1 {
            break;
        }
    }
    let issued = receipt(&cell, 1).unwrap();
    assert_eq!((calls(&cell), issued.phase), (1, Phase::Issued));
    cell.zone.creates.clear();
    let survey = cell.survey();
    own_spare_of(&cell);
    let target = crate::failover::retire::Target::of(&lost.record);
    assert!(peer(&cell).flip(&gate, shard(1), target).is_ok());
    assert_eq!(
        cell.shard(1).generation,
        issued.request.generation,
        "another reconciler's flip reached the receipt's generation"
    );
    let outcomes = cell.actuate(&survey);
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Wait(Reason::Moved))
    );
    assert_eq!(
        calls(&cell),
        1,
        "no create for a generation the shard holds"
    );
    assert_eq!(receipt(&cell, 1), Some(issued));
    let mut operator = peer(&cell);
    let settled = operator.create_replacement(&gate, shard(1), 0, &mut cell.fixture.world.provider);
    assert_eq!(
        settled.err(),
        Some(ReconcileError::Stale),
        "the operator's step settles the token"
    );
    let recorded = receipt(&cell, 1).unwrap().phase;
    assert_eq!(recorded, Phase::Created(made(&cell)[0].1));
}

/// ACKNOWLEDGED-ONLY for a flip that lands while the create is in flight: another reconciler flips the shard to a
/// spare the receipt did not create, and retires the displaced volume, after this step's issue write and before the
/// provider's reply. The step records the volume the provider made and reads `Moved`, since the shard record
/// already holds the request's generation. The receipt keeps that volume for the operator (SUPERSEDED-RECEIPT): a
/// later loss of the shard raises the step conflict on every tick and sends no create until `Reconciler::retire`
/// retires the volume.
#[test]
fn a_flip_during_the_create_reads_moved_and_keeps_the_volume_for_the_operator() {
    let (mut cell, lost) = lost_zone();
    for _ in 0..40 {
        cell.tick();
        if receipt(&cell, 1).is_some() {
            break;
        }
    }
    assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Open);
    let spare = own_spare_of(&cell);
    cell.fixture.world.volume(spare, in_use());
    let store = cell.store().clone();
    let target = crate::failover::retire::Target::of(&lost.record);
    let displaced = lost.active;
    let flip = move || {
        let mut peer = Reconciler::new(reconciler_client(&store));
        let flipped = peer.flip(&StandbyGate::qualified(), shard(1), target);
        assert!(flipped.is_ok(), "{flipped:?}");
        let retired = peer.retire(shard(1), displaced);
        assert!(retired.is_ok(), "{retired:?}");
    };
    *cell.after.borrow_mut() = Some((Key::Replacement(shard(1)), Box::new(flip)));
    let (_, outcomes) = cell.tick();
    assert_eq!(calls(&cell), 1, "the create was in flight at the flip");
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Wait(Reason::Moved))
    );
    let made = made(&cell)[0].1;
    let held = receipt(&cell, 1).unwrap();
    let now = cell.shard(1);
    assert_eq!(held.phase, Phase::Created(made));
    assert_eq!(
        (now.generation, now.active),
        (held.request.generation, spare)
    );
    assert_eq!(record_of(&cell, made).state, VolumeState::Provisioning);

    cell.fixture.world.volume(spare, error());
    let conflict = Verdict::Alarm(Reason::Step(ReconcileError::Conflict));
    let mut conflicts = 0;
    for _ in 0..20 {
        let (_, outcomes) = cell.tick();
        conflicts += usize::from(replace_verdict(&outcomes) == Some(conflict));
    }
    assert!(
        conflicts > 0,
        "the superseded receipt refuses the next start"
    );
    assert_eq!(calls(&cell), 1, "no create under the superseded receipt");
    let retired = peer(&cell).retire(shard(1), made);
    assert!(retired.is_ok(), "{retired:?}");
    cell.run_until(60, |cell| calls(cell) == 2);
    assert_eq!(calls(&cell), 2, "the next replacement creates");
    assert_eq!(
        receipt(&cell, 1).unwrap().request.generation.get(),
        held.request.generation.get() + 1
    );
}

/// The replacement's attach record and its attach request each follow a shard read of the same step at the step's
/// target: the loop surveys a replacement before its attach record, or one whose record holds its attach event and
/// whose listing lacks the instance, another reconciler names a spare the receipt did not create and flips the
/// shard to it, and the actuation of that survey reads `Moved`, writes no attach event and sends no attach request.
/// The receipt still records the replacement, so the receipt read alone does not show the flip.
#[test]
fn a_flip_after_the_survey_records_and_requests_no_replacement_attach() {
    for recorded_before in [false, true] {
        let (mut cell, lost) = lost_zone();
        let replacement = match recorded_before {
            true => recorded(&mut cell),
            false => created(&mut cell),
        };
        let before = record_of(&cell, replacement);
        assert_eq!(before.events.len(), usize::from(recorded_before));
        assert_eq!(attach_requests(&cell, replacement), 0);
        let survey = cell.survey();
        let held = receipt(&cell, 1).unwrap();
        own_spare_of(&cell);
        let target = crate::failover::retire::Target::of(&lost.record);
        let flipped = peer(&cell).flip(&StandbyGate::qualified(), shard(1), target);
        assert!(flipped.is_ok(), "{flipped:?}");
        assert_eq!(receipt(&cell, 1), Some(held), "the flip leaves the receipt");
        let outcomes = cell.actuate(&survey);
        let case = format!("recorded before {recorded_before}");
        assert_eq!(
            replace_verdict(&outcomes),
            Some(Verdict::Wait(Reason::Moved)),
            "{case}"
        );
        assert_eq!(record_of(&cell, replacement), before, "{case}");
        assert_eq!(attach_requests(&cell, replacement), 0, "{case}");
    }
}

/// The verdict of the survey's `Replace` step among `outcomes`.
fn replace_verdict(outcomes: &[Outcome]) -> Option<Verdict> {
    (outcomes.iter())
        .find(|outcome| matches!(outcome.step, Step::Replace { .. }))
        .map(|outcome| outcome.verdict)
}

/// The replacement effect of each outcome among `outcomes` that holds one, whatever its verdict.
fn replaced(outcomes: &[Outcome]) -> Vec<Replaced> {
    outcomes
        .iter()
        .filter_map(|outcome| outcome.replaced)
        .collect()
}

/// ATTACH-ENTRY with a spare named after the survey: the loop surveys a shard record with no spare and a created
/// replacement before its attach record, or one whose record holds its attach event and whose listing lacks the
/// instance, another reconciler names a volume the receipt did not create spare, and the actuation of that survey
/// reads `Moved`, writes no attach event and sends no attach request. The naming leaves the receipt, the target,
/// the active volume and the reach as the survey read them, so the spare slot alone tells the step's shard read
/// from the survey's. With no naming, the same actuation writes the attach event or sends the attach request, so
/// the survey of each case holds the effect the naming stops.
#[test]
fn a_spare_named_after_the_survey_records_and_requests_no_replacement_attach() {
    for (recorded_before, named_after) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let case = format!("recorded before {recorded_before}, named after {named_after}");
        let (mut cell, _lost) = lost_zone();
        let replacement = match recorded_before {
            true => recorded(&mut cell),
            false => created(&mut cell),
        };
        let before = record_of(&cell, replacement);
        assert_eq!(before.events.len(), usize::from(recorded_before), "{case}");
        assert_eq!(attach_requests(&cell, replacement), 0, "{case}");
        let survey = cell.survey();
        let surveyed = cell.shard(1);
        assert_eq!(surveyed.spare, None, "{case}: the survey reads no spare");
        let held = receipt(&cell, 1).unwrap();
        if !named_after {
            let outcomes = cell.actuate(&survey);
            let effect = match recorded_before {
                true => Replaced::Requested(AttachReply::Accepted),
                false => Replaced::Recorded,
            };
            assert_eq!(effects(&outcomes), [effect], "{case}");
            let events = record_of(&cell, replacement).events.len();
            assert_eq!(events, 1, "{case}");
            let requests = attach_requests(&cell, replacement);
            assert_eq!(requests, usize::from(recorded_before), "{case}");
            continue;
        }
        let other = own_spare_of(&cell);
        let now = cell.shard(1);
        assert_eq!(now.spare.map(|(spare, _)| spare), Some(other), "{case}");
        let named = ShardRecord {
            spare: now.spare,
            ..surveyed
        };
        assert_eq!(
            now, named,
            "{case}: the naming changes the spare slot alone"
        );
        assert_eq!(receipt(&cell, 1), Some(held), "{case}: the receipt");
        assert_eq!(record_of(&cell, replacement), before, "{case}");
        let outcomes = cell.actuate(&survey);
        assert_eq!(
            replace_verdict(&outcomes),
            Some(Verdict::Wait(Reason::Moved)),
            "{case}"
        );
        assert_eq!(replaced(&outcomes), [], "{case}");
        assert_eq!(record_of(&cell, replacement), before, "{case}");
        assert_eq!(attach_requests(&cell, replacement), 0, "{case}");
        assert_eq!(cell.shard(1), now, "{case}: the shard record");
    }
}

/// The host of shard 1's `Replace` step among `outcomes`.
fn replace_host(outcomes: &[Outcome]) -> Option<Host> {
    outcomes.iter().find_map(|outcome| match outcome.step {
        Step::Replace {
            shard: at, host, ..
        } if at == shard(1) => host,
        _ => None,
    })
}

/// ATTACH-ENTRY on the survey's own read: a shard record that names another volume spare under the replacement's
/// own attaching host, read by the survey of a created replacement before its attach record, or of one whose
/// record holds its attach event and whose listing lacks the instance, raises `Spare` on each tick, and the
/// replacement takes no attach event and no attach request. The spare's host is the step's host, so the volume
/// alone tells the spare from the replacement.
#[test]
fn a_surveyed_other_spare_stops_the_replacement_ahead_of_its_attach_record_and_request() {
    for recorded_before in [false, true] {
        let case = format!("recorded before {recorded_before}");
        let (mut cell, lost) = lost_zone();
        let replacement = match recorded_before {
            true => recorded(&mut cell),
            false => created(&mut cell),
        };
        let before = record_of(&cell, replacement);
        assert_eq!(before.events.len(), usize::from(recorded_before), "{case}");
        let planned = cell.survey();
        let attacher = planned.plan().steps.iter().find_map(|step| match *step {
            Step::Replace { host, .. } => host,
            _ => None,
        });
        let attacher = attacher.expect("the replacement's planned host");
        let other = own_spare_on(&cell, attacher);
        assert_ne!(other, replacement, "{case}");
        cell.fixture.world.volume(other, in_use());
        let named = cell.shard(1);
        assert_eq!(named.spare, Some((other, attacher)), "{case}");
        for tick in 0..3 {
            let (_, outcomes) = cell.tick();
            assert_eq!(
                replace_host(&outcomes),
                Some(attacher),
                "{case}, tick {tick}"
            );
            assert_eq!(
                replace_verdict(&outcomes),
                Some(Verdict::Alarm(Reason::Spare)),
                "{case}, tick {tick}"
            );
            assert_eq!(replaced(&outcomes), [], "{case}, tick {tick}");
        }
        assert_eq!(record_of(&cell, replacement), before, "{case}");
        assert_eq!(attach_requests(&cell, replacement), 0, "{case}");
        assert_eq!(cell.shard(1), named, "{case}: the shard record");
        assert_eq!(named.generation, lost.generation, "{case}");
    }
}

/// ATTACH-ENTRY compares the whole spare slot: the loop surveys a shard record with no spare and a replacement
/// whose record holds its attach event and whose listing lacks the instance, another reconciler names that same
/// replacement spare under its recorded host, and the actuation of that survey reads `Moved` and sends no attach
/// request. A step read that refused only another volume would send it.
#[test]
fn the_replacement_named_spare_after_the_survey_takes_no_attach_request() {
    let (mut cell, lost) = lost_zone();
    let replacement = recorded(&mut cell);
    let before = record_of(&cell, replacement);
    let attacher = before.events[0].host;
    let survey = cell.survey();
    assert_eq!(cell.shard(1).spare, None, "the survey reads no spare");
    let held = receipt(&cell, 1).unwrap();
    let mut peer = peer(&cell);
    let attached = peer.record_attach(replacement, attacher, before.events[0].era);
    let target = crate::failover::retire::Target::of(&lost.record);
    let named = peer.add_spare(shard(1), target, &attached.unwrap());
    assert!(named.is_ok(), "{named:?}");
    let now = cell.shard(1);
    assert_eq!(now.spare, Some((replacement, attacher)));
    assert_eq!(
        receipt(&cell, 1),
        Some(held),
        "the naming leaves the receipt"
    );
    let recorded = record_of(&cell, replacement);
    let outcomes = cell.actuate(&survey);
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Wait(Reason::Moved))
    );
    assert_eq!(replaced(&outcomes), []);
    assert_eq!(attach_requests(&cell, replacement), 0);
    assert_eq!(record_of(&cell, replacement), recorded);
    assert_eq!(cell.shard(1), now, "the peer's spare stays");
}

/// Shards 1 and 3 share an owner. Each has a created replacement ahead of its attach record. When `superseded` is
/// true, `other` identifies an in-use spare on the shared owner. The zone's other host drains, so the owner alone
/// can attach the replacements. The owner reports 63 of 64 attachment slots used and the census owes its standby
/// entry one more, so the plan gives neither replacement a host.
struct OneSlot {
    cell: Cell,
    owner: Host,
    first: VolumeId,
    second: VolumeId,
    other: Option<VolumeId>,
}

fn gauge(used: u64) -> crate::failover::report::Gauge {
    crate::failover::report::Gauge::known(used, 64)
}

/// Each `Replace` step of `survey`'s plan, as its shard number and host.
fn replace_hosts(survey: &Survey) -> Vec<(u32, Option<Host>)> {
    let replace = |step: &Step| match *step {
        Step::Replace { shard, host, .. } => Some((shard.get(), host)),
        _ => None,
    };
    survey.plan().steps.iter().filter_map(replace).collect()
}

/// The host, verdict and effect of shard `number`'s `Replace` step among `outcomes`.
fn replace_step(outcomes: &[Outcome], number: u32) -> (Option<Host>, Verdict, Option<Replaced>) {
    let found = outcomes.iter().find(
        |outcome| matches!(outcome.step, Step::Replace { shard: at, .. } if at == shard(number)),
    );
    let outcome = found.unwrap_or_else(|| panic!("no step of shard {number}: {outcomes:?}"));
    let Step::Replace { host, .. } = outcome.step else {
        unreachable!("the step found is a `Replace`");
    };
    (host, outcome.verdict, outcome.replaced)
}

fn one_slot(superseded: bool) -> OneSlot {
    one_slot_under(superseded, super::config::config_of(8))
}

fn one_slot_under(superseded: bool, mut config: ZoneConfig) -> OneSlot {
    config.replacements_inflight_max = 2;
    let mut cell = Cell::with(2, 3, true, config.validate().unwrap());
    cell.run_until(200, Cell::designated);
    cell.fixture.waiting = false;
    let before = [cell.shard(1), cell.shard(3)];
    let owner = before[0].owner;
    assert_eq!(before[1].owner, owner);
    let layout = crate::failover::sim::layout();
    for lost in &before {
        open_with(&mut cell, lost, layout, true);
        cell.fixture.world.volume(lost.active, error());
    }
    cell.fixture.headroom.attachments = gauge(63);
    let first = created(&mut cell);
    let other = superseded.then(|| {
        let other = own_spare_on(&cell, owner);
        cell.fixture.world.volume(other, in_use());
        other
    });
    let made = |cell: &Cell| receipt(cell, 3).and_then(|held| held.phase.volume());
    for _ in 0..40 {
        if made(&cell).is_some() {
            break;
        }
        cell.tick();
    }
    let second = made(&cell).expect("shard 3's created volume");
    for volume in [first, second] {
        assert!(record_of(&cell, volume).events.is_empty(), "{volume:?}");
    }
    let peer_host = (1..=cell.fixture.hosts)
        .map(crate::failover::sim::host)
        .find(|host| *host != owner);
    cell.drain(peer_host.unwrap());
    let full = cell.survey();
    assert_eq!(
        replace_hosts(&full),
        [(1, None), (3, None)],
        "the census owes the owner's one free slot"
    );
    OneSlot {
        cell,
        owner,
        first,
        second,
        other,
    }
}

/// The hosts of `volume`'s recorded attach events, in order.
fn attachers(cell: &Cell, volume: VolumeId) -> Vec<Host> {
    let events = record_of(cell, volume).events;
    events.iter().map(|event| event.host).collect()
}

/// Another reconciler retires shard 1's named spare `other`, which leaves the shard record with no spare.
fn clear_spare(cell: &Cell, other: VolumeId) {
    use crate::failover::retire::{Retirement, Role, Target, Trigger};
    let target = Target::of(&cell.shard(1));
    let request =
        Retirement::new(shard(1), other, Role::Spare, target, Trigger::VolumeState).unwrap();
    let cleared = peer(cell).retire_spare(shard(1), &request);
    assert!(cleared.is_ok(), "{cleared:?}");
    assert_eq!(cell.shard(1).spare, None);
}

/// REPLACE beside ATTACH-ENTRY: with one attachment slot free on the owner, shard 1's step raises `Spare` with no
/// attach record, and shard 3's step names the owner and writes its attach record there: the replacement that
/// takes no attach leaves the slot. A plan that charged shard 1's choice would give shard 3 no host.
#[test]
fn a_replacement_another_spare_supersedes_leaves_its_host_s_attachment_slot_to_the_next_shard() {
    let OneSlot {
        mut cell,
        owner,
        first,
        second,
        ..
    } = one_slot(true);
    cell.fixture.headroom.attachments = gauge(62);
    let (survey, outcomes) = cell.tick();
    assert_eq!(replace_hosts(&survey), [(1, Some(owner)), (3, Some(owner))]);
    assert_eq!(
        replace_step(&outcomes, 1),
        (Some(owner), Verdict::Alarm(Reason::Spare), None),
        "shard 1"
    );
    assert_eq!(
        replace_step(&outcomes, 3),
        (Some(owner), Verdict::Advance, Some(Replaced::Recorded)),
        "shard 3"
    );
    assert!(record_of(&cell, first).events.is_empty());
    assert_eq!(attachers(&cell, second), [owner]);
    assert_eq!(attach_requests(&cell, first), 0);
}

/// ATTACH-ENTRY on the survey's read, with the surveyed spare cleared ahead of the actuation: the survey reads
/// shard 1's other spare, and another reconciler retires that spare before the actuation or leaves it. Either way
/// shard 1's step raises `Spare` and writes no attach event, and shard 3's step writes the one attach record on
/// the owner.
#[test]
fn a_surveyed_spare_cleared_ahead_of_the_actuation_raises_spare_and_writes_no_attach_event() {
    for cleared in [false, true] {
        let OneSlot {
            mut cell,
            owner,
            first,
            second,
            other,
        } = one_slot(true);
        cell.fixture.headroom.attachments = gauge(62);
        let survey = cell.survey();
        assert_eq!(
            replace_hosts(&survey),
            [(1, Some(owner)), (3, Some(owner))],
            "cleared {cleared}"
        );
        if cleared {
            clear_spare(&cell, other.unwrap());
        }
        let outcomes = cell.actuate(&survey);
        assert_eq!(
            replace_step(&outcomes, 1),
            (Some(owner), Verdict::Alarm(Reason::Spare), None),
            "cleared {cleared}: shard 1"
        );
        assert_eq!(
            replace_step(&outcomes, 3),
            (Some(owner), Verdict::Advance, Some(Replaced::Recorded)),
            "cleared {cleared}: shard 3"
        );
        assert!(record_of(&cell, first).events.is_empty(), "{cleared}");
        assert_eq!(attach_requests(&cell, first), 0, "cleared {cleared}");
        assert_eq!(attachers(&cell, second), [owner], "cleared {cleared}");
    }
}

/// `replace_host_of` panics when `survey`'s plan holds no `Replace` step of shard `number`.
fn replace_host_of(survey: &Survey, number: u32) -> Option<Host> {
    let hosts = replace_hosts(survey);
    let found = hosts.iter().find(|(shard, _)| *shard == number);
    found
        .unwrap_or_else(|| panic!("no step of shard {number}: {hosts:?}"))
        .1
}

fn survey_listing(
    cell: &mut Cell,
    host: Host,
    (number, volume): (u32, VolumeId),
    role: crate::failover::report::RecordedRole,
) -> Survey {
    let listed = VolumeEntry {
        shard: shard(number),
        ..crate::failover::report::tests::bare(volume.as_str(), role)
    };
    cell.survey_of(|at| match crate::failover::sim::host(at) == host {
        true => vec![listed],
        false => Vec::new(),
    })
}

fn one_slot_recorded() -> OneSlot {
    let mut zone = one_slot(false);
    zone.cell.fixture.headroom.attachments = gauge(62);
    let (survey, outcomes) = zone.cell.tick();
    let owner = Some(zone.owner);
    assert_eq!(replace_hosts(&survey), [(1, owner), (3, None)]);
    assert_eq!(
        replace_step(&outcomes, 1),
        (owner, Verdict::Advance, Some(Replaced::Recorded))
    );
    assert_eq!(attach_requests(&zone.cell, zone.first), 0);
    zone
}

#[test]
fn a_recorded_replacement_owes_its_host_one_attachment_slot_on_the_next_tick() {
    let OneSlot {
        mut cell,
        owner,
        second,
        ..
    } = one_slot_recorded();
    let (survey, outcomes) = cell.tick();
    assert_eq!(replace_hosts(&survey), [(1, Some(owner)), (3, None)]);
    let requested = Replaced::Requested(AttachReply::Accepted);
    assert_eq!(
        replace_step(&outcomes, 1),
        (Some(owner), Verdict::Advance, Some(requested))
    );
    assert_eq!(
        replace_step(&outcomes, 3),
        (None, Verdict::Wait(Reason::NoCandidate), None)
    );
    assert!(record_of(&cell, second).events.is_empty());
    assert_eq!(attach_requests(&cell, second), 0);
    cell.fixture.headroom.attachments = gauge(61);
    let roomier = cell.survey();
    assert_eq!(
        replace_hosts(&roomier),
        [(1, Some(owner)), (3, Some(owner))],
        "the debt takes one slot"
    );
}

struct Exposed {
    cell: Cell,
    attacher: Host,
    replacement: VolumeId,
}

/// The shards `survey`'s plan reserves for `host`.
fn reserved_on(survey: &Survey, host: Host) -> Vec<u32> {
    let on_host = |step: &Step| match *step {
        Step::Reserve {
            shard, host: at, ..
        } if at == host => Some(shard.get()),
        _ => None,
    };
    survey.plan().steps.iter().filter_map(on_host).collect()
}

fn exposed_beside_a_debt() -> Exposed {
    let mut cell = Cell::new(4, 3);
    cell.run_until(200, Cell::designated);
    let (lost, exposed) = (cell.shard(1), cell.shard(2));
    let attacher = lost.owner;
    let standby = exposed.standby.unwrap();
    assert!(standby != attacher && exposed.owner != attacher);
    cell.fixture.world.volume(lost.active, error());
    let mut replacement = None;
    for _ in 0..60 {
        let (_, outcomes) = cell.tick();
        if effects(&outcomes).contains(&Replaced::Recorded) {
            replacement = receipt(&cell, 1).and_then(|held| held.phase.volume());
            break;
        }
    }
    let replacement = replacement.expect("shard 1's attach record");
    assert_eq!(attachers(&cell, replacement), [attacher]);
    assert_eq!(attach_requests(&cell, replacement), 0);
    cell.lose(standby.get());
    cell.fixture.headroom.attachments = gauge(63);
    let mut full = cell.survey();
    for _ in 0..20 {
        if state_of(full.plan(), 2).1 != Some(Blocker::LossUnconfirmed) {
            break;
        }
        cell.now_us += 10 * S;
        full = cell.survey();
    }
    assert_eq!(
        state_of(full.plan(), 2),
        (ShardState::NoCandidate, Some(Blocker::Headroom))
    );
    assert_eq!(reserved_on(&full, attacher), [0; 0]);
    Exposed {
        cell,
        attacher,
        replacement,
    }
}

#[test]
fn a_recorded_replacement_s_attachment_slot_goes_to_no_standby_reservation() {
    let Exposed {
        mut cell, attacher, ..
    } = exposed_beside_a_debt();
    cell.fixture.headroom.attachments = gauge(62);
    let roomier = cell.survey();
    assert_eq!(
        reserved_on(&roomier, attacher),
        [2],
        "the debt takes one slot"
    );
}

/// ATTACH-DEBT beside HEADROOM's waiver: the host of a recorded replacement also holds a live attach of shard 2's
/// active volume, so its standby admission needs no new attach. While the debt charges the host, the admission
/// passes only where the gauge leaves a slot for the debt, and one more for the live attach unless the host's report
/// lists shard 2 in the standby role on that volume, which shows the gauge counts it. Once two reports of the host
/// have listed the replacement's volume the debt has ended, and the host passes with every slot used, with or
/// without the standby entry (HEADROOM).
#[test]
fn a_standby_s_live_attach_is_admitted_beside_a_debt_only_where_the_gauge_holds_both() {
    use crate::failover::report::RecordedRole;
    let Exposed {
        mut cell,
        attacher,
        replacement,
    } = exposed_beside_a_debt();
    let active = cell.shard(2).active;
    plant_volume(&cell, 2, |held| {
        let era = crate::failover::records::ERA;
        held.push(EventKind::Attach, attacher, era).unwrap();
    });
    let standby = VolumeEntry {
        shard: shard(2),
        ..crate::failover::report::tests::bare(active.as_str(), RecordedRole::Standby)
    };
    let created = VolumeEntry {
        shard: shard(1),
        ..crate::failover::report::tests::bare(replacement.as_str(), RecordedRole::Unrecorded)
    };
    let mut survey_at = |used: u64, entries: &[VolumeEntry]| {
        cell.fixture.headroom.attachments = gauge(used);
        cell.survey_of(|at| match crate::failover::sim::host(at) == attacher {
            true => entries.to_vec(),
            false => Vec::new(),
        })
    };
    let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
    let listed = core::slice::from_ref(&standby);
    for (used, entries, admitted, row) in [
        (64, &[][..], false, "no slot is free"),
        (64, listed, false, "the gauge counts the attach alone"),
        (63, listed, true, "the free slot is the debt's"),
        (
            63,
            &[][..],
            false,
            "one slot short of the attach and the debt",
        ),
        (62, &[][..], true, "a slot each for the attach and the debt"),
    ] {
        let survey = survey_at(used, entries);
        let reserved = reserved_on(&survey, attacher);
        match admitted {
            true => assert_eq!(reserved, [2], "{row}"),
            false => {
                assert_eq!(reserved, [0; 0], "{row}");
                assert_eq!(state_of(survey.plan(), 2), refused, "{row}");
            }
        }
    }
    let both = [standby, created];
    let first = survey_at(64, &both);
    assert_eq!(reserved_on(&first, attacher), [0; 0], "the first report");
    let counted = survey_at(64, &both);
    assert_eq!(
        reserved_on(&counted, attacher),
        [2],
        "the gauge counts both"
    );
    let unowed = survey_at(64, &[]);
    assert_eq!(
        reserved_on(&unowed, attacher),
        [2],
        "no debt charges the host"
    );
}

fn detach_event(cell: &Cell, volume: VolumeId, host: Host) {
    let mut client = reconciler_client(cell.store());
    let read = client.read::<VolumeRecord>(Key::Volume(volume)).unwrap();
    let mut detached = read.value().clone();
    let era = detached.events[0].era;
    detached.push(EventKind::Detach, host, era).unwrap();
    client.replace(&read, detached).unwrap();
    assert!(record_of(cell, volume).state < VolumeState::Retired);
}

fn listed_twice(
    cell: &mut Cell,
    host: Host,
    entry: (u32, VolumeId),
    role: crate::failover::report::RecordedRole,
) -> [Survey; 2] {
    let first = survey_listing(cell, host, entry, role);
    [first, survey_listing(cell, host, entry, role)]
}

const TICK: u64 = 10 * S;

fn surveys_until_free(cell: &mut Cell, owner: Host) -> u64 {
    for round in 1..=80 {
        cell.now_us += TICK;
        if replace_host_of(&cell.survey(), 3) == Some(owner) {
            return round;
        }
    }
    panic!("shard 3 takes no host within 80 surveys");
}

fn requested(cell: &mut Cell) {
    let (_, outcomes) = cell.tick();
    let requested = Replaced::Requested(AttachReply::Accepted);
    assert_eq!(replace_step(&outcomes, 1).2, Some(requested));
}

/// The step of shard 1 alone, actuated from a survey at the cell's time.
fn step_of_shard_1(cell: &mut Cell) -> (Option<Host>, Verdict, Option<Replaced>) {
    let mut survey = cell.survey();
    let plan = &mut survey.edit().plan;
    plan.steps.retain(|step| step.shard() == shard(1));
    replace_step(&cell.actuate(&survey), 1)
}

fn attachments_of(cell: &mut Cell, volume: VolumeId) -> &mut Vec<String> {
    let rows = cell.fixture.world.volumes.iter_mut();
    let row = rows.into_iter().find(|row| row.volume == volume);
    &mut row.expect("the volume's row").attachments
}

#[test]
fn the_later_of_two_writes_of_an_attach_record_starts_its_debt() {
    use crate::failover::sim::host;
    use crate::failover::zone_loop::plan::Debts;
    let volume = VolumeId::new("vol-0a").unwrap();
    let (first, second) = (host(1), host(2));
    let owed = |debts: &Debts, now_us: u64| {
        let by_host = debts.by_host(now_us, 100);
        [first, second].map(|host| by_host.get(&host).copied().unwrap_or_default())
    };
    let mut debts = Debts::default();
    debts.owe(volume, (shard(1), first), 5);
    debts.owe(volume, (shard(1), first), 50);
    assert_eq!(owed(&debts, 149), [1, 0]);
    assert_eq!(
        owed(&debts, 150),
        [0, 0],
        "the bound counts from the later write"
    );
    debts.owe(volume, (shard(1), first), 20);
    assert_eq!(owed(&debts, 149), [1, 0], "an earlier start");
    debts.owe(volume, (shard(1), first), 160);
    assert_eq!(owed(&debts, 259), [1, 0], "a write behind the bound");
    assert_eq!(owed(&debts, 260), [0, 0]);
    debts.owe(volume, (shard(1), second), 120);
    assert_eq!(owed(&debts, 219), [0, 1], "another host's record");
    assert_eq!(owed(&debts, 220), [0, 0]);
}

#[test]
fn an_attach_record_this_loop_wrote_owes_the_slot_while_a_survey_leaves_its_shard_unread() {
    let OneSlot {
        mut cell, owner, ..
    } = one_slot_recorded();
    list_shard_1(&mut cell, false);
    assert_eq!(replace_hosts(&cell.survey()), [(3, None)], "omitted");
    cell.fixture.headroom.attachments = gauge(61);
    assert_eq!(replace_hosts(&cell.survey()), [(3, Some(owner))]);
    cell.fixture.headroom.attachments = gauge(62);
    list_shard_1(&mut cell, true);
    cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
    let unread = cell.survey();
    assert_eq!(replace_host_of(&unread, 3), None, "a failed read");
    cell.fixture.headroom.attachments = gauge(61);
    let roomier = cell.survey();
    cell.faults.borrow_mut().unread = None;
    assert_eq!(replace_host_of(&roomier, 3), Some(owner));
}

#[test]
fn an_attach_record_write_that_returns_an_error_starts_its_debt_at_the_write() {
    for commit in [false, true] {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot(false);
        // Past the loop's first `debt_max_us` no restart read is made, so the survey that omits shard 1 reads
        // no record of it.
        let aged_us = super::observe::START + cell.bounds.config().debt_max_us;
        while cell.now_us < aged_us {
            cell.tick();
        }
        cell.fixture.headroom.attachments = gauge(62);
        cell.fault_next(Arm::Timeout { commit });
        let (_, outcomes) = cell.tick();
        let unknown = Verdict::Wait(Reason::Unknown);
        assert_eq!(replace_step(&outcomes, 1), (Some(owner), unknown, None));
        assert_eq!(attachers(&cell, first).len(), usize::from(commit));
        list_shard_1(&mut cell, false);
        let omitted = cell.survey();
        assert_eq!(replace_hosts(&omitted), [(3, None)], "{commit}");
        let max_us = cell.bounds.config().debt_max_us;
        let charged = cell.zone.survey.debts.by_host(cell.now_us, max_us);
        assert_eq!(charged.into_iter().collect::<Vec<_>>(), [(owner, 1)]);
        if commit {
            list_shard_1(&mut cell, true);
            let read = cell.survey();
            assert_eq!(replace_hosts(&read), [(1, Some(owner)), (3, None)]);
            list_shard_1(&mut cell, false);
            assert_eq!(replace_hosts(&cell.survey()), [(3, None)]);
        }
    }
}

#[test]
fn an_attach_record_write_that_returns_an_error_and_commits_owes_its_slot_debt_max_us_from_the_write()
 {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot(false);
    cell.restart();
    let started_us = cell.now_us;
    let max_us = cell.bounds.config().debt_max_us;
    assert_eq!(max_us, 900 * S);
    let written_us = started_us + 880 * S;
    while cell.now_us < written_us {
        cell.survey();
        cell.now_us += TICK;
    }
    cell.fixture.headroom.attachments = gauge(62);
    cell.fault_next(Arm::Timeout { commit: true });
    let (_, outcomes) = cell.tick();
    let unknown = Verdict::Wait(Reason::Unknown);
    assert_eq!(replace_step(&outcomes, 1), (Some(owner), unknown, None));
    assert_eq!(attachers(&cell, first), [owner]);
    let instance = super::directory::instance(owner.get());
    cell.fixture.world.attach(first, instance);
    list_shard_1(&mut cell, false);
    let charged = |cell: &Cell| {
        let debts = cell.zone.survey.debts.by_host(cell.now_us, max_us);
        debts.into_iter().collect::<Vec<_>>()
    };
    while cell.now_us < written_us + max_us {
        let owed = cell.survey();
        let behind_s = (cell.now_us - started_us) / S;
        assert_eq!(charged(&cell), [(owner, 1)], "{behind_s} s");
        assert_eq!(replace_hosts(&owed), [(3, None)], "{behind_s} s");
        cell.now_us += TICK;
    }
    assert_eq!(cell.now_us, written_us + max_us);
    let free = cell.survey();
    assert_eq!(charged(&cell), [(owner, 0); 0]);
    assert_eq!(replace_hosts(&free), [(3, Some(owner))]);
}

fn charged_hosts(cell: &Cell) -> Vec<(Host, u64)> {
    let max_us = cell.bounds.config().debt_max_us;
    let debts = cell.zone.survey.debts.by_host(cell.now_us, max_us);
    debts.into_iter().collect()
}

/// After shard 1's attach record write times out without committing, its volume's debt charges the owner. The
/// owner's one slot beyond its census reservation goes to shard 1's retry, and shard 3's replacement waits.
#[test]
fn a_lost_attach_record_write_s_debt_leaves_its_own_retry_the_host_s_one_slot() {
    let OneSlot {
        mut cell,
        owner,
        first,
        second,
        ..
    } = one_slot(false);
    cell.fixture.headroom.attachments = gauge(62);
    cell.fault_next(Arm::Timeout { commit: false });
    let (_, outcomes) = cell.tick();
    let unknown = Verdict::Wait(Reason::Unknown);
    assert_eq!(replace_step(&outcomes, 1), (Some(owner), unknown, None));
    assert_eq!(attachers(&cell, first), [], "the write is lost");
    assert_eq!(charged_hosts(&cell), [(owner, 1)]);
    let (retry, outcomes) = cell.tick();
    assert!(!cell.zone.survey.debts.unread());
    assert_eq!(replace_hosts(&retry), [(1, Some(owner)), (3, None)]);
    let recorded = (Some(owner), Verdict::Advance, Some(Replaced::Recorded));
    assert_eq!(replace_step(&outcomes, 1), recorded);
    assert_eq!(attachers(&cell, first), [owner]);
    let waiting = (None, Verdict::Wait(Reason::NoCandidate), None);
    assert_eq!(replace_step(&outcomes, 3), waiting);
    assert_eq!(charged_hosts(&cell), [(owner, 1)], "one debt a volume");
    let (_, outcomes) = cell.tick();
    let requested = Replaced::Requested(AttachReply::Accepted);
    assert_eq!(
        replace_step(&outcomes, 1),
        (Some(owner), Verdict::Advance, Some(requested))
    );
    assert_eq!(replace_step(&outcomes, 3), waiting);
    assert_eq!(attachers(&cell, second), []);
}

/// Shard 3's attach record write times out without committing, so its volume's debt charges the owner. With one
/// slot beyond the owner's census reservation, the plan places shard 3's replacement there and gives shard 1's
/// no host. With two such slots it places both.
#[test]
fn a_volume_s_own_debt_holds_every_replacement_but_its_own_off_its_host_s_slot() {
    let OneSlot {
        mut cell,
        owner,
        first,
        second,
        ..
    } = one_slot(false);
    cell.fixture.headroom.attachments = gauge(61);
    let mut roomy = cell.survey();
    let both = [(1, Some(owner)), (3, Some(owner))];
    assert_eq!(replace_hosts(&roomy), both);
    let plan = &mut roomy.edit().plan;
    plan.steps.retain(|step| step.shard() == shard(3));
    cell.fault_next(Arm::Timeout { commit: false });
    let outcomes = cell.actuate(&roomy);
    let unknown = Verdict::Wait(Reason::Unknown);
    assert_eq!(replace_step(&outcomes, 3), (Some(owner), unknown, None));
    for volume in [first, second] {
        assert_eq!(attachers(&cell, volume), [], "{volume:?}");
    }
    assert_eq!(charged_hosts(&cell), [(owner, 1)]);
    cell.fixture.headroom.attachments = gauge(62);
    let one = cell.survey();
    assert_eq!(
        replace_hosts(&one),
        [(1, None), (3, Some(owner))],
        "the one slot goes to the debt's own volume"
    );
    cell.fixture.headroom.attachments = gauge(61);
    assert_eq!(replace_hosts(&cell.survey()), both, "one slot more");
}

/// Placement discounts a volume's own debt for one retry. After shard 3's attach record write times out without
/// committing on two consecutive ticks, placement charges shard 3's debt even for shard 3, and the owner's slot goes
/// to shard 1 once two listings a settle time apart omit the instance.
#[test]
fn a_second_lost_attach_record_write_leaves_the_slot_to_an_earlier_shard_once_its_debt_ends() {
    let OneSlot {
        mut cell,
        owner,
        first,
        second,
        ..
    } = one_slot(false);
    cell.fixture.headroom.attachments = gauge(61);
    let mut roomy = cell.survey();
    let plan = &mut roomy.edit().plan;
    plan.steps.retain(|step| step.shard() == shard(3));
    cell.fault_next(Arm::Timeout { commit: false });
    let unknown = (Some(owner), Verdict::Wait(Reason::Unknown), None);
    assert_eq!(replace_step(&cell.actuate(&roomy), 3), unknown);
    cell.now_us += TICK;
    cell.fixture.headroom.attachments = gauge(62);
    cell.fault_next(Arm::Timeout { commit: false });
    let (retry, outcomes) = cell.tick();
    assert_eq!(replace_hosts(&retry), [(1, None), (3, Some(owner))]);
    assert_eq!(replace_step(&outcomes, 3), unknown);
    assert_eq!(attachers(&cell, second), []);
    let waiting = [(1, None), (3, None)];
    let listed_us = cell.now_us;
    let settle_us = cell.bounds.config().detach_settle_us;
    let dated_us = listed_us + TICK;
    while cell.now_us < dated_us + settle_us {
        assert_eq!(replace_hosts(&cell.survey()), waiting, "{}", cell.now_us);
        assert_eq!(charged_hosts(&cell), [(owner, 1)]);
        cell.now_us += TICK;
    }
    let (freed, outcomes) = cell.tick();
    assert_eq!(replace_hosts(&freed), [(1, Some(owner)), (3, None)]);
    let recorded = (Some(owner), Verdict::Advance, Some(Replaced::Recorded));
    assert_eq!(replace_step(&outcomes, 1), recorded);
    assert_eq!(attachers(&cell, first), [owner]);
    assert_eq!(attachers(&cell, second), []);
}

/// The plan and the retry write both use shard 3's debt as of the survey.
#[test]
fn a_retry_written_behind_its_debt_s_bound_spends_the_one_leave_out_its_survey_gave() {
    let mut config = super::config::config_of(8);
    config.debt_max_us = config.detach_settle_us + TICK / 2;
    let OneSlot {
        mut cell,
        owner,
        second,
        ..
    } = one_slot_under(false, config);
    let max_us = cell.bounds.config().debt_max_us;
    cell.fixture.headroom.attachments = gauge(61);
    let mut roomy = cell.survey();
    let plan = &mut roomy.edit().plan;
    plan.steps.retain(|step| step.shard() == shard(3));
    cell.fault_next(Arm::Timeout { commit: false });
    let unknown = (Some(owner), Verdict::Wait(Reason::Unknown), None);
    assert_eq!(replace_step(&cell.actuate(&roomy), 3), unknown);
    let written_us = cell.now_us;
    cell.fixture.headroom.attachments = gauge(62);
    let retry = [(1, None), (3, Some(owner))];
    cell.now_us += TICK;
    while cell.now_us + TICK < written_us + max_us {
        assert_eq!(replace_hosts(&cell.survey()), retry, "{}", cell.now_us);
        cell.now_us += TICK;
    }
    let mut granted = cell.survey();
    assert_eq!(replace_hosts(&granted), retry);
    assert!(
        cell.now_us < written_us + max_us,
        "the survey reads the debt"
    );
    let plan = &mut granted.edit().plan;
    plan.steps.retain(|step| step.shard() == shard(3));
    cell.now_us += TICK / 2;
    assert!(cell.now_us >= written_us + max_us, "the write is past it");
    cell.fault_next(Arm::Timeout { commit: false });
    assert_eq!(replace_step(&cell.actuate(&granted), 3), unknown);
    assert_eq!(attachers(&cell, second), []);
    cell.now_us += TICK / 2;
    assert_eq!(replace_hosts(&cell.survey()), [(1, None), (3, None)]);
    assert_eq!(charged_hosts(&cell), [(owner, 1)]);
}

/// A retry whose record read fails sends no write, and the volume's debt keeps its one leave-out for the next plan.
#[test]
fn a_retry_that_sends_no_write_keeps_the_one_leave_out_for_the_next_tick() {
    let OneSlot {
        mut cell,
        owner,
        second,
        ..
    } = one_slot(false);
    cell.fixture.headroom.attachments = gauge(61);
    let mut roomy = cell.survey();
    let plan = &mut roomy.edit().plan;
    plan.steps.retain(|step| step.shard() == shard(3));
    cell.fault_next(Arm::Timeout { commit: false });
    let unknown = (Some(owner), Verdict::Wait(Reason::Unknown), None);
    assert_eq!(replace_step(&cell.actuate(&roomy), 3), unknown);
    cell.now_us += TICK;
    cell.fixture.headroom.attachments = gauge(62);
    let retry = [(1, None), (3, Some(owner))];
    let mut granted = cell.survey();
    assert_eq!(replace_hosts(&granted), retry);
    let plan = &mut granted.edit().plan;
    plan.steps.retain(|step| step.shard() == shard(3));
    let faults = cell.faults.clone();
    let unread = move || faults.borrow_mut().unread = Some(Key::Volume(second));
    cell.faults.borrow_mut().before = Some((Key::Shard(shard(3)), Box::new(unread)));
    let sent = cell.fixture.world.events().len();
    let unanswered = (Some(owner), Verdict::Wait(Reason::Store), None);
    assert_eq!(replace_step(&cell.actuate(&granted), 3), unanswered);
    assert_eq!(cell.writes_since(sent), 0, "the step sent no write");
    assert_eq!(charged_hosts(&cell), [(owner, 1)]);
    cell.faults.borrow_mut().unread = None;
    cell.now_us += TICK;
    let (kept, outcomes) = cell.tick();
    assert_eq!(replace_hosts(&kept), retry);
    let recorded = (Some(owner), Verdict::Advance, Some(Replaced::Recorded));
    assert_eq!(replace_step(&outcomes, 3), recorded);
    assert_eq!(attachers(&cell, second), [owner]);
}

fn activate(cell: &mut Cell, host: Host) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.version += 1;
    let at = listing.hosts.iter().position(|entry| entry.host == host);
    listing.hosts[at.unwrap()].state = DirectoryState::Active;
    cell.fixture.listing = Some(listing);
}

/// When a retry sends nothing, the volume's debt stays on the host named by the parked write, so a later plan
/// reserves that host's slot for the recorded attach.
#[test]
fn an_attach_record_write_that_sends_nothing_leaves_the_debt_on_the_host_a_parked_write_names() {
    for landing in ["ahead of the read", "ahead of the write"] {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot(false);
        let mut hosts = (1..=cell.fixture.hosts).map(crate::failover::sim::host);
        let peer = hosts.find(|host| *host != owner).unwrap();
        cell.fixture.headroom.attachments = gauge(61);
        let mut roomy = cell.survey();
        let plan = &mut roomy.edit().plan;
        plan.steps.retain(|step| step.shard() == shard(1));
        cell.fault_next(Arm::Hold);
        let unknown = (Some(owner), Verdict::Wait(Reason::Unknown), None);
        assert_eq!(replace_step(&cell.actuate(&roomy), 1), unknown);
        assert_eq!(
            attachers(&cell, first),
            [],
            "{landing}: the write is parked"
        );
        assert_eq!(charged_hosts(&cell), [(owner, 1)], "{landing}");
        cell.now_us += TICK;
        activate(&mut cell, peer);
        cell.drain(owner);
        let mut moved = cell.survey();
        assert_eq!(replace_host_of(&moved, 1), Some(peer), "{landing}");
        let plan = &mut moved.edit().plan;
        plan.steps.retain(|step| step.shard() == shard(1));
        let store = cell.store().clone();
        let release: Box<dyn FnOnce()> = Box::new(move || drop(store.release()));
        match landing {
            "ahead of the read" => {
                cell.faults.borrow_mut().before = Some((Key::Shard(shard(1)), release));
            }
            _ => *cell.hook.borrow_mut() = Some((Key::Volume(first), release)),
        }
        let moved_on = (Some(peer), Verdict::Wait(Reason::Moved), None);
        assert_eq!(
            replace_step(&cell.actuate(&moved), 1),
            moved_on,
            "{landing}"
        );
        assert_eq!(attachers(&cell, first), [owner], "{landing}: it committed");
        assert_eq!(charged_hosts(&cell), [(owner, 1)], "{landing}");
        cell.now_us += TICK;
        activate(&mut cell, owner);
        cell.drain(peer);
        cell.fixture.headroom.attachments = gauge(62);
        cell.faults.borrow_mut().unread = Some(Key::Replacement(shard(1)));
        let unread = cell.survey();
        assert_eq!(replace_host_of(&unread, 3), None, "{landing}");
    }
}

/// An attach record write that returns `Refusal::Unsent` preserves the host's debt charge and the set of unread due volumes.
/// On the debt's host the volume keeps its one retry for the next plan.
#[test]
fn an_unsent_attach_record_write_keeps_the_volume_s_one_retry() {
    let OneSlot {
        mut cell,
        owner,
        second,
        ..
    } = one_slot(false);
    cell.fixture.headroom.attachments = gauge(61);
    let mut roomy = cell.survey();
    let plan = &mut roomy.edit().plan;
    plan.steps.retain(|step| step.shard() == shard(3));
    cell.fault_next(Arm::Timeout { commit: false });
    let unknown = (Some(owner), Verdict::Wait(Reason::Unknown), None);
    assert_eq!(replace_step(&cell.actuate(&roomy), 3), unknown);
    cell.now_us += TICK;
    cell.fixture.headroom.attachments = gauge(62);
    let retry = [(1, None), (3, Some(owner))];
    let mut granted = cell.survey();
    assert_eq!(replace_hosts(&granted), retry);
    let plan = &mut granted.edit().plan;
    plan.steps.retain(|step| step.shard() == shard(3));
    let due = cell.zone.survey.unread.clone();
    cell.fault_next(Arm::Unsent);
    let step = replace_step(&cell.actuate(&granted), 3);
    assert_eq!(attachers(&cell, second), [], "the store holds no event");
    assert_eq!(charged_hosts(&cell), [(owner, 1)]);
    let due_behind = cell.zone.survey.unread.clone();
    cell.now_us += TICK;
    let (kept, outcomes) = cell.tick();
    assert_eq!(replace_hosts(&kept), retry, "the retry stands");
    let recorded = (Some(owner), Verdict::Advance, Some(Replaced::Recorded));
    assert_eq!(replace_step(&outcomes, 3), recorded);
    assert_eq!(attachers(&cell, second), [owner]);
    assert_eq!(due_behind, due, "the due volumes");
    let unsent = (Some(owner), Verdict::Wait(Reason::Store), None);
    assert_eq!(step, unsent, "the step waits on the store");
}

/// An attach record write that returns `Refusal::Unsent` on another host leaves the debt on its first host.
/// After the parked write commits, a survey that cannot read shard 1's replacement record still reserves the
/// original host's one slot for shard 1.
#[test]
fn an_unsent_attach_record_write_leaves_the_debt_on_the_host_a_parked_write_names() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot(false);
    let mut hosts = (1..=cell.fixture.hosts).map(crate::failover::sim::host);
    let peer = hosts.find(|host| *host != owner).unwrap();
    cell.fixture.headroom.attachments = gauge(61);
    let mut roomy = cell.survey();
    let plan = &mut roomy.edit().plan;
    plan.steps.retain(|step| step.shard() == shard(1));
    cell.fault_next(Arm::Hold);
    let unknown = (Some(owner), Verdict::Wait(Reason::Unknown), None);
    assert_eq!(replace_step(&cell.actuate(&roomy), 1), unknown);
    assert_eq!(charged_hosts(&cell), [(owner, 1)]);
    cell.now_us += TICK;
    activate(&mut cell, peer);
    cell.drain(owner);
    let mut moved = cell.survey();
    assert_eq!(replace_host_of(&moved, 1), Some(peer));
    let plan = &mut moved.edit().plan;
    plan.steps.retain(|step| step.shard() == shard(1));
    let due = cell.zone.survey.unread.clone();
    cell.fault_next(Arm::Unsent);
    let step = replace_step(&cell.actuate(&moved), 1);
    assert_eq!(attachers(&cell, first), [], "the first write is parked");
    assert_eq!(charged_hosts(&cell), [(owner, 1)], "the debt's host");
    assert_eq!(cell.zone.survey.unread, due, "the due volumes");
    drop(cell.store().release());
    assert_eq!(attachers(&cell, first), [owner], "the parked write");
    cell.now_us += TICK;
    activate(&mut cell, owner);
    cell.drain(peer);
    cell.fixture.headroom.attachments = gauge(62);
    cell.faults.borrow_mut().unread = Some(Key::Replacement(shard(1)));
    let unread = cell.survey();
    assert_eq!(replace_host_of(&unread, 3), None, "the owner's slot");
    let unsent = (Some(peer), Verdict::Wait(Reason::Store), None);
    assert_eq!(step, unsent, "the step waits on the store");
}

/// A write whose answer leaves an earlier write's commit open keeps its volume due until a survey reads the
/// record. The owner's pending attach write for shard 1 commits after a restart, and the new loop's write for
/// the peer answers `Conflict` or a refused condition. With shard 1 omitted and the volume's layout tag gone,
/// the next survey reads the record by the due mark and charges the owner, so shard 3 waits for the owner's slot.
#[test]
fn a_restarted_loop_s_attach_record_write_that_meets_an_earlier_commit_keeps_its_volume_due() {
    for landing in ["ahead of the read", "ahead of the write"] {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot(false);
        let mut hosts = (1..=cell.fixture.hosts).map(crate::failover::sim::host);
        let peer = hosts.find(|host| *host != owner).unwrap();
        cell.fixture.headroom.attachments = gauge(61);
        let mut roomy = cell.survey();
        let plan = &mut roomy.edit().plan;
        plan.steps.retain(|step| step.shard() == shard(1));
        cell.fault_next(Arm::Hold);
        let unknown = (Some(owner), Verdict::Wait(Reason::Unknown), None);
        assert_eq!(replace_step(&cell.actuate(&roomy), 1), unknown);
        assert_eq!(
            attachers(&cell, first),
            [],
            "{landing}: the write is parked"
        );
        cell.restart();
        activate(&mut cell, peer);
        cell.drain(owner);
        let mut moved = first_planned(&mut cell);
        assert_eq!(charged_hosts(&cell), [], "{landing}: a new loop's debts");
        assert_eq!(replace_host_of(&moved, 1), Some(peer), "{landing}");
        let plan = &mut moved.edit().plan;
        plan.steps.retain(|step| step.shard() == shard(1));
        let store = cell.store().clone();
        let release: Box<dyn FnOnce()> = Box::new(move || drop(store.release()));
        match landing {
            "ahead of the read" => {
                cell.faults.borrow_mut().before = Some((Key::Shard(shard(1)), release));
            }
            _ => *cell.hook.borrow_mut() = Some((Key::Volume(first), release)),
        }
        let sent = cell.fixture.world.events().len();
        let moved_on = (Some(peer), Verdict::Wait(Reason::Moved), None);
        assert_eq!(
            replace_step(&cell.actuate(&moved), 1),
            moved_on,
            "{landing}"
        );
        let refused = usize::from(landing == "ahead of the write");
        assert_eq!(cell.writes_since(sent), refused, "{landing}: its writes");
        assert_eq!(attachers(&cell, first), [owner], "{landing}: it committed");
        assert_eq!(charged_hosts(&cell), [], "{landing}: the answer's debts");
        cell.now_us += TICK;
        activate(&mut cell, owner);
        cell.drain(peer);
        list_shard_1(&mut cell, false);
        cell.fixture.world.shape(first, UNITS, None);
        cell.fixture.headroom.attachments = gauge(62);
        let (omitted, reads) = survey_reads(&mut cell);
        assert!(reads.contains(&Key::Volume(first)), "{landing}: {reads:?}");
        assert_eq!(charged_hosts(&cell), [(owner, 1)], "{landing}");
        assert_eq!(replace_hosts(&omitted), [(3, None)], "{landing}");
        cell.fixture.headroom.attachments = gauge(61);
        let roomier = cell.survey();
        assert_eq!(replace_hosts(&roomier), [(3, Some(owner))], "{landing}");
    }
}

/// While the restart read is owed, both replacements wait for a host, the retry of the volume whose debt charges
/// the owner included. When the survey reads the tagged volume's record at attachment gauge 62, the plan assigns
/// the owner's slot to that retry.
#[test]
fn a_volume_s_own_debt_gives_its_retry_no_host_while_the_restart_read_is_owed() {
    let OneSlot {
        mut cell, owner, ..
    } = one_slot(false);
    cell.restart();
    assert_eq!(
        replace_hosts(&first_planned(&mut cell)),
        [(1, None), (3, None)]
    );
    cell.fixture.headroom.attachments = gauge(62);
    cell.fault_next(Arm::Timeout { commit: false });
    let (_, outcomes) = cell.tick();
    let unknown = Verdict::Wait(Reason::Unknown);
    assert_eq!(replace_step(&outcomes, 1), (Some(owner), unknown, None));
    assert_eq!(charged_hosts(&cell), [(owner, 1)]);
    let stray = tagged_volume(&mut cell, "vol-0e", None);
    cell.faults.borrow_mut().unread = Some(Key::Volume(stray));
    cell.fixture.headroom.attachments = gauge(40);
    let owed = cell.survey();
    assert!(cell.zone.survey.debts.unread());
    assert_eq!(replace_hosts(&owed), [(1, None), (3, None)]);
    cell.faults.borrow_mut().unread = None;
    cell.fixture.headroom.attachments = gauge(62);
    let read = cell.survey();
    assert!(!cell.zone.survey.debts.unread());
    assert_eq!(replace_hosts(&read), [(1, Some(owner)), (3, None)]);
}

#[test]
fn an_attach_record_another_reconciler_wrote_owes_the_slot_from_the_survey_that_reads_it() {
    let era = crate::failover::records::ERA;
    for unused in [true, false] {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot(false);
        cell.fixture.headroom.attachments = gauge(62);
        peer(&cell).record_attach(first, owner, era).unwrap();
        if !unused {
            detach_event(&cell, first, owner);
        }
        let third = if unused { None } else { Some(owner) };
        let surveyed = cell.survey();
        assert_eq!(replace_hosts(&surveyed), [(1, Some(owner)), (3, third)]);
        list_shard_1(&mut cell, false);
        assert_eq!(replace_hosts(&cell.survey()), [(3, third)], "{unused}");
        cell.fixture.headroom.attachments = gauge(61);
        assert_eq!(replace_hosts(&cell.survey()), [(3, Some(owner))]);
    }
}

#[test]
fn a_debt_stands_on_the_first_listing_behind_a_detach_event_of_its_record() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    detach_event(&cell, first, owner);
    cell.now_us += TICK;
    assert_eq!(replace_host_of(&cell.survey(), 3), None);
}

#[test]
fn a_debt_ends_on_the_second_report_of_one_boot_that_lists_its_volume_under_a_known_gauge() {
    use crate::failover::report::{Gauge, RecordedRole};
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    requested(&mut cell);
    let held = [(1, Some(owner)), (3, None)];
    let free = [(1, Some(owner)), (3, Some(owner))];
    let role = RecordedRole::Unrecorded;
    cell.fixture.headroom.attachments = Gauge::Unavailable;
    listed_twice(&mut cell, owner, (1, first), role);
    cell.fixture.headroom.attachments = gauge(62);
    assert_eq!(replace_hosts(&cell.survey()), held, "an unavailable gauge");
    let active = cell.shard(1).active;
    for wrong in listed_twice(&mut cell, owner, (1, active), role) {
        assert_eq!(replace_hosts(&wrong), held, "another volume of the shard");
    }
    let peer_host = (1..=cell.fixture.hosts)
        .map(crate::failover::sim::host)
        .find(|host| *host != owner)
        .unwrap();
    for wrong in listed_twice(&mut cell, peer_host, (1, first), role) {
        assert_eq!(replace_hosts(&wrong), held, "another host's report");
    }
    let once = survey_listing(&mut cell, owner, (1, first), role);
    assert_eq!(replace_hosts(&once), held, "the first report");
    cell.silent.push(owner.get());
    let reread = cell.survey();
    cell.silent.pop();
    assert_eq!(replace_hosts(&reread), held, "the same report read again");
    cell.fixture.reboot(owner.get());
    let rebooted = survey_listing(&mut cell, owner, (1, first), role);
    assert_eq!(replace_hosts(&rebooted), held, "a report of another boot");
    assert_eq!(replace_hosts(&cell.survey()), held, "no entry");
    let twice = survey_listing(&mut cell, owner, (1, first), role);
    assert_eq!(replace_hosts(&twice), free, "the boot's second report");
    let instance = super::directory::instance(owner.get());
    cell.fixture.world.detach(first, instance);
    for round in 0..3 {
        cell.now_us += TICK;
        let later = cell.survey();
        assert_eq!(
            replace_hosts(&later),
            free,
            "survey {round} behind the count"
        );
    }
}

/// The final entry of a hold on a collided or metadata-failed load lists its volume as every entry of that volume
/// does: beside a known attachment gauge, the second report of one boot that holds such an entry of the debt's
/// volume ends the debt, and the first leaves it.
#[test]
fn a_debt_ends_on_the_second_report_of_one_boot_that_holds_a_held_load_s_entry_with_no_refusal() {
    use crate::failover::report::Metadata;
    use crate::failover::report::tests::held_unrefused;
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot_recorded();
        requested(&mut cell);
        let generation = cell.shard(1).generation.get();
        let held = held_unrefused(&entry(first.as_str(), 1, generation, 1), ending);
        let listing = |cell: &mut Cell| {
            cell.survey_of(|at| match crate::failover::sim::host(at) == owner {
                true => vec![held],
                false => Vec::new(),
            })
        };
        assert_eq!(
            replace_hosts(&listing(&mut cell)),
            [(1, Some(owner)), (3, None)],
            "{ending:?}: the first report"
        );
        assert_eq!(
            replace_hosts(&listing(&mut cell)),
            [(1, Some(owner)), (3, Some(owner))],
            "{ending:?}: the boot's second report"
        );
    }
}

#[test]
fn a_named_spare_its_host_reports_owes_no_slot_on_the_surveys_behind_the_count() {
    use crate::failover::report::RecordedRole;
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    requested(&mut cell);
    let (_, outcomes) = cell.tick();
    assert_eq!(replace_step(&outcomes, 1).2, Some(Replaced::Named));
    assert_eq!(cell.shard(1).spare, Some((first, owner)));
    let held = [(1, Some(owner)), (3, None)];
    let free = [(1, Some(owner)), (3, Some(owner))];
    let role = RecordedRole::Unrecorded;
    let [once, twice] = listed_twice(&mut cell, owner, (1, first), role);
    assert_eq!(replace_hosts(&once), held);
    assert_eq!(replace_hosts(&twice), free);
    for round in 0..4 {
        let later = match round % 2 {
            0 => cell.survey(),
            _ => survey_listing(&mut cell, owner, (1, first), role),
        };
        assert_eq!(replace_hosts(&later), free, "survey {round}");
    }
    list_shard_1(&mut cell, false);
    assert_eq!(replace_hosts(&cell.survey()), [(3, Some(owner))]);
    list_shard_1(&mut cell, true);
    assert_eq!(replace_hosts(&cell.survey()), free, "listed again");
    assert_eq!(cell.shard(1).spare, Some((first, owner)));
}

#[test]
fn a_debt_ends_when_its_receipt_is_no_longer_pending() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    for _ in 0..FLIP_TICKS {
        let (survey, outcomes) = cell.tick();
        assert_eq!(replace_host_of(&survey, 3), None);
        if effects(&outcomes).contains(&Replaced::Flipped) {
            break;
        }
    }
    let flipped = cell.shard(1);
    assert_eq!((flipped.owner, flipped.active), (owner, first));
    assert_eq!(replace_hosts(&cell.survey()), [(3, Some(owner))]);
}

/// Surveys `one_slot_recorded`'s zone, its first replacement requested, through the listings that end a debt by
/// absence, once `omit` has taken the replacement's attachment to its host from the listing. A failed listing
/// counts for neither of the two listings: failed listings for longer than the settle time start no pair, and one
/// at the settle time completes none. A whole listing inside the settle time ends no debt. Returns the `Replace`
/// hosts of the survey at the second listing, a settle time behind the survey that follows the first and dates
/// it, and the hosts of a survey whose debt ended.
fn second_listing_behind(
    omit: impl FnOnce(&mut Cell, VolumeId, Host),
) -> [Vec<(u32, Option<Host>)>; 2] {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    requested(&mut cell);
    let held = [(1, Some(owner)), (3, None)];
    let free = [(1, Some(owner)), (3, Some(owner))];
    let settle_us = cell.bounds.config().detach_settle_us;
    assert_eq!(replace_hosts(&cell.survey()), held, "attached");
    omit(&mut cell, first, owner);
    cell.fixture.world.faults.volumes = true;
    for round in 0..settle_us / TICK + 2 {
        cell.now_us += TICK;
        assert_eq!(
            replace_hosts(&cell.survey()),
            held,
            "failed listing {round}"
        );
    }
    cell.fixture.world.faults.volumes = false;
    cell.now_us += TICK;
    let first_us = cell.now_us;
    assert_eq!(replace_hosts(&cell.survey()), held, "the first listing");
    let dated_us = first_us + TICK;
    while cell.now_us + TICK < dated_us + settle_us {
        cell.now_us += TICK;
        assert_eq!(
            replace_hosts(&cell.survey()),
            held,
            "inside the settle time"
        );
    }
    cell.now_us = dated_us + settle_us;
    cell.fixture.world.faults.volumes = true;
    assert_eq!(
        replace_hosts(&cell.survey()),
        held,
        "a failed second listing"
    );
    cell.fixture.world.faults.volumes = false;
    [replace_hosts(&cell.survey()), free.to_vec()]
}

#[test]
fn a_debt_ends_on_the_second_of_two_listings_a_settle_time_apart_that_omit_the_host_s_instance() {
    let [second, free] = second_listing_behind(|cell, volume, owner| {
        let instance = super::directory::instance(owner.get());
        cell.fixture.world.detach(volume, instance);
    });
    assert_eq!(second, free, "the second listing");
}

/// A whole listing with no row of a debt's volume shows the attachment absent, as a row of the volume without the
/// host's instance does: the second of two such listings a settle time apart ends the debt, and a failed listing
/// counts for neither of the two. So the debt ends where the volume source gives a whole listing for replies that
/// hold no row of the volume, and stands where the source gives no listing for them.
#[test]
fn a_debt_ends_on_the_second_of_two_whole_listings_a_settle_time_apart_with_no_row_of_its_volume() {
    let [second, free] = second_listing_behind(|cell, volume, _| {
        let rows = &mut cell.fixture.world.volumes;
        rows.retain(|row| row.volume != volume);
    });
    assert_eq!(second, free, "two whole listings with no row of the volume");
}

#[test]
fn a_listing_that_shows_the_instance_between_two_that_omit_it_starts_the_pair_again() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    requested(&mut cell);
    let held = [(1, Some(owner)), (3, None)];
    let free = [(1, Some(owner)), (3, Some(owner))];
    let settle_us = cell.bounds.config().detach_settle_us;
    let instance = super::directory::instance(owner.get());
    let absent_until = |cell: &mut Cell, end_us: u64| {
        while cell.now_us + TICK < end_us {
            cell.now_us += TICK;
            assert_eq!(replace_hosts(&cell.survey()), held, "{}", cell.now_us);
        }
    };
    assert_eq!(replace_hosts(&cell.survey()), held, "attached");
    cell.fixture.world.detach(first, instance);
    cell.now_us += TICK;
    let first_us = cell.now_us;
    assert_eq!(replace_hosts(&cell.survey()), held, "the first listing");
    let dated_us = first_us + TICK;
    absent_until(&mut cell, dated_us + settle_us);
    cell.now_us = dated_us + settle_us;
    let unreadable = String::new();
    *attachments_of(&mut cell, first) = vec![unreadable.clone(), instance.as_str().to_owned()];
    let sighted = cell.survey();
    assert_eq!(
        replace_hosts(&sighted),
        held,
        "beside an unreadable identifier"
    );
    *attachments_of(&mut cell, first) = vec![unreadable];
    assert_eq!(replace_hosts(&cell.survey()), held, "an unreadable row");
    attachments_of(&mut cell, first).clear();
    cell.now_us += TICK;
    let second_us = cell.now_us;
    assert_eq!(replace_hosts(&cell.survey()), held, "the pair starts again");
    absent_until(&mut cell, second_us + TICK + settle_us);
    cell.now_us = second_us + TICK + settle_us;
    assert_eq!(replace_hosts(&cell.survey()), free);
}

/// The reply a volume source gives one tick behind the first of two whole listings that omit a debt's instance.
#[derive(Debug, Clone, Copy)]
enum Between {
    /// A listing the source refuses, behind a row that showed the debt's volume on its debtor's instance.
    Sighted,
    /// A listing the loop refuses: two rows of the debt's volume that differ, one of them on the debtor's
    /// instance.
    TwoForms,
    /// A listing the source refuses, behind a row that showed the debt's volume in use with an entry that holds
    /// no instance and, behind that entry, its debtor's instance.
    Mixed,
    /// A listing the source refuses, behind a row that showed the debt's volume on the zone's other instance.
    OtherInstance,
    /// A listing the source refuses, behind a row that showed another volume on the debtor's instance.
    OtherVolume,
    /// A listing the source refuses, behind two rows: the debt's volume on the zone's other instance, and
    /// another volume on the debtor's instance.
    Crossed,
    /// A listing the source refuses, with no sighting.
    Unsighted,
    /// A listing the source refuses, behind a row of the debt's volume that reads in use with no instance.
    Unreadable,
    /// A listing the source refuses, behind a row of the debt's volume that holds no attachment entry.
    NoEntry,
}

/// Surveys `one_slot_recorded`'s zone, its first replacement requested and its attachment gone from the listing,
/// through one history: a whole listing that omits the debtor's instance, `between`'s reply one tick behind it,
/// on the survey that dates that first absence, a refused listing with no sighting on each later tick, and a
/// whole listing that omits the instance a settle time behind that date. A reply that shows no attachment of
/// the debt's volume to its debtor comes once more,
/// at that settle time and ahead of the whole listing, where the debt must still stand: a refused listing is no
/// absence, whatever its sightings hold. Returns the cell at that second whole listing, the debtor and the
/// `Replace` hosts of the survey there.
fn refused_between(between: Between) -> (Cell, Host, Vec<(u32, Option<Host>)>) {
    let OneSlot {
        mut cell,
        owner,
        first,
        second,
        ..
    } = one_slot_recorded();
    requested(&mut cell);
    let held = [(1, Some(owner)), (3, None)];
    let settle_us = cell.bounds.config().detach_settle_us;
    let instance = super::directory::instance(owner.get());
    let peer = (1..=cell.fixture.hosts).find(|&host| host != owner.get());
    let other = super::directory::instance(peer.expect("the zone's other host"));
    assert_eq!(replace_hosts(&cell.survey()), held, "attached");
    cell.fixture.world.detach(first, instance);
    cell.now_us += TICK;
    assert_eq!(replace_hosts(&cell.survey()), held, "the first listing");
    let world = &mut cell.fixture.world;
    let on = |volume: VolumeId, id: &str| vec![(volume, vec![id.to_owned()])];
    let sightings = match between {
        Between::Sighted => Some(on(first, instance.as_str())),
        Between::TwoForms => {
            let mut rows = world.volumes.clone();
            let listed = rows.iter().find(|row| row.volume == first);
            let mut shown = listed.expect("the row of the debt's volume").clone();
            (shown.condition, shown.attachments) = (in_use(), vec![instance.as_str().to_owned()]);
            rows.push(shown);
            world.faults.surveys.push_back(rows);
            None
        }
        Between::Mixed => Some(vec![(
            first,
            vec![String::new(), instance.as_str().to_owned()],
        )]),
        Between::OtherInstance => Some(on(first, other.as_str())),
        Between::OtherVolume => Some(on(second, instance.as_str())),
        Between::Crossed => {
            Some([on(first, other.as_str()), on(second, instance.as_str())].concat())
        }
        Between::Unsighted => Some(Vec::new()),
        Between::Unreadable => Some(on(first, "")),
        Between::NoEntry => Some(vec![(first, Vec::new())]),
    };
    let again = sightings
        .clone()
        .filter(|_| !matches!(between, Between::Sighted | Between::Mixed));
    if let Some(sightings) = sightings {
        (world.faults.volumes, world.faults.sightings) = (true, sightings);
    }
    cell.now_us += TICK;
    let dated_us = cell.now_us;
    assert_eq!(replace_hosts(&cell.survey()), held, "{between:?}");
    cell.fixture.world.faults.volumes = true;
    while cell.now_us + TICK < dated_us + settle_us {
        cell.now_us += TICK;
        let refused = replace_hosts(&cell.survey());
        assert_eq!(refused, held, "{between:?}: a refused listing");
    }
    cell.now_us = dated_us + settle_us;
    if let Some(sightings) = again {
        cell.fixture.world.faults.sightings = sightings;
        let refused = replace_hosts(&cell.survey());
        assert_eq!(refused, held, "{between:?}: refused at the settle time");
    }
    cell.fixture.world.faults.volumes = false;
    let second = replace_hosts(&cell.survey());
    (cell, owner, second)
}

/// SIGHTING-RESETS for a debt: a refused listing that showed the debt's volume on its debtor, between two whole
/// listings that omit the instance, the second a settle time behind the date of the first, starts the pair
/// again, so the debt stands at the second of them and ends a settle time behind the survey that follows it.
/// The first row fails under a loop that hands a refused listing's
/// sightings to no debt, where the debt ends at the second whole listing. The second row fails under a loop that
/// reads the sightings its source kept and not the rows of a listing it refuses itself. The third row fails
/// under a loop that reads a sighting's first entry alone, and under one that lets an entry with no instance
/// void its sighting. The first row also fails under a loop that counts the refused listing as the pair's first
/// absence, where the debt ends one tick behind the second whole listing.
#[test]
fn a_refused_listing_that_sights_the_instance_between_two_that_omit_it_starts_the_pair_again() {
    for between in [Between::Sighted, Between::TwoForms, Between::Mixed] {
        let (mut cell, owner, second) = refused_between(between);
        let held = [(1, Some(owner)), (3, None)];
        let free = [(1, Some(owner)), (3, Some(owner))];
        let settle_us = cell.bounds.config().detach_settle_us;
        let second_us = cell.now_us;
        assert_eq!(second, held, "{between:?}: the second whole listing");
        let dated_us = second_us + TICK;
        while cell.now_us + TICK < dated_us + settle_us {
            cell.now_us += TICK;
            let inside = replace_hosts(&cell.survey());
            assert_eq!(inside, held, "{between:?}: {}", cell.now_us - second_us);
        }
        cell.now_us = dated_us + settle_us;
        let behind = replace_hosts(&cell.survey());
        assert_eq!(behind, free, "{between:?}: a settle time behind its date");
    }
}

/// A refused listing that showed no attachment of the debt's volume to its debtor leaves the pair as it stood,
/// so the second of two whole listings a settle time apart that omit the instance ends the debt. The first five
/// rows fail, in their order, under a loop that starts the pair again for a sighting of the volume on another
/// instance, for a sighting of its debtor's instance on another volume, for the volume in one row of a reply and
/// the instance in another, for any refused listing, and for an entry that holds no readable instance. The last
/// row fails under a loop that reads a sighting of the volume with no attachment entry as an absence, where the
/// debt ends at the reply that comes again at the settle time.
#[test]
fn a_refused_listing_without_a_sighting_of_the_instance_leaves_the_pair_of_omitting_listings_as_it_stands()
 {
    for between in [
        Between::OtherInstance,
        Between::OtherVolume,
        Between::Crossed,
        Between::Unsighted,
        Between::Unreadable,
        Between::NoEntry,
    ] {
        let (_, owner, second) = refused_between(between);
        let free = [(1, Some(owner)), (3, Some(owner))];
        assert_eq!(
            second, free,
            "the debt ends at the second whole listing: {between:?}"
        );
    }
}

#[test]
fn a_step_s_read_that_shows_the_instance_starts_the_pair_of_omitting_listings_again() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    let settle_us = cell.bounds.config().detach_settle_us;
    let instance = super::directory::instance(owner.get());
    cell.now_us += TICK;
    let listed = replace_host_of(&cell.survey(), 3);
    assert_eq!(listed, None, "the first listing");
    cell.now_us += TICK;
    let dated_us = cell.now_us;
    let dated = cell.survey();
    assert_eq!(replace_host_of(&dated, 3), None, "the survey that dates it");
    cell.fixture.world.attach(first, instance);
    let step = replace_step(&cell.actuate(&dated), 1);
    assert_eq!(step.2, Some(Replaced::Named), "the step read the instance");
    cell.fixture.world.detach(first, instance);
    while cell.now_us < dated_us + settle_us {
        cell.now_us += TICK;
        let behind_us = cell.now_us - dated_us;
        let later = replace_host_of(&cell.survey(), 3);
        assert_eq!(later, None, "{behind_us} us behind the date");
    }
    assert_eq!(cell.now_us, dated_us + settle_us, "a settle time later");
    cell.now_us += TICK;
    let short = replace_host_of(&cell.survey(), 3);
    assert_eq!(short, None, "one tick short of the pair the read started");
    cell.now_us += TICK;
    let ended = replace_host_of(&cell.survey(), 3);
    assert_eq!(ended, Some(owner), "the pair the read started is due");
}

#[test]
fn an_attach_request_that_can_land_starts_the_pair_of_omitting_listings_again() {
    use crate::failover::zone_loop::sources::AttachRefusal;
    let unknown = AttachFault::Unknown { attached: true };
    let refused = AttachReply::Refused(AttachRefusal::Other);
    for (fault, reply, stands) in [
        (None, AttachReply::Accepted, true),
        (Some(AttachFault::Listed), AttachReply::AlreadyListed, true),
        (Some(unknown), AttachReply::Unknown, true),
        (Some(AttachFault::Refuse), refused, false),
    ] {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot_recorded();
        let settle_us = cell.bounds.config().detach_settle_us;
        cell.now_us += TICK;
        let first_us = cell.now_us;
        let listed = replace_host_of(&cell.survey(), 3);
        assert_eq!(listed, None, "{reply:?}: the first listing");
        let dated_us = first_us + TICK;
        while cell.now_us + 2 * TICK < dated_us + settle_us {
            cell.now_us += TICK;
            assert_eq!(replace_host_of(&cell.survey(), 3), None, "{reply:?}");
        }
        cell.now_us = dated_us + settle_us - TICK;
        cell.fixture.world.faults.attach.extend(fault);
        let (_, outcomes) = cell.tick();
        let requested = Some(Replaced::Requested(reply));
        assert_eq!(replace_step(&outcomes, 1).2, requested, "{reply:?}");
        cell.fixture
            .world
            .detach(first, super::directory::instance(owner.get()));
        assert_eq!(cell.now_us, dated_us + settle_us, "{reply:?}");
        let host = if stands { None } else { Some(owner) };
        let behind = replace_host_of(&cell.survey(), 3);
        assert_eq!(behind, host, "{reply:?}: one tick behind the request");
    }
}

/// What a row of `a_step_s_read_starts_a_debt_s_pair_again_for_its_debtor_s_instance_and_for_no_other_host_s`
/// hands the step's read of the volume's attachments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// The debtor's instance alone.
    Debtor,
    /// The attacher's instance alone.
    Attacher,
    /// An entry with no instance and, behind it, the debtor's instance.
    Behind,
    /// The debtor's instance alone, on a step for which the plan names no host.
    Unplanned,
    /// An entry with no instance and, behind it, the attacher's instance.
    Foreign,
}

/// The replacement step's read of a volume's attachments starts a debt's pair of omitting listings again where
/// it holds the instance of the host the debt charges, and changes nothing where it holds another host's alone.
/// The debt stands on the owner, by an attach record write that timed out and did not commit, and a peer
/// records the zone's other host as the attacher between the survey that takes the debtor's first absence and
/// that survey's step. The surveys behind the step omit shard 1, past the loop's restart read, so none of them
/// binds the debt to the record's attacher. They read no volume listing until the survey a settle time behind
/// the one that follows the first listing, which reads the listing whole: the pair that the first listing
/// started is due there. Behind a read that showed the debtor's instance alone that listing is a first absence
/// and the owner is still charged; behind a read that showed the attacher's instance alone it ends the debt and
/// shard 3's replacement takes the owner's slot. `Debtor` and `Attacher` fail under a step that matches its read
/// to the attacher of the record it read, and `Attacher` under a step that starts the pair again for any
/// instance its read holds.
///
/// `Behind` and `Unplanned` read the owner still charged as `Debtor` does. In `Behind` the read holds an entry
/// with no instance ahead of the debtor's: the row fails under a step that compares the read's first entry
/// alone, and under one that drops a read that holds such an entry. In `Unplanned` the attachment gauge is full
/// at the survey that takes the first absence, so the plan names no host for the step while the debt stands on
/// the owner: the row fails under a step that matches its read to the plan's host, and under one that makes no
/// match without a planned host.
///
/// In `Foreign` the read holds an entry with no instance ahead of the attacher's instance. The step rejects the
/// volume for that entry, as it does in each row whose read holds the debtor's instance, and the read holds no
/// instance of the debtor: the debt ends where the first pair is due, as in `Attacher`. The row fails under a
/// step that starts the pair again wherever it rejects the volume for its read.
#[test]
fn a_step_s_read_starts_a_debt_s_pair_again_for_its_debtor_s_instance_and_for_no_other_host_s() {
    use crate::failover::records::ERA;
    for row in [
        Shown::Debtor,
        Shown::Attacher,
        Shown::Behind,
        Shown::Unplanned,
        Shown::Foreign,
    ] {
        let shows_debtor = !matches!(row, Shown::Attacher | Shown::Foreign);
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot(false);
        let config = cell.bounds.config();
        let (settle_us, max_us) = (config.detach_settle_us, config.debt_max_us);
        // Past the loop's first `debt_max_us` no restart read is made, so a survey that omits shard 1 reads no
        // record of it.
        while cell.now_us < super::observe::START + max_us {
            cell.tick();
        }
        cell.fixture.headroom.attachments = gauge(62);
        cell.fault_next(Arm::Timeout { commit: false });
        let (_, outcomes) = cell.tick();
        let unknown = Verdict::Wait(Reason::Unknown);
        assert_eq!(replace_step(&outcomes, 1), (Some(owner), unknown, None));
        assert_eq!(attachers(&cell, first), [], "the write is lost");
        let attacher = (1..=cell.fixture.hosts)
            .map(crate::failover::sim::host)
            .find(|host| *host != owner)
            .expect("the zone's other host");
        activate(&mut cell, attacher);
        let planned = match row {
            Shown::Unplanned => {
                cell.fixture.headroom.attachments = gauge(64);
                None
            }
            _ => Some(owner),
        };
        let first_us = cell.now_us;
        let mut omitted = cell.survey();
        let host = replace_host_of(&omitted, 1);
        assert_eq!(host, planned, "{row:?}: the plan's host of the step");
        assert_eq!(charged_hosts(&cell), [(owner, 1)], "the first listing");
        // The reads where the pair is due take this gauge, whatever the row's first survey read.
        cell.fixture.headroom.attachments = gauge(62);
        peer(&cell).record_attach(first, attacher, ERA).unwrap();
        assert_eq!(attachers(&cell, first), [attacher]);
        let shown = if shows_debtor { owner } else { attacher };
        let instance = super::directory::instance(shown.get());
        let listed = !matches!(row, Shown::Behind | Shown::Foreign);
        if listed {
            cell.fixture.world.attach(first, instance);
        } else {
            let behind = vec![String::new(), instance.as_str().to_owned()];
            let answers = &mut cell.fixture.world.faults.answers;
            answers.entry(first).or_default().push_back(Ok(behind));
        }
        let plan = &mut omitted.edit().plan;
        plan.steps.retain(|step| step.shard() == shard(1));
        let step = replace_step(&cell.actuate(&omitted), 1);
        let read = match row != Shown::Attacher {
            true => (
                planned,
                Verdict::Alarm(Reason::Foreign),
                Some(Replaced::Rejected),
            ),
            false => (planned, Verdict::Wait(Reason::Moved), None),
        };
        assert_eq!(step, read, "{row:?}: the step");
        let answers = &cell.fixture.world.faults.answers;
        let unread = answers.values().any(|queue| !queue.is_empty());
        assert!(!unread, "{row:?}: the step read the reply queued for it");
        if listed {
            cell.fixture.world.detach(first, instance);
        }
        list_shard_1(&mut cell, false);
        cell.drain(attacher);
        cell.fixture.world.faults.volumes = true;
        while cell.now_us < first_us + settle_us {
            cell.now_us += TICK;
            cell.survey();
            let behind_us = cell.now_us - first_us;
            assert_eq!(
                charged_hosts(&cell),
                [(owner, 1)],
                "{row:?}: no listing {behind_us} us behind the first"
            );
        }
        cell.fixture.world.faults.volumes = false;
        cell.now_us += TICK;
        assert_eq!(cell.now_us, first_us + TICK + settle_us);
        let due = cell.survey();
        let (charged, third) = match shows_debtor {
            true => (vec![(owner, 1)], None),
            false => (Vec::new(), Some(owner)),
        };
        assert_eq!(
            charged_hosts(&cell),
            charged,
            "{row:?}: where the first pair is due"
        );
        assert_eq!(replace_hosts(&due), [(3, third)], "{row:?}");
    }
}

/// What a row of
/// `a_debt_stays_on_the_host_of_its_lost_attach_record_write_under_a_record_that_names_another_host_and_sets_no_debt`
/// leaves the surveys to read of the volume's record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unbound {
    /// The step rejects the volume: the record reads `Retired` with the peer's one attach event.
    Retired,
    /// A detach event follows the peer's attach event: the record stays at `Fresh` with both.
    Detached,
}

/// ATTACH-DEBT under a record that sets no debt: a debt that the loop's attach record write started stays on
/// that write's host while the replacement's record names another host in a state that sets no debt. The
/// owner's attach record write times out and does not commit, so the debt stands on the owner and no record
/// names the owner. A peer records the zone's other host as the attacher between a survey and that survey's
/// step. In `Retired` the step rejects the volume for the attachment its read shows on the owner's instance:
/// the record reads `Retired` with the peer's one attach event. In `Detached` a detach event follows the peer's
/// attach event ahead of the step, which raises the conflict: the record stays at `Fresh` with both events. In
/// both rows the receipt keeps the volume as created and shard 1 stays listed, so each later survey reads
/// those records, and none of them moves the debt, since a survey takes a debt's host from a record at `Fresh`
/// with its one attach event alone (`reconcile::unused`). The attachment stays listed on the owner's instance,
/// so no pair of omitting listings ends the debt ahead of its bound.
///
/// Every survey up to one tick short of `debt_max_us` behind the write charges the owner, whose one slot
/// beyond its census reservation shard 3's replacement waits for, while shard 1's step keeps the host its
/// record names. The survey `debt_max_us` behind the write charges no host and gives shard 3 the owner. Each
/// row fails at the first survey behind the peer's writes under a loop that takes a debt's host from the first
/// attach event of a record in the row's state: that loop charges the peer's host there.
#[test]
fn a_debt_stays_on_the_host_of_its_lost_attach_record_write_under_a_record_that_names_another_host_and_sets_no_debt()
 {
    use crate::failover::records::ERA;
    for row in [Unbound::Retired, Unbound::Detached] {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot(false);
        let max_us = cell.bounds.config().debt_max_us;
        // Past the loop's first `debt_max_us` the restart read is no longer owed, so the plan counts the debts
        // the loop holds and no more.
        while cell.now_us < super::observe::START + max_us {
            cell.tick();
        }
        cell.fixture.headroom.attachments = gauge(62);
        cell.fault_next(Arm::Timeout { commit: false });
        let written_us = cell.now_us;
        let (_, outcomes) = cell.tick();
        let unknown = Verdict::Wait(Reason::Unknown);
        assert_eq!(replace_step(&outcomes, 1), (Some(owner), unknown, None));
        assert_eq!(attachers(&cell, first), [], "{row:?}: the write is lost");
        let attacher = (1..=cell.fixture.hosts)
            .map(crate::failover::sim::host)
            .find(|host| *host != owner)
            .expect("the zone's other host");
        activate(&mut cell, attacher);
        let mut surveyed = cell.survey();
        assert_eq!(replace_host_of(&surveyed, 1), Some(owner), "{row:?}");
        assert_eq!(
            charged_hosts(&cell),
            [(owner, 1)],
            "{row:?}: ahead of the peer"
        );
        peer(&cell).record_attach(first, attacher, ERA).unwrap();
        if row == Unbound::Detached {
            detach_event(&cell, first, attacher);
        }
        let instance = super::directory::instance(owner.get());
        cell.fixture.world.attach(first, instance);
        let plan = &mut surveyed.edit().plan;
        plan.steps.retain(|step| step.shard() == shard(1));
        let (alarm, effect, state, kinds) = match row {
            Unbound::Retired => (
                Reason::Foreign,
                Some(Replaced::Rejected),
                VolumeState::Retired,
                vec![EventKind::Attach],
            ),
            Unbound::Detached => (
                Reason::Step(ReconcileError::Conflict),
                None,
                VolumeState::Fresh,
                vec![EventKind::Attach, EventKind::Detach],
            ),
        };
        let step = replace_step(&cell.actuate(&surveyed), 1);
        assert_eq!(
            step,
            (Some(owner), Verdict::Alarm(alarm), effect),
            "{row:?}"
        );
        // The owner alone can attach shard 3's replacement.
        cell.drain(attacher);
        let events: Vec<_> = kinds.into_iter().map(|kind| (kind, attacher)).collect();
        let created = Some(Phase::Created(first));
        while cell.now_us + TICK < written_us + max_us {
            cell.now_us += TICK;
            let behind_s = (cell.now_us - written_us) / S;
            let read = cell.survey();
            let held = record_of(&cell, first);
            assert_eq!(held.state, state, "{row:?}: {behind_s} s");
            let recorded: Vec<_> = (held.events.iter())
                .map(|event| (event.kind, event.host))
                .collect();
            assert_eq!(recorded, events, "{row:?}: {behind_s} s");
            let pending = receipt(&cell, 1).map(|held| held.phase);
            assert_eq!(pending, created, "{row:?}: {behind_s} s: the receipt");
            assert_eq!(
                charged_hosts(&cell),
                [(owner, 1)],
                "{row:?}: {behind_s} s behind the write"
            );
            let waits = [(1, Some(attacher)), (3, None)];
            assert_eq!(replace_hosts(&read), waits, "{row:?}: {behind_s} s");
        }
        cell.now_us += TICK;
        assert_eq!(cell.now_us, written_us + max_us, "{row:?}");
        let free = cell.survey();
        assert_eq!(charged_hosts(&cell), [(owner, 0); 0], "{row:?}");
        let taken = [(1, Some(attacher)), (3, Some(owner))];
        assert_eq!(replace_hosts(&free), taken, "{row:?}: the debt's bound");
    }
}

/// ATTACH-DEBT under a record that sets a debt: a survey moves a debt that the loop's attach record write
/// started to the host of a peer's attach record. The owner's attach record write times out and does not
/// commit, so the debt stands on the owner. A peer records the zone's other host as the attacher, and no step
/// runs. The next survey reads the record at `Fresh` with that one attach event, as `reconcile::unused` admits
/// it: it sets the volume's debt on the peer's host, the owner's slot goes to shard 3's replacement, and the
/// owner is charged nothing. A detach event then leaves the record at `Fresh` with two events, which sets no
/// debt, and the survey behind it still charges the peer's host. The case fails at the survey behind the peer's
/// write under a loop that sets a debt by a record only where it holds none of the volume: that loop goes on
/// charging the owner.
#[test]
fn a_survey_moves_a_lost_write_s_debt_to_the_host_of_a_peer_s_attach_record() {
    use crate::failover::records::ERA;
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot(false);
    let max_us = cell.bounds.config().debt_max_us;
    // Past the loop's first `debt_max_us` the restart read is no longer owed, so a survey alone sets the debt.
    while cell.now_us < super::observe::START + max_us {
        cell.tick();
    }
    cell.fixture.headroom.attachments = gauge(62);
    cell.fault_next(Arm::Timeout { commit: false });
    let (_, outcomes) = cell.tick();
    let unknown = Verdict::Wait(Reason::Unknown);
    assert_eq!(replace_step(&outcomes, 1), (Some(owner), unknown, None));
    assert_eq!(attachers(&cell, first), [], "the write is lost");
    let attacher = (1..=cell.fixture.hosts)
        .map(crate::failover::sim::host)
        .find(|host| *host != owner)
        .expect("the zone's other host");
    let ahead = cell.survey();
    assert_eq!(replace_hosts(&ahead), [(1, Some(owner)), (3, None)]);
    assert_eq!(charged_hosts(&cell), [(owner, 1)], "ahead of the peer");
    peer(&cell).record_attach(first, attacher, ERA).unwrap();
    let held = record_of(&cell, first);
    assert_eq!(held.state, VolumeState::Fresh);
    assert_eq!(attachers(&cell, first), [attacher]);
    cell.now_us += TICK;
    let moved = cell.survey();
    assert_eq!(charged_hosts(&cell), [(attacher, 1)], "the survey");
    let freed = [(1, Some(attacher)), (3, Some(owner))];
    assert_eq!(replace_hosts(&moved), freed, "the owner's slot");
    detach_event(&cell, first, attacher);
    cell.now_us += TICK;
    let kept = cell.survey();
    assert_eq!(charged_hosts(&cell), [(attacher, 1)], "a further event");
    assert_eq!(replace_hosts(&kept), freed, "a further event");
}

/// What a row of `a_debt_s_first_absence_takes_the_loop_time_of_the_next_survey` puts between a debt's first
/// omitting listing and the survey that follows it.
#[derive(Debug, Clone, Copy)]
enum Dated {
    /// The next survey reads a whole listing that omits the instance.
    Omits,
    /// The next survey's listing fails, with no sighting.
    Fails,
    /// The step of the first survey reads the instance on the volume, which then leaves it; the next survey's
    /// listing omits the instance.
    Read,
    /// The step of the first survey sends the attach request, which the control plane accepts, and the
    /// attachment then leaves the volume; the next survey's listing omits the instance.
    Reply,
    /// The next survey starts a tick and a half behind the first listing and is handed a refused directory.
    Late,
}

/// A debt's first omitting listing takes the loop time of the next survey, whatever that survey's listing
/// shows, and the debt ends at a survey whose listing omits the instance a settle time or more behind that
/// time. The case gives each survey its loop time and delays no read. It stands for a first survey whose volume
/// read comes late behind its clock sample, as late as the next survey's sample: an end a settle time behind
/// the first survey's own time would then stand less than a settle time behind that read.
///
/// In each row the debt stands on every survey up to one tick short of the settle time behind the dating
/// survey, and one microsecond short of it, and ends at the survey that settle time behind it. For the first
/// two rows the survey that follows the first listing dates it, so the debt stands at the survey a settle time
/// behind the first listing's own, where a loop that keeps that survey's time ends it. `Omits` reads the debt
/// standing at the dating survey under a listing that omits the instance. `Fails` dates the absence under a
/// listing that fails: a loop that takes the date only from an omitting listing still charges the owner at the
/// row's last survey. In `Read` and `Reply` the step of the first survey clears the absence while it has no time,
/// so the next survey's listing is a first absence and the survey behind that one dates it: a loop whose step
/// leaves an absence with no time standing ends the debt one tick ahead of the row's last survey.
///
/// In `Late` the survey that follows the first listing starts a tick and a half behind it and is handed a
/// refused directory, so it reads no zone view. It dates the absence all the same: the debt stands at a survey
/// a settle time behind the first listing's survey plus one period, where a loop that adds the period to that
/// survey's time ends it, and it ends a settle time behind the late survey, where a loop that dates only under
/// a zone view still charges the owner.
#[test]
fn a_debt_s_first_absence_takes_the_loop_time_of_the_next_survey() {
    use crate::failover::zone_loop::sources::Unreachable;
    for row in [
        Dated::Omits,
        Dated::Fails,
        Dated::Read,
        Dated::Reply,
        Dated::Late,
    ] {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot_recorded();
        let held = [(1, Some(owner)), (3, None)];
        let free = [(1, Some(owner)), (3, Some(owner))];
        let settle_us = cell.bounds.config().detach_settle_us;
        let instance = super::directory::instance(owner.get());
        let first_us = cell.now_us;
        let omitted = cell.survey();
        assert_eq!(replace_hosts(&omitted), held, "{row:?}: the first listing");
        let cleared = match row {
            Dated::Omits | Dated::Fails | Dated::Late => None,
            Dated::Read => {
                cell.fixture.world.attach(first, instance);
                Some(Replaced::Named)
            }
            Dated::Reply => Some(Replaced::Requested(AttachReply::Accepted)),
        };
        if cleared.is_some() {
            let step = replace_step(&cell.actuate(&omitted), 1);
            assert_eq!(step.2, cleared, "{row:?}: the first survey's step");
            cell.fixture.world.detach(first, instance);
        }
        let late = matches!(row, Dated::Late);
        cell.now_us += if late { TICK + TICK / 2 } else { TICK };
        if late {
            let world = &mut cell.fixture.world;
            let unread = (cell.zone).survey(Err(Unreachable), world, cell.now_us);
            assert!(unread.observation().zone.is_err(), "{row:?}: no zone view");
            let charged = charged_hosts(&cell);
            assert_eq!(charged, [(owner, 1)], "{row:?}: the refused survey");
        } else {
            cell.fixture.world.faults.volumes = matches!(row, Dated::Fails);
            let next = replace_hosts(&cell.survey());
            assert_eq!(next, held, "{row:?}: the survey behind the first listing");
            cell.fixture.world.faults.volumes = false;
        }
        let dated_us = match cleared {
            None if late => first_us + TICK + TICK / 2,
            None => first_us + TICK,
            Some(_) => first_us + 2 * TICK,
        };
        while cell.now_us + TICK < dated_us + settle_us {
            cell.now_us += TICK;
            let behind_us = cell.now_us - first_us;
            let inside = replace_hosts(&cell.survey());
            assert_eq!(inside, held, "{row:?}: {behind_us} us behind it");
        }
        if late {
            cell.now_us = first_us + TICK + settle_us;
            let period = replace_hosts(&cell.survey());
            assert_eq!(period, held, "{row:?}: a settle time behind one period");
        }
        cell.now_us = dated_us + settle_us - 1;
        let short = replace_hosts(&cell.survey());
        assert_eq!(short, held, "{row:?}: one microsecond short");
        cell.now_us = dated_us + settle_us;
        let settled = replace_hosts(&cell.survey());
        assert_eq!(settled, free, "{row:?}: a settle time behind the date");
    }
}

/// What a row of `each_of_a_host_s_two_debts_keeps_its_own_pair_of_omitting_listings` puts behind the survey
/// whose listing omits the host's instance on both volumes.
#[derive(Debug, Clone, Copy)]
enum Pair {
    /// Nothing: the next survey dates both absences.
    Both,
    /// The step of shard 1 reads the owner's instance on the first volume, which then leaves it.
    Read,
    /// The step of shard 1 sends the first volume's attach request, which the control plane accepts, and the
    /// attachment then leaves the volume.
    Reply,
}

/// Each of a host's two debts keeps its own pair of omitting listings. Both replacements are recorded on the
/// owner, and one survey's listing omits its instance on both volumes. With nothing between, the next survey
/// dates both absences and both debts end a settle time behind it. Where the step of shard 1 reads the owner's
/// instance on the first volume, or its attach request is accepted, the first volume's pair alone starts again:
/// the second debt ends a settle time behind the survey that followed the first listing, and the first debt
/// one tick of loop time behind the second, which is two surveys in the rows. `Both` fails under a loop that
/// dates one absence a survey, `Read` under a step whose read clears every debt of the host, and `Reply` under
/// a request that does. In `Read` and `Reply` the second volume shows the owner's instance behind the survey
/// where its debt ends, through the last survey: a debt that has ended takes no sighting, so the last survey
/// charges the owner nothing, where a step or a request that clears the other volume's debt in place of its
/// own volume's still charges the owner one slot.
#[test]
fn each_of_a_host_s_two_debts_keeps_its_own_pair_of_omitting_listings() {
    for row in [Pair::Both, Pair::Read, Pair::Reply] {
        let OneSlot {
            mut cell,
            owner,
            first,
            second,
            ..
        } = one_slot(false);
        let settle_us = cell.bounds.config().detach_settle_us;
        let instance = super::directory::instance(owner.get());
        cell.fixture.headroom.attachments = gauge(61);
        cell.tick();
        for volume in [first, second] {
            assert_eq!(attachers(&cell, volume), [owner], "{row:?}: {volume:?}");
        }
        let first_us = cell.now_us;
        let mut omitted = cell.survey();
        assert_eq!(charged_hosts(&cell), [(owner, 2)], "{row:?}: the listing");
        let cleared = match row {
            Pair::Both => None,
            Pair::Read => {
                cell.fixture.world.attach(first, instance);
                Some(Replaced::Named)
            }
            Pair::Reply => Some(Replaced::Requested(AttachReply::Accepted)),
        };
        if cleared.is_some() {
            let plan = &mut omitted.edit().plan;
            plan.steps.retain(|step| step.shard() == shard(1));
            let step = replace_step(&cell.actuate(&omitted), 1);
            assert_eq!(step.2, cleared, "{row:?}: the step of shard 1");
            cell.fixture.world.detach(first, instance);
        }
        let due_us = first_us + TICK + settle_us;
        while cell.now_us + TICK < due_us {
            cell.now_us += TICK;
            cell.survey();
            let behind_us = cell.now_us - first_us;
            let charged = charged_hosts(&cell);
            assert_eq!(charged, [(owner, 2)], "{row:?}: {behind_us} us behind it");
        }
        cell.now_us = due_us - 1;
        cell.survey();
        let short = charged_hosts(&cell);
        assert_eq!(short, [(owner, 2)], "{row:?}: one microsecond short");
        cell.now_us = due_us;
        cell.survey();
        let stands = match cleared {
            None => Vec::new(),
            Some(_) => vec![(owner, 1)],
        };
        let due = charged_hosts(&cell);
        assert_eq!(due, stands, "{row:?}: a settle time behind the date");
        if cleared.is_some() {
            cell.fixture.world.attach(second, instance);
            cell.now_us = due_us + TICK - 1;
            cell.survey();
            let short = charged_hosts(&cell);
            assert_eq!(
                short,
                [(owner, 1)],
                "{row:?}: short of the first volume's pair"
            );
            cell.now_us = due_us + TICK;
            cell.survey();
            assert_eq!(charged_hosts(&cell), [], "{row:?}: the first volume's pair");
        }
    }
}

#[test]
fn no_debt_charges_its_host_past_debt_max_us_whatever_the_loop_reads() {
    use crate::failover::report::RecordedRole;
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    let started_us = cell.now_us - TICK;
    let max_us = cell.bounds.config().debt_max_us;
    let other = own_spare_on(&cell, owner);
    cell.fixture.world.volume(other, in_use());
    let instance = super::directory::instance(owner.get());
    cell.fixture.world.attach(first, instance);
    let third = |cell: &mut Cell, round: u64| {
        list_shard_1(cell, round % 4 != 1);
        cell.fixture.world.faults.volumes = round % 4 == 2;
        let unread = (round % 4 == 3).then_some(Key::Shard(shard(1)));
        cell.faults.borrow_mut().unread = unread;
        cell.fixture.reboot(owner.get());
        let role = RecordedRole::Unrecorded;
        let survey = survey_listing(cell, owner, (1, first), role);
        cell.faults.borrow_mut().unread = None;
        replace_host_of(&survey, 3)
    };
    let mut round = 0;
    while cell.now_us < started_us + max_us {
        assert_eq!(third(&mut cell, round), None, "survey {round}");
        if round % 4 == 0 {
            let (host, _, effect) = step_of_shard_1(&mut cell);
            assert_eq!((host, effect), (Some(owner), None), "survey {round}");
        }
        cell.now_us += TICK;
        round += 1;
    }
    assert_eq!(cell.now_us, started_us + max_us);
    assert!(round > 80, "{round} surveys");
    for _ in 0..2 * max_us / TICK {
        assert_eq!(third(&mut cell, round), Some(owner), "survey {round}");
        cell.now_us += TICK;
        round += 1;
    }
    assert_eq!(attach_requests(&cell, first), 0);
}

/// A restarted loop's warm-up surveys hold empty plans, so a host's debt first shows in the plan this returns.
fn first_planned(cell: &mut Cell) -> Survey {
    for _ in 0..20 {
        let survey = cell.survey();
        if !survey.plan().steps.is_empty() {
            return survey;
        }
        cell.now_us += TICK;
    }
    panic!("the restarted loop plans no step within 20 surveys");
}

/// If the directory omits shard 1 at a restart, the new loop charges the owner's last free slot to shard 1's
/// recorded replacement, and shard 3's replacement waits `NoCandidate` with its record empty.
#[test]
fn a_restarted_loop_owes_the_slot_of_a_recorded_replacement_whose_shard_the_directory_omits() {
    let OneSlot {
        mut cell,
        owner,
        first,
        second,
        ..
    } = one_slot_recorded();
    assert_eq!(attachers(&cell, first), [owner]);
    list_shard_1(&mut cell, false);
    cell.restart();
    let restarted_us = cell.now_us;
    let planned = first_planned(&mut cell);
    assert_eq!(replace_hosts(&planned), [(3, None)], "the restart's debt");
    let outcomes = cell.actuate(&planned);
    assert_eq!(
        replace_step(&outcomes, 3),
        (None, Verdict::Wait(Reason::NoCandidate), None)
    );
    assert!(record_of(&cell, second).events.is_empty());
    cell.fixture.headroom.attachments = gauge(61);
    let roomier = cell.survey();
    assert_eq!(
        replace_hosts(&roomier),
        [(3, Some(owner))],
        "the debt takes one slot"
    );
    cell.fixture.headroom.attachments = gauge(62);
    surveys_until_free(&mut cell, owner);
    let settle_us = cell.bounds.config().detach_settle_us;
    let dated_us = restarted_us + TICK;
    assert_eq!(cell.now_us, dated_us + settle_us, "the listings' end");
}

fn survey_reads(cell: &mut Cell) -> (Survey, Vec<Key>) {
    let before = super::loss::reads(&cell.fixture.world).len();
    let survey = cell.survey();
    let mut reads = super::loss::reads(&cell.fixture.world);
    (survey, reads.split_off(before))
}

/// A healthy listed volume with a layout tag. `Some(host)` gives it a record that names shard 1 and holds
/// `host`'s one attach event; `None` leaves it with no record.
pub(super) fn tagged_volume(cell: &mut Cell, name: &str, attached: Option<Host>) -> VolumeId {
    let volume = VolumeId::new(name).unwrap();
    let layout = crate::failover::sim::layout();
    if let Some(host) = attached {
        let mut reconciler = peer(cell);
        reconciler
            .provision(
                shard(1),
                volume,
                layout,
                crate::failover::records::Reach::Shared,
            )
            .unwrap();
        let era = crate::failover::records::ERA;
        reconciler.record_attach(volume, host, era).unwrap();
    }
    let world = &mut cell.fixture.world;
    world.volume(
        volume,
        condition(ListedVolumeState::Available, VolumeStatus::Ok),
    );
    world.shape(volume, UNITS, Some(layout));
    volume
}

#[test]
fn a_failing_restart_read_keeps_each_new_slot_and_its_debt_counts_its_bound_from_the_first_survey()
{
    for failing in ["listing", "observation", "volume"] {
        let OneSlot {
            mut cell,
            owner,
            first,
            second,
            ..
        } = one_slot_recorded();
        let instance = super::directory::instance(owner.get());
        cell.fixture.world.attach(first, instance);
        list_shard_1(&mut cell, false);
        cell.restart();
        let restarted_us = cell.now_us;
        let lookup = Key::Volume(cell.shard(1).active);
        cell.fixture.headroom.attachments = gauge(40);
        let mut planned = 0;
        for round in 0..8 {
            let early = round < 2;
            let (unread, unlisted) = match failing {
                "listing" => ((!early).then_some(lookup), early),
                "observation" => (early.then_some(lookup), !early),
                "volume" => (Some(Key::Volume(first)), false),
                other => panic!("{other}: no such row"),
            };
            cell.faults.borrow_mut().unread = unread;
            cell.fixture.world.faults.volumes = unlisted;
            let (failed, reads) = survey_reads(&mut cell);
            assert!(cell.zone.survey.debts.unread(), "{failing}: {round}");
            assert!(!reads.contains(&Key::Volume(first)), "{failing}: {round}");
            if !failed.plan().steps.is_empty() {
                planned += 1;
                assert_eq!(replace_hosts(&failed), [(3, None)], "{failing}: {round}");
                cell.actuate(&failed);
            }
            cell.now_us += TICK;
        }
        assert!(planned > 0, "{failing}: no planned survey");
        assert!(record_of(&cell, second).events.is_empty(), "{failing}");
        cell.faults.borrow_mut().unread = None;
        cell.fixture.world.faults.volumes = false;
        cell.fixture.headroom.attachments = gauge(62);
        let repeated = cell.survey();
        assert_eq!(replace_hosts(&repeated), [(3, None)], "{failing}");
        cell.fixture.headroom.attachments = gauge(61);
        let roomier = replace_hosts(&cell.survey());
        assert_eq!(roomier, [(3, Some(owner))], "{failing}: one slot");
        cell.fixture.headroom.attachments = gauge(62);
        let max_us = cell.bounds.config().debt_max_us;
        while cell.now_us < restarted_us + max_us {
            assert_eq!(replace_host_of(&cell.survey(), 3), None, "{failing}");
            cell.now_us += TICK;
        }
        let behind = replace_host_of(&cell.survey(), 3);
        assert_eq!(behind, Some(owner), "{failing}: the bound's end");
    }
}

#[test]
fn a_restart_read_that_reads_a_volume_and_not_its_shard_owes_the_one_slot_of_the_record_s_host() {
    for unread in ["shard", "receipt", "listed", "later"] {
        let OneSlot {
            mut cell,
            owner,
            first,
            second,
            ..
        } = one_slot_recorded();
        let instance = super::directory::instance(owner.get());
        cell.fixture.world.attach(first, instance);
        let receipt = Key::Replacement(shard(1));
        let failing = match unread {
            "shard" => Some(Key::Shard(shard(1))),
            "receipt" | "later" => Some(receipt),
            "listed" => None,
            other => panic!("{other}: no such row"),
        };
        if unread == "listed" {
            super::loss::garble(cell.store(), receipt);
        }
        list_shard_1(&mut cell, unread == "listed");
        cell.restart();
        let restarted_us = cell.now_us;
        if unread == "later" {
            cell.faults.borrow_mut().unread = Some(Key::Shard(shard(3)));
            let (_, unanswered) = survey_reads(&mut cell);
            assert!(!unanswered.contains(&Key::Volume(first)), "{unanswered:?}");
            cell.now_us += TICK;
        }
        cell.faults.borrow_mut().unread = failing;
        let mut planned = 0;
        for round in 0..8 {
            let (owed, reads) = survey_reads(&mut cell);
            let of_volume = reads.iter().filter(|key| **key == Key::Volume(first));
            assert_eq!(of_volume.count(), 1, "{unread}: {round}: {reads:?}");
            if !owed.plan().steps.is_empty() {
                planned += 1;
                assert_eq!(replace_hosts(&owed), [(3, None)], "{unread}: {round}");
                cell.actuate(&owed);
            }
            cell.now_us += TICK;
        }
        assert!(planned > 0, "{unread}: no planned survey");
        assert!(record_of(&cell, second).events.is_empty(), "{unread}");
        cell.fixture.headroom.attachments = gauge(40);
        let roomy = replace_hosts(&cell.survey());
        assert_eq!(roomy, [(3, Some(owner))], "{unread}: no other slot");
        cell.fixture.headroom.attachments = gauge(61);
        let roomier = replace_hosts(&cell.survey());
        assert_eq!(roomier, [(3, Some(owner))], "{unread}: one slot");
        cell.fixture.headroom.attachments = gauge(62);
        let max_us = cell.bounds.config().debt_max_us;
        while cell.now_us < restarted_us + max_us {
            assert_eq!(replace_host_of(&cell.survey(), 3), None, "{unread}");
            cell.now_us += TICK;
        }
        let behind = replace_host_of(&cell.survey(), 3);
        assert_eq!(behind, Some(owner), "{unread}: the bound's end");
    }
}

#[test]
fn the_restart_read_costs_one_read_a_due_volume_and_one_omitted_shard_s_records_on_each_survey() {
    for history in [
        "recorded",
        "unanswered",
        "paired",
        "detached",
        "listed",
        "undecodable",
    ] {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot_recorded();
        let active = cell.shard(1).active;
        let receipt = Key::Replacement(shard(1));
        let unrecorded = tagged_volume(&mut cell, "vol-0e", None);
        let paired = (history == "paired").then(|| tagged_volume(&mut cell, "vol-0f", Some(owner)));
        match history {
            "detached" => detach_event(&cell, first, owner),
            "listed" => super::loss::garble(cell.store(), receipt),
            "undecodable" => super::loss::garble(cell.store(), Key::Volume(first)),
            _ => {}
        }
        list_shard_1(&mut cell, history == "listed");
        cell.restart();
        if history == "unanswered" {
            cell.faults.borrow_mut().unread = Some(Key::Shard(shard(3)));
            let (_, unanswered) = survey_reads(&mut cell);
            assert!(!unanswered.contains(&Key::Volume(first)), "{unanswered:?}");
            cell.faults.borrow_mut().unread = None;
            cell.now_us += TICK;
        }
        let (_, restart) = survey_reads(&mut cell);
        cell.now_us += TICK;
        let (_, later) = survey_reads(&mut cell);
        let records = [
            Key::Shard(shard(1)),
            Key::Volume(active),
            receipt,
            Key::Volume(first),
        ];
        let read: Vec<Key> = match history {
            "recorded" | "unanswered" => [&[Key::Volume(first)], &records[..]].concat(),
            "paired" => {
                let due = [Key::Volume(paired.unwrap()), Key::Volume(first)];
                [&due, &records[..]].concat()
            }
            "detached" | "listed" | "undecodable" => vec![Key::Volume(first)],
            other => panic!("{other}: no such row"),
        };
        let pass = [&[Key::Volume(unrecorded)], &read[..]].concat();
        let observed = restart.len() - pass.len();
        assert_eq!(restart[observed..], *pass, "{history}: {restart:?}");
        assert_eq!(later.len(), restart.len(), "{history}: {later:?}");
        assert_eq!(
            later[observed..],
            *pass,
            "{history}: each survey makes the pass"
        );
        let reads = match history {
            "recorded" | "unanswered" => (9, 6),
            "paired" => (9, 7),
            "listed" => (12, 2),
            _ => (9, 2),
        };
        assert_eq!((observed, pass.len()), reads, "{history}");
        let of_shard_1 = restart.iter().filter(|key| **key == Key::Shard(shard(1)));
        let selected = matches!(history, "recorded" | "unanswered" | "paired" | "listed");
        assert_eq!(of_shard_1.count(), usize::from(selected), "{history}");
        if matches!(history, "listed" | "undecodable") {
            cell.fixture.headroom.attachments = gauge(40);
        }
        let planned = first_planned(&mut cell);
        let host = match history {
            "detached" | "listed" => Some(owner),
            _ => None,
        };
        assert_eq!(replace_hosts(&planned), [(3, host)], "{history}");
        cell.fixture.headroom.attachments = gauge(62);
        let owed = replace_host_of(&cell.survey(), 3);
        assert_eq!(owed.is_some(), history == "detached", "{history}: a debt");
        cell.fixture.headroom.attachments = gauge(61);
        let roomier = replace_host_of(&cell.survey(), 3);
        let one = history != "undecodable";
        assert_eq!(roomier.is_some(), one, "{history}: the debt's one slot");
    }
}

#[test]
fn a_failing_restart_read_is_made_on_no_survey_debt_max_us_behind_the_loop_s_first() {
    for failing in ["volume", "receipt"] {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot_recorded();
        let instance = super::directory::instance(owner.get());
        cell.fixture.world.attach(first, instance);
        list_shard_1(&mut cell, false);
        cell.restart();
        let restarted_us = cell.now_us;
        let max_us = cell.bounds.config().debt_max_us;
        let (unread, used, made) = match failing {
            "volume" => (None, 40, [1, 0]),
            "receipt" => (Some(Key::Replacement(shard(1))), 62, [1, 1]),
            other => panic!("{other}: no such row"),
        };
        if failing == "volume" {
            super::loss::garble(cell.store(), Key::Volume(first));
        }
        cell.faults.borrow_mut().unread = unread;
        cell.fixture.headroom.attachments = gauge(used);
        let attempts = |reads: &[Key]| {
            let count = |key: Key| reads.iter().filter(|read| **read == key).count();
            [count(Key::Volume(first)), count(Key::Shard(shard(1)))]
        };
        while cell.now_us < restarted_us + max_us {
            let (owed, reads) = survey_reads(&mut cell);
            let behind_us = cell.now_us - restarted_us;
            assert_eq!(attempts(&reads), made, "{failing}: {behind_us}");
            let held: &[(u32, Option<Host>)] = match owed.plan().steps.is_empty() {
                true => &[],
                false => &[(3, None)],
            };
            assert_eq!(replace_hosts(&owed), held, "{failing}: {behind_us}");
            let charged = cell.zone.survey.debts.by_host(cell.now_us, max_us);
            let debts: &[(Host, u64)] = if failing == "receipt" {
                &[(owner, 1)]
            } else {
                &[]
            };
            let charged = charged.into_iter().collect::<Vec<_>>();
            assert_eq!(charged, debts, "{failing}: {behind_us}");
            cell.now_us += TICK;
        }
        for round in 0..4 {
            let (late, reads) = survey_reads(&mut cell);
            assert_eq!(attempts(&reads), [0, 0], "{failing}: survey {round}");
            let hosts = replace_hosts(&late);
            assert_eq!(hosts, [(3, Some(owner))], "{failing}: survey {round}");
            let charged = cell.zone.survey.debts.by_host(cell.now_us, max_us);
            assert!(charged.is_empty(), "{failing}: survey {round}");
            cell.faults.borrow_mut().unread = None;
            cell.now_us += TICK;
        }
    }
}

#[test]
fn a_restart_read_of_an_omitted_shard_ends_the_debt_its_receipt_no_longer_names() {
    let rows = [
        ("volume", false),
        ("volume", true),
        ("receipt", false),
        ("receipt", true),
    ];
    for (failing, ended) in rows {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot_recorded();
        let instance = super::directory::instance(owner.get());
        cell.fixture.world.attach(first, instance);
        let other = tagged_volume(&mut cell, "vol-0e", Some(owner));
        list_shard_1(&mut cell, false);
        cell.restart();
        let unread = match failing {
            "volume" => Key::Volume(other),
            "receipt" => Key::Replacement(shard(1)),
            other => panic!("{other}: no such row"),
        };
        cell.faults.borrow_mut().unread = Some(unread);
        let owed = first_planned(&mut cell);
        assert_eq!(replace_hosts(&owed), [(3, None)], "{failing}: {ended}");
        let max_us = cell.bounds.config().debt_max_us;
        let debts = |cell: &Cell| {
            let charged = cell.zone.survey.debts.by_host(cell.now_us, max_us);
            charged.into_iter().collect::<Vec<_>>()
        };
        let started = if failing == "receipt" { 2 } else { 1 };
        assert_eq!(debts(&cell), [(owner, started)], "{failing}: {ended}");
        if ended {
            let mut client = reconciler_client(cell.store());
            let read = client.read::<Receipt>(Key::Replacement(shard(1))).unwrap();
            let next = Receipt {
                attempt: read.value().attempt + 1,
                phase: Phase::Open,
                ..*read.value()
            };
            client.replace(&read, next).unwrap();
        }
        cell.faults.borrow_mut().unread = None;
        cell.now_us += TICK;
        let (settled, reads) = survey_reads(&mut cell);
        assert!(reads.contains(&Key::Replacement(shard(1))), "{reads:?}");
        let host = ended.then_some(owner);
        assert_eq!(replace_hosts(&settled), [(3, host)], "{failing}: {ended}");
        let kept: &[(Host, u64)] = if ended { &[] } else { &[(owner, 1)] };
        assert_eq!(debts(&cell), kept, "{failing}: {ended}");
    }
}

#[test]
fn a_restart_read_charges_the_host_of_the_volume_record_s_attach_event_and_no_other() {
    let OneSlot {
        mut cell, owner, ..
    } = one_slot(false);
    let peer_host = (1..=cell.fixture.hosts)
        .map(crate::failover::sim::host)
        .find(|host| *host != owner)
        .unwrap();
    list_host(&mut cell, peer_host, DirectoryState::Active);
    tagged_volume(&mut cell, "vol-0e", Some(peer_host));
    list_shard_1(&mut cell, false);
    cell.restart();
    cell.faults.borrow_mut().unread = Some(Key::Replacement(shard(1)));
    cell.fixture.headroom.attachments = gauge(62);
    let planned = first_planned(&mut cell);
    assert_eq!(replace_hosts(&planned), [(3, Some(owner))]);
    let max_us = cell.bounds.config().debt_max_us;
    let charged = cell.zone.survey.debts.by_host(cell.now_us, max_us);
    assert_eq!(charged.into_iter().collect::<Vec<_>>(), [(peer_host, 1)]);
    list_host(&mut cell, owner, DirectoryState::Draining);
    cell.fixture.headroom.attachments = gauge(61);
    assert_eq!(replace_hosts(&cell.survey()), [(3, None)]);
    cell.fixture.headroom.attachments = gauge(60);
    assert_eq!(replace_hosts(&cell.survey()), [(3, Some(peer_host))]);
}

/// Lists `host` in `state` in the directory the next survey reads.
fn list_host(cell: &mut Cell, host: Host, state: DirectoryState) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.version += 1;
    let at = listing.hosts.iter().position(|entry| entry.host == host);
    listing.hosts[at.unwrap()].state = state;
    cell.fixture.listing = Some(listing);
}

#[test]
fn a_replacement_whose_row_states_its_layout_on_a_later_listing_is_read_on_that_survey() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    let active = cell.shard(1).active;
    let unrecorded = tagged_volume(&mut cell, "vol-0e", None);
    let layout = crate::failover::sim::layout();
    cell.fixture.world.shape(first, UNITS, None);
    list_shard_1(&mut cell, false);
    cell.restart();
    let (_, untagged) = survey_reads(&mut cell);
    assert_eq!(untagged.last(), Some(&Key::Volume(unrecorded)));
    assert!(!untagged.contains(&Key::Volume(first)), "{untagged:?}");
    cell.fixture.world.shape(first, UNITS, Some(layout));
    cell.now_us += TICK;
    let (_, tagged) = survey_reads(&mut cell);
    let records = [
        Key::Volume(unrecorded),
        Key::Volume(first),
        Key::Shard(shard(1)),
        Key::Volume(active),
        Key::Replacement(shard(1)),
        Key::Volume(first),
    ];
    assert!(tagged.ends_with(&records), "{tagged:?}");
    let planned = first_planned(&mut cell);
    assert_eq!(replace_hosts(&planned), [(3, None)]);
    cell.fixture.headroom.attachments = gauge(61);
    assert_eq!(replace_hosts(&cell.survey()), [(3, Some(owner))]);
}

#[test]
fn a_shard_listed_with_its_receipt_unread_leaves_its_volume_to_the_next_pass() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    let instance = super::directory::instance(owner.get());
    cell.fixture.world.attach(first, instance);
    let receipt = Key::Replacement(shard(1));
    let stored = cell.store().0.borrow().current(&receipt).cloned().unwrap();
    super::loss::garble(cell.store(), receipt);
    list_shard_1(&mut cell, false);
    cell.restart();
    cell.survey();
    cell.now_us += TICK;
    list_shard_1(&mut cell, true);
    let (listed, reads) = survey_reads(&mut cell);
    let of_shard_1 = reads.iter().filter(|key| **key == Key::Shard(shard(1)));
    assert_eq!(of_shard_1.count(), 1, "the survey's own read: {reads:?}");
    assert_eq!(replace_hosts(&listed), [(u32::MAX, None); 0]);
    cell.now_us += TICK;
    list_shard_1(&mut cell, false);
    super::loss::overwrite(cell.store(), receipt, stored.value);
    let (_, restored) = survey_reads(&mut cell);
    assert!(restored.contains(&receipt), "{restored:?}");
    let planned = first_planned(&mut cell);
    assert_eq!(replace_hosts(&planned), [(3, None)], "the restored receipt");
    cell.fixture.headroom.attachments = gauge(61);
    assert_eq!(replace_hosts(&cell.survey()), [(3, Some(owner))]);
}

#[test]
fn an_owed_restart_read_leaves_a_recorded_replacement_its_host() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    let other = tagged_volume(&mut cell, "vol-0e", Some(owner));
    cell.restart();
    cell.faults.borrow_mut().unread = Some(Key::Volume(other));
    cell.fixture.headroom.attachments = gauge(40);
    let owed = first_planned(&mut cell);
    assert_eq!(replace_hosts(&owed), [(1, Some(owner)), (3, None)]);
    assert_eq!(attachers(&cell, first), [owner]);
    cell.faults.borrow_mut().unread = None;
    cell.now_us += TICK;
    let settled = cell.survey();
    assert_eq!(
        replace_hosts(&settled),
        [(1, Some(owner)), (3, Some(owner))]
    );
}

#[test]
fn an_attach_record_write_of_unknown_outcome_owes_its_slot_from_the_write_while_its_shard_is_omitted()
 {
    for history in ["lost", "committed", "parked", "untagged"] {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot(false);
        list_shard_1(&mut cell, false);
        cell.restart();
        cell.survey();
        cell.now_us += TICK;
        list_shard_1(&mut cell, true);
        cell.fixture.headroom.attachments = gauge(62);
        let planned = first_planned(&mut cell);
        assert_eq!(replace_hosts(&planned), [(1, Some(owner)), (3, None)]);
        cell.fault_next(match history {
            "parked" => Arm::Hold,
            _ => Arm::Timeout {
                commit: history != "lost",
            },
        });
        let (_, outcomes) = cell.tick();
        let unknown = Verdict::Wait(Reason::Unknown);
        assert_eq!(replace_step(&outcomes, 1), (Some(owner), unknown, None));
        let written = usize::from(matches!(history, "committed" | "untagged"));
        assert_eq!(attachers(&cell, first).len(), written, "{history}");
        list_shard_1(&mut cell, false);
        if history == "untagged" {
            cell.fixture.world.shape(first, UNITS, None);
        }
        let max_us = cell.bounds.config().debt_max_us;
        let charged = |cell: &Cell| {
            let debts = cell.zone.survey.debts.by_host(cell.now_us, max_us);
            debts.into_iter().collect::<Vec<_>>()
        };
        let (omitted, reads) = survey_reads(&mut cell);
        assert!(reads.contains(&Key::Volume(first)), "{history}: {reads:?}");
        assert_eq!(replace_hosts(&omitted), [(3, None)], "{history}");
        assert_eq!(charged(&cell), [(owner, 1)], "{history}");
        if history == "parked" {
            cell.store().release();
            assert_eq!(attachers(&cell, first), [owner]);
            cell.now_us += TICK;
            let (released, reads) = survey_reads(&mut cell);
            assert!(reads.contains(&Key::Volume(first)), "{reads:?}");
            assert_eq!(replace_hosts(&released), [(3, None)]);
            assert_eq!(charged(&cell), [(owner, 1)]);
        }
    }
}

#[test]
fn an_attach_record_write_that_commits_behind_the_one_read_of_its_record_stays_charged() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot(false);
    list_shard_1(&mut cell, false);
    cell.restart();
    cell.survey();
    cell.now_us += TICK;
    list_shard_1(&mut cell, true);
    cell.fixture.headroom.attachments = gauge(62);
    let planned = first_planned(&mut cell);
    assert_eq!(replace_hosts(&planned), [(1, Some(owner)), (3, None)]);
    cell.fault_next(Arm::Hold);
    let (_, outcomes) = cell.tick();
    let unknown = Verdict::Wait(Reason::Unknown);
    assert_eq!(replace_step(&outcomes, 1), (Some(owner), unknown, None));
    assert_eq!(attachers(&cell, first), [owner; 0]);
    list_shard_1(&mut cell, false);
    cell.fixture.world.shape(first, UNITS, None);
    let (_, reads) = survey_reads(&mut cell);
    assert!(reads.contains(&Key::Volume(first)), "{reads:?}");
    cell.store().release();
    assert_eq!(attachers(&cell, first), [owner]);
    cell.now_us += TICK;
    let (released, reads) = survey_reads(&mut cell);
    assert!(!reads.contains(&Key::Volume(first)), "{reads:?}");
    assert_eq!(replace_hosts(&released), [(3, None)]);
    let max_us = cell.bounds.config().debt_max_us;
    let charged = cell.zone.survey.debts.by_host(cell.now_us, max_us);
    assert_eq!(charged.into_iter().collect::<Vec<_>>(), [(owner, 1)]);
}

#[test]
fn a_volume_an_unanswered_survey_leaves_unread_is_read_when_its_row_states_no_layout() {
    let OneSlot {
        mut cell, owner, ..
    } = one_slot_recorded();
    let active = cell.shard(1).active;
    list_shard_1(&mut cell, false);
    cell.restart();
    cell.fixture.headroom.attachments = gauge(40);
    let planned = first_planned(&mut cell);
    assert_eq!(replace_hosts(&planned), [(3, Some(owner))]);
    let other = tagged_volume(&mut cell, "vol-0e", Some(owner));
    cell.faults.borrow_mut().unread = Some(Key::Volume(active));
    cell.now_us += TICK;
    let (unanswered, reads) = survey_reads(&mut cell);
    assert!(!reads.contains(&Key::Volume(other)), "{reads:?}");
    assert_eq!(replace_hosts(&unanswered), [(3, None)]);
    cell.fixture.world.shape(other, UNITS, None);
    cell.now_us += TICK;
    let untagged = cell.survey();
    assert_eq!(replace_hosts(&untagged), [(3, None)]);
    cell.faults.borrow_mut().unread = None;
    cell.now_us += TICK;
    let (answered, reads) = survey_reads(&mut cell);
    assert!(reads.contains(&Key::Volume(other)), "{reads:?}");
    assert_eq!(replace_hosts(&answered), [(3, Some(owner))]);
    cell.now_us += TICK;
    let (_, reads) = survey_reads(&mut cell);
    assert!(!reads.contains(&Key::Volume(other)), "{reads:?}");
}

#[test]
fn a_receipt_written_behind_a_pass_s_read_of_its_due_volumes_starts_its_debt_at_that_survey() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot(false);
    let receipt = Key::Replacement(shard(1));
    let created = cell.store().0.borrow().current(&receipt).cloned().unwrap();
    let mut issued: Receipt = stored(cell.store(), receipt);
    issued.phase = Phase::Issued;
    super::loss::overwrite(cell.store(), receipt, issued.encoded(&receipt).unwrap());
    let ahead = tagged_volume(&mut cell, "vol-0e", Some(owner));
    assert!(ahead < first);
    list_shard_1(&mut cell, false);
    cell.restart();
    let store = cell.store().clone();
    let raced = Box::new(move || {
        super::loss::overwrite(&store, receipt, created.value);
        let era = crate::failover::records::ERA;
        let mut other = Reconciler::new(reconciler_client(&store));
        other.record_attach(first, owner, era).unwrap();
    });
    cell.faults.borrow_mut().before = Some((Key::Shard(shard(1)), raced));
    cell.fixture.headroom.attachments = gauge(62);
    let (_, reads) = survey_reads(&mut cell);
    let of_shard_1 = reads.iter().filter(|key| **key == Key::Shard(shard(1)));
    assert_eq!(of_shard_1.count(), 1, "{reads:?}");
    let at = |key: Key| reads.iter().position(|read| *read == key).unwrap();
    assert!(
        at(Key::Volume(first)) < at(Key::Shard(shard(1))),
        "{reads:?}"
    );
    assert_eq!(attachers(&cell, first), [owner]);
    let max_us = cell.bounds.config().debt_max_us;
    let charged = |cell: &Cell| {
        let debts = cell.zone.survey.debts.by_host(cell.now_us, max_us);
        debts.into_iter().collect::<Vec<_>>()
    };
    assert_eq!(
        charged(&cell),
        [(owner, 1)],
        "the omitted shard's records, read behind the write, name the volume: a pass that judges the volume by \
         its own read of the record, made ahead of the write, starts no debt"
    );
    cell.now_us += TICK;
    let (_, reads) = survey_reads(&mut cell);
    assert!(reads.contains(&Key::Shard(shard(1))), "{reads:?}");
    assert_eq!(charged(&cell), [(owner, 1)]);
    let planned = first_planned(&mut cell);
    assert_eq!(replace_hosts(&planned), [(3, None)]);
    cell.fixture.headroom.attachments = gauge(61);
    assert_eq!(replace_hosts(&cell.survey()), [(3, Some(owner))]);
}

#[test]
fn a_survey_that_makes_no_pass_holds_each_new_slot_while_its_listing_names_an_unread_volume() {
    let OneSlot {
        mut cell, owner, ..
    } = one_slot_recorded();
    let active = cell.shard(1).active;
    list_shard_1(&mut cell, false);
    cell.restart();
    cell.fixture.headroom.attachments = gauge(40);
    let planned = first_planned(&mut cell);
    assert_eq!(replace_hosts(&planned), [(3, Some(owner))]);
    let other = tagged_volume(&mut cell, "vol-0e", Some(owner));
    cell.faults.borrow_mut().unread = Some(Key::Volume(active));
    cell.now_us += TICK;
    let (unanswered, reads) = survey_reads(&mut cell);
    assert!(!reads.contains(&Key::Volume(other)), "{reads:?}");
    assert_eq!(replace_hosts(&unanswered), [(3, None)]);
    cell.faults.borrow_mut().unread = None;
    cell.now_us += TICK;
    let (answered, reads) = survey_reads(&mut cell);
    assert!(reads.contains(&Key::Volume(other)), "{reads:?}");
    assert_eq!(replace_hosts(&answered), [(3, Some(owner))]);
}

#[test]
fn a_volume_a_pass_could_not_read_stays_unread_when_its_row_states_no_layout() {
    let OneSlot {
        mut cell, owner, ..
    } = one_slot_recorded();
    let other = tagged_volume(&mut cell, "vol-0e", Some(owner));
    cell.restart();
    cell.faults.borrow_mut().unread = Some(Key::Volume(other));
    cell.fixture.headroom.attachments = gauge(40);
    let owed = first_planned(&mut cell);
    assert_eq!(replace_hosts(&owed), [(1, Some(owner)), (3, None)]);
    cell.fixture.world.shape(other, UNITS, None);
    cell.now_us += TICK;
    let untagged = cell.survey();
    assert_eq!(replace_hosts(&untagged), [(1, Some(owner)), (3, None)]);
    cell.faults.borrow_mut().unread = None;
    cell.now_us += TICK;
    let (read, reads) = survey_reads(&mut cell);
    assert!(reads.contains(&Key::Volume(other)), "{reads:?}");
    assert_eq!(replace_hosts(&read), [(1, Some(owner)), (3, Some(owner))]);
}

#[test]
fn a_survey_that_reads_no_listing_leaves_each_volume_of_the_last_listing_unread() {
    let OneSlot {
        mut cell, owner, ..
    } = one_slot_recorded();
    let unrecorded = tagged_volume(&mut cell, "vol-0e", None);
    list_shard_1(&mut cell, false);
    cell.restart();
    cell.fixture.headroom.attachments = gauge(40);
    let planned = first_planned(&mut cell);
    assert_eq!(replace_hosts(&planned), [(3, Some(owner))]);
    assert!(!cell.zone.survey.debts.unread());
    cell.fixture.world.faults.volumes = true;
    cell.now_us += TICK;
    let (_, reads) = survey_reads(&mut cell);
    assert!(!reads.contains(&Key::Volume(unrecorded)), "{reads:?}");
    assert!(cell.zone.survey.debts.unread());
    cell.fixture.world.faults.volumes = false;
    cell.fixture.world.shape(unrecorded, UNITS, None);
    cell.now_us += TICK;
    let (listed, reads) = survey_reads(&mut cell);
    assert!(reads.contains(&Key::Volume(unrecorded)), "{reads:?}");
    assert!(!cell.zone.survey.debts.unread());
    assert_eq!(replace_hosts(&listed), [(3, Some(owner))]);
}

#[test]
fn a_failed_read_of_a_volume_whose_debt_the_survey_ends_holds_each_new_slot() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    let instance = super::directory::instance(owner.get());
    cell.fixture.world.attach(first, instance);
    let receipt = Key::Replacement(shard(1));
    let mut issued: Receipt = stored(cell.store(), receipt);
    issued.phase = Phase::Issued;
    list_shard_1(&mut cell, false);
    cell.restart();
    cell.faults.borrow_mut().unread = Some(receipt);
    cell.fixture.headroom.attachments = gauge(40);
    let named = first_planned(&mut cell);
    assert_eq!(replace_hosts(&named), [(3, Some(owner))]);
    let max_us = cell.bounds.config().debt_max_us;
    let charged = |cell: &Cell| {
        let debts = cell.zone.survey.debts.by_host(cell.now_us, max_us);
        debts.into_iter().collect::<Vec<_>>()
    };
    assert_eq!(charged(&cell), [(owner, 1)]);
    super::loss::overwrite(cell.store(), receipt, issued.encoded(&receipt).unwrap());
    list_shard_1(&mut cell, true);
    cell.faults.borrow_mut().unread = Some(Key::Volume(first));
    cell.now_us += TICK;
    let ended = cell.survey();
    assert_eq!(charged(&cell), [(owner, 0); 0]);
    assert!(cell.zone.survey.debts.unread());
    assert_eq!(replace_hosts(&ended), [(1, None), (3, None)]);
    cell.faults.borrow_mut().unread = None;
    cell.now_us += TICK;
    assert_eq!(replace_hosts(&cell.survey()), [(1, None), (3, Some(owner))]);
}

#[test]
fn a_failed_read_of_a_volume_whose_debt_the_loop_holds_keeps_no_other_slot() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot_recorded();
    let instance = super::directory::instance(owner.get());
    cell.fixture.world.attach(first, instance);
    list_shard_1(&mut cell, false);
    cell.restart();
    cell.faults.borrow_mut().unread = Some(Key::Replacement(shard(1)));
    cell.fixture.headroom.attachments = gauge(40);
    let named = first_planned(&mut cell);
    assert_eq!(replace_hosts(&named), [(3, Some(owner))]);
    cell.faults.borrow_mut().unread = Some(Key::Volume(first));
    cell.now_us += TICK;
    let (unread, reads) = survey_reads(&mut cell);
    assert!(!reads.contains(&Key::Volume(first)), "{reads:?}");
    assert_eq!(replace_hosts(&unread), [(3, Some(owner))]);
    cell.fixture.headroom.attachments = gauge(62);
    assert_eq!(replace_hosts(&cell.survey()), [(3, None)]);
}

#[test]
fn a_restart_read_keeps_a_listed_shard_s_volume_that_the_receipt_names_behind_the_survey_s_read() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot(false);
    let receipt = Key::Replacement(shard(1));
    let created = cell.store().0.borrow().current(&receipt).cloned().unwrap();
    let mut issued: Receipt = stored(cell.store(), receipt);
    issued.phase = Phase::Issued;
    super::loss::overwrite(cell.store(), receipt, issued.encoded(&receipt).unwrap());
    cell.restart();
    let store = cell.store().clone();
    let raced = Box::new(move || {
        super::loss::overwrite(&store, receipt, created.value);
        let era = crate::failover::records::ERA;
        let mut other = Reconciler::new(reconciler_client(&store));
        other.record_attach(first, owner, era).unwrap();
    });
    cell.faults.borrow_mut().before = Some((Key::Volume(first), raced));
    cell.fixture.headroom.attachments = gauge(62);
    let (_, reads) = survey_reads(&mut cell);
    assert!(reads.contains(&Key::Volume(first)), "{reads:?}");
    assert_eq!(attachers(&cell, first), [owner]);
    let max_us = cell.bounds.config().debt_max_us;
    let charged = cell.zone.survey.debts.by_host(cell.now_us, max_us);
    assert_eq!(charged.into_iter().collect::<Vec<_>>(), [(owner, 1)]);
    list_shard_1(&mut cell, false);
    let omitted = first_planned(&mut cell);
    assert_eq!(replace_hosts(&omitted), [(3, None)]);
}

#[test]
fn a_debt_the_restart_read_starts_behind_a_listed_shard_s_read_charges_that_survey_s_plan() {
    let OneSlot {
        mut cell,
        owner,
        first,
        ..
    } = one_slot(false);
    let receipt = Key::Replacement(shard(1));
    let created = cell.store().0.borrow().current(&receipt).cloned().unwrap();
    let mut issued: Receipt = stored(cell.store(), receipt);
    issued.phase = Phase::Issued;
    super::loss::overwrite(cell.store(), receipt, issued.encoded(&receipt).unwrap());
    let layout = crate::failover::sim::layout();
    cell.fixture.world.shape(first, UNITS, None);
    cell.restart();
    cell.fixture.headroom.attachments = gauge(62);
    let untagged = first_planned(&mut cell);
    assert_eq!(replace_hosts(&untagged), [(1, None), (3, Some(owner))]);
    assert!(!cell.zone.survey.debts.unread());
    let store = cell.store().clone();
    let raced = Box::new(move || {
        super::loss::overwrite(&store, receipt, created.value);
        let era = crate::failover::records::ERA;
        let mut other = Reconciler::new(reconciler_client(&store));
        other.record_attach(first, owner, era).unwrap();
    });
    cell.fixture.world.shape(first, UNITS, Some(layout));
    cell.faults.borrow_mut().before = Some((Key::Volume(first), raced));
    cell.now_us += TICK;
    let (raced, reads) = survey_reads(&mut cell);
    assert!(reads.contains(&Key::Volume(first)), "{reads:?}");
    assert_eq!(attachers(&cell, first), [owner]);
    let max_us = cell.bounds.config().debt_max_us;
    let charged = |cell: &Cell| {
        let debts = cell.zone.survey.debts.by_host(cell.now_us, max_us);
        debts.into_iter().collect::<Vec<_>>()
    };
    assert_eq!(replace_hosts(&raced), [(1, None), (3, None)]);
    assert!(!cell.zone.survey.debts.unread());
    assert_eq!(charged(&cell), [(owner, 1)]);
    cell.now_us += TICK;
    let listed = cell.survey();
    assert_eq!(replace_hosts(&listed), [(1, Some(owner)), (3, None)]);
    assert_eq!(charged(&cell), [(owner, 1)]);
    cell.fixture.headroom.attachments = gauge(61);
    let roomier = cell.survey();
    assert_eq!(
        replace_hosts(&roomier),
        [(1, Some(owner)), (3, Some(owner))]
    );
}

#[test]
fn an_owed_restart_read_admits_no_standby_whose_attach_the_record_holds() {
    use crate::failover::report::{Gauge, RecordedRole};
    for attachments in [gauge(40), Gauge::known(0, u64::MAX)] {
        let Exposed {
            mut cell, attacher, ..
        } = exposed_beside_a_debt();
        let active = cell.shard(2).active;
        plant_volume(&cell, 2, |held| {
            let era = crate::failover::records::ERA;
            held.push(EventKind::Attach, attacher, era).unwrap();
        });
        let standby = VolumeEntry {
            shard: shard(2),
            ..crate::failover::report::tests::bare(active.as_str(), RecordedRole::Standby)
        };
        let other = tagged_volume(&mut cell, "vol-0e", Some(attacher));
        cell.restart();
        cell.faults.borrow_mut().unread = Some(Key::Volume(other));
        cell.fixture.headroom.attachments = attachments;
        let listed = |cell: &mut Cell| {
            cell.survey_of(|at| match crate::failover::sim::host(at) == attacher {
                true => vec![standby],
                false => Vec::new(),
            })
        };
        let mut owed = listed(&mut cell);
        for _ in 0..20 {
            if state_of(owed.plan(), 2).1 != Some(Blocker::LossUnconfirmed) {
                break;
            }
            cell.now_us += 10 * S;
            owed = listed(&mut cell);
        }
        let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
        assert_eq!(state_of(owed.plan(), 2), refused, "{attachments:?}");
        assert_eq!(reserved_on(&owed, attacher), [0; 0], "{attachments:?}");
        cell.faults.borrow_mut().unread = None;
        cell.now_us += TICK;
        let read = listed(&mut cell);
        assert_eq!(reserved_on(&read, attacher), [2], "{attachments:?}");
    }
}

#[test]
fn an_attach_record_whose_debt_ended_on_absent_listings_starts_no_second_debt() {
    for history in ["unrequested", "superseded", "named"] {
        let OneSlot {
            mut cell,
            owner,
            first,
            ..
        } = one_slot_recorded();
        let stopped = match history {
            "named" => Verdict::Alarm(Reason::Foreign),
            _ => Verdict::Alarm(Reason::Spare),
        };
        if history != "unrequested" {
            requested(&mut cell);
        }
        let other = (history != "named").then(|| {
            let other = own_spare_on(&cell, owner);
            cell.fixture.world.volume(other, in_use());
            other
        });
        let (_, outcomes) = cell.tick();
        match history {
            "named" => assert_eq!(replace_step(&outcomes, 1).2, Some(Replaced::Named)),
            _ => assert_eq!(replace_step(&outcomes, 1), (Some(owner), stopped, None)),
        }
        let instance = super::directory::instance(owner.get());
        cell.fixture.world.detach(first, instance);
        let held = [(1, Some(owner)), (3, None)];
        let free = [(1, Some(owner)), (3, Some(owner))];
        assert_eq!(replace_hosts(&cell.survey()), held, "{history}");
        let settle = cell.bounds.config().detach_settle_us / TICK;
        let rounds = surveys_until_free(&mut cell, owner);
        assert!(
            (settle..=settle + 1).contains(&rounds),
            "{history}: {rounds}"
        );
        let requests = attach_requests(&cell, first);
        for round in 0..3 {
            assert_eq!(step_of_shard_1(&mut cell), (Some(owner), stopped, None));
            cell.now_us += TICK;
            let later = cell.survey();
            assert_eq!(replace_hosts(&later), free, "{history}: survey {round}");
        }
        assert_eq!(attach_requests(&cell, first), requests, "{history}");
        let Some(other) = other else {
            continue;
        };
        clear_spare(&cell, other);
        assert_eq!(replace_hosts(&cell.survey()), free, "{history}: due again");
        let sent = Replaced::Requested(AttachReply::Accepted);
        assert_eq!(step_of_shard_1(&mut cell).2, Some(sent), "{history}");
        assert_eq!(attach_requests(&cell, first), requests + 1, "{history}");
        cell.now_us += TICK;
        assert_eq!(replace_hosts(&cell.survey()), free, "{history}: requested");
    }
}

#[test]
fn a_failed_attach_record_write_keeps_no_replacement_on_a_host_the_plan_refuses() {
    use crate::failover::rollout::{Bounds, MoveId};
    for case in ["lost", "draining", "moving"] {
        let (mut cell, lost) = lost_zone();
        let replacement = created(&mut cell);
        cell.fault_next(Arm::Timeout { commit: false });
        let (survey, outcomes) = cell.tick();
        let first = replace_host_of(&survey, 1).expect("the plan chose a host");
        assert_eq!(first, lost.owner);
        let unknown = Verdict::Wait(Reason::Unknown);
        assert_eq!(replace_step(&outcomes, 1), (Some(first), unknown, None));
        match case {
            "lost" => cell.lose(first.get()),
            "draining" => cell.drain(first),
            _ => {
                let gate = StandbyGate::qualified();
                let bounds =
                    Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
                let deadline = core::num::NonZeroU32::new(20_000_000).unwrap();
                assert_eq!(cell.zone.open_served(&gate, bounds, deadline, 100), Ok(()));
                let moves = vec![(first, MoveId::new([7; 16]))];
                let restored = cell
                    .zone
                    .rebuild_deploy(Vec::new(), moves, None, cell.now_us);
                assert_eq!(restored, Some(Ok(())));
            }
        }
        let mut moved = None;
        for _ in 0..20 {
            let (survey, outcomes) = cell.tick();
            let host = replace_hosts(&survey).first().and_then(|step| step.1);
            if host.is_some_and(|host| host != first) {
                moved = Some((host, replace_step(&outcomes, 1)));
                break;
            }
            assert!(record_of(&cell, replacement).events.is_empty(), "{case}");
        }
        let (host, step) = moved.unwrap_or_else(|| panic!("{case}: the plan names no other host"));
        let recorded = (host, Verdict::Advance, Some(Replaced::Recorded));
        assert_eq!(step, recorded, "{case}");
        assert_eq!(attachers(&cell, replacement), [host.unwrap()], "{case}");
    }
}

#[test]
fn a_replacement_on_its_shard_s_census_host_needs_a_slot_beside_that_reservation() {
    let mut cell = Cell::with(2, 3, true, super::config::config_of(8).validate().unwrap());
    cell.run_until(200, Cell::designated);
    cell.fixture.waiting = false;
    let lost = cell.shard(1);
    let standby = lost.standby.unwrap();
    let census = super::actuate::census_of(cell.store()).unwrap();
    let named: Vec<u32> = (1..=3)
        .filter(|&number| census.slot(shard(number)).map(|slot| slot.host) == Some(standby))
        .collect();
    assert_eq!(named, [1, 3], "the census names the standby for two shards");
    let layout = crate::failover::sim::layout();
    open_with(&mut cell, &lost, layout, true);
    cell.fixture.world.volume(lost.active, error());
    cell.drain(lost.owner);
    cell.fixture.headroom.attachments = gauge(63);
    let replacement = created(&mut cell);
    assert!(record_of(&cell, replacement).events.is_empty());
    cell.fixture.headroom.attachments = gauge(62);
    let one_free = cell.survey();
    assert_eq!(replace_hosts(&one_free), [(1, None)]);
    cell.fixture.headroom.attachments = gauge(61);
    let two_free = cell.survey();
    assert_eq!(replace_hosts(&two_free), [(1, Some(standby))]);
}

/// The handoff targets shard 2 to isolate the gate's response to shard 1's replacement. The deploy phase of the
/// next actuation determines whether the gate holds shard 2's handoff.
pub(super) fn queue_handoff(cell: &mut Cell) {
    use crate::failover::report::ExitOperation;
    use crate::failover::rollout::{Bounds, Command};
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let deadline = core::num::NonZeroU32::new(20_000_000).unwrap();
    let opened = cell.zone.open_served(&gate, bounds, deadline, 100);
    assert_eq!(opened, Ok(()));
    let rebuilt = cell
        .zone
        .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    let unrelated = cell.shard(2);
    let handoff = Command::Handoff {
        id: ExitOperation::new([7; 16]).unwrap(),
        shard: unrelated.shard,
        generation: unrelated.generation,
        attempts: unrelated.attempts,
    };
    cell.zone.command(handoff).unwrap();
}

/// REPLACE and the deploy phase: shard 1 holds a created replacement with no attach event, and the gate takes a
/// handoff of shard 2 on the tick whose plan names that replacement's host. With no other spare the step writes
/// the replacement's attach record, the deploy phase reads it as a designation and the gate refuses the handoff
/// `Enrolling`. With another spare named under that host the step keeps its host and raises `Spare`, the deploy
/// phase reads no designation and the gate admits the handoff.
#[test]
fn a_replacement_another_spare_supersedes_holds_no_handoff_of_another_shard() {
    use crate::failover::rollout::{Decision, Reason as Hold};
    for superseded in [false, true] {
        let case = format!("superseded {superseded}");
        let (mut cell, _lost) = lost_zone();
        let replacement = created(&mut cell);
        queue_handoff(&mut cell);
        let planned = cell.survey();
        let attacher = replace_hosts(&planned)[0]
            .1
            .expect("the replacement's host");
        if superseded {
            let other = own_spare_on(&cell, attacher);
            cell.fixture.world.volume(other, in_use());
        }
        let survey = super::deploy::surveyed_as(&mut cell, |_| {});
        let outcomes = cell.actuate(&survey);
        assert_eq!(replace_host(&outcomes), Some(attacher), "{case}");
        assert_eq!(cell.zone.designates(&survey), !superseded, "{case}");
        let decisions = cell.zone.deployed().unwrap().decisions.clone();
        if superseded {
            assert_eq!(
                replace_verdict(&outcomes),
                Some(Verdict::Alarm(Reason::Spare)),
                "{case}"
            );
            assert!(
                matches!(decisions[..], [Decision::Admitted(_)]),
                "{case}: {decisions:?}"
            );
            assert!(record_of(&cell, replacement).events.is_empty(), "{case}");
        } else {
            assert_eq!(effects(&outcomes), [Replaced::Recorded], "{case}");
            assert_eq!(decisions, [Decision::Refused(Hold::Enrolling)], "{case}");
        }
    }
}

/// PLANNED-HOST: actuation uses the surveyed host; the next survey incorporates a peer's later attach event.
/// The gate bases handoff admission on the survey's designation.
#[test]
fn an_attach_event_written_after_the_survey_acts_on_the_planned_host_alone() {
    use crate::failover::records::ERA;
    use crate::failover::rollout::{Decision, Reason as Hold};
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Row {
        Requests,
        Names,
        Differs,
        DiffersNames,
        Same,
    }
    let rows = [
        Row::Requests,
        Row::Names,
        Row::Differs,
        Row::DiffersNames,
        Row::Same,
    ];
    for row in rows {
        let case = format!("{row:?}");
        let (mut cell, lost) = lost_zone();
        let replacement = created(&mut cell);
        queue_handoff(&mut cell);
        let owner = lost.owner;
        let another = (1..=cell.fixture.hosts)
            .map(crate::failover::sim::host)
            .find(|host| *host != owner);
        let (planned, recorded) = match row {
            Row::Requests | Row::Names => (None, owner),
            Row::Differs | Row::DiffersNames => (Some(owner), another.unwrap()),
            Row::Same => (Some(owner), owner),
        };
        let listed = super::directory::instance(recorded.get());
        if planned.is_none() {
            cell.fixture.headroom.attachments = gauge(64);
        }
        if row == Row::Names {
            cell.fixture.world.attach(replacement, listed);
        }
        let survey = super::deploy::surveyed_as(&mut cell, |_| {});
        assert_eq!(replace_hosts(&survey), [(1, planned)], "{case}");
        assert_eq!(cell.zone.designates(&survey), planned.is_some(), "{case}");
        let written = peer(&cell).record_attach(replacement, recorded, ERA);
        assert!(written.is_ok(), "{case}: {written:?}");
        if row == Row::DiffersNames {
            cell.fixture.world.attach(replacement, listed);
        }
        let before = record_of(&cell, replacement);
        assert_eq!(attachers(&cell, replacement), [recorded], "{case}");
        let sent = |cell: &Cell| {
            let calls = cell.attach_calls().into_iter();
            let ours = calls.filter(|(volume, _)| *volume == replacement);
            ours.map(|(_, instance)| instance).collect::<Vec<_>>()
        };
        let outcomes = cell.actuate(&survey);
        let decisions = cell.zone.deployed().unwrap().decisions.clone();
        match planned {
            None => assert!(
                matches!(decisions[..], [Decision::Admitted(_)]),
                "{case}: {decisions:?}"
            ),
            Some(_) => assert_eq!(decisions, [Decision::Refused(Hold::Enrolling)], "{case}"),
        }
        let requested = Some(Replaced::Requested(AttachReply::Accepted));
        if row == Row::Same {
            let acted = (planned, Verdict::Advance, requested);
            assert_eq!(replace_step(&outcomes, 1), acted, "{case}");
            assert_eq!(sent(&cell), [listed], "{case}");
            continue;
        }
        assert_eq!(
            replace_step(&outcomes, 1),
            (planned, Verdict::Wait(Reason::Moved), None),
            "{case}"
        );
        assert_eq!(sent(&cell), [], "{case}");
        assert_eq!(cell.shard(1).spare, None, "{case}");
        assert_eq!(record_of(&cell, replacement), before, "{case}");
        cell.after_actuate();
        let next = super::deploy::surveyed_as(&mut cell, |_| {});
        assert_eq!(replace_hosts(&next), [(1, Some(recorded))], "{case}");
        assert!(cell.zone.designates(&next), "{case}");
        let outcomes = cell.actuate(&next);
        let names = matches!(row, Row::Names | Row::DiffersNames);
        let effect = match names {
            true => Some(Replaced::Named),
            false => requested,
        };
        assert_eq!(
            replace_step(&outcomes, 1),
            (Some(recorded), Verdict::Advance, effect),
            "{case}"
        );
        match names {
            true => assert_eq!(cell.shard(1).spare, Some((replacement, recorded)), "{case}"),
            false => assert_eq!(sent(&cell), [listed], "{case}"),
        }
    }
}

/// A retired replacement keeps its step, its host and its `Foreign` alarm, and the gate admits shard 2's handoff.
/// When the survey lacks the replacement record, the gate counts the step as a designation.
#[test]
fn a_retired_replacement_holds_no_handoff_of_another_shard() {
    use crate::failover::rollout::{Decision, Reason as Hold};
    let foreign = crate::failover::attachments::InstanceId::new("i-0000beef").unwrap();
    for retired in [false, true] {
        let case = format!("retired {retired}");
        let (mut cell, lost) = lost_zone();
        let replacement = attached(&mut cell);
        let attacher = record_of(&cell, replacement).events[0].host;
        if retired {
            cell.fixture.world.attach(replacement, foreign);
            let (_, outcomes) = cell.tick();
            let rejected = (
                Some(attacher),
                Verdict::Alarm(Reason::Foreign),
                Some(Replaced::Rejected),
            );
            assert_eq!(replace_step(&outcomes, 1), rejected, "{case}");
            cell.fixture.world.detach(replacement, foreign);
        }
        let state = record_of(&cell, replacement).state;
        assert_eq!(state == VolumeState::Retired, retired, "{case}: {state:?}");
        queue_handoff(&mut cell);
        let survey = super::deploy::surveyed_as(&mut cell, |_| {});
        assert_eq!(replace_hosts(&survey), [(1, Some(attacher))], "{case}");
        assert_eq!(cell.zone.designates(&survey), !retired, "{case}");
        let mut unread = survey.clone();
        let view = unread.edit().observation.zone.as_mut().unwrap();
        let seen = view.shards.iter_mut().find(|seen| seen.shard == shard(1));
        let Ok(Some(records)) = &mut seen.unwrap().records else {
            panic!("{case}: the survey read shard 1");
        };
        assert_eq!(
            records.replacement.take().map(|held| held.volume),
            Some(replacement),
            "{case}"
        );
        assert!(cell.zone.designates(&unread), "{case}: a missing record");
        let mut named = survey.clone();
        let view = named.edit().observation.zone.as_mut().unwrap();
        let seen = view.shards.iter_mut().find(|seen| seen.shard == shard(1));
        let Ok(Some(records)) = &mut seen.unwrap().records else {
            panic!("{case}: the survey read shard 1");
        };
        records.spare = records.replacement.take();
        records.record.spare = Some((replacement, attacher));
        let view = named.edit().observation.zone.as_mut().unwrap();
        let rows = view.volumes.as_mut().unwrap().iter_mut();
        rows.filter(|row| row.volume == lost.active)
            .for_each(|row| row.attachments.clear());
        assert_eq!(
            cell.zone.designates(&named),
            !retired,
            "{case}: named spare"
        );
        let outcomes = cell.actuate(&survey);
        let decisions = cell.zone.deployed().unwrap().decisions.clone();
        if !retired {
            assert_eq!(effects(&outcomes), [Replaced::Named], "{case}");
            assert_eq!(decisions, [Decision::Refused(Hold::Enrolling)], "{case}");
            continue;
        }
        assert_eq!(
            replace_step(&outcomes, 1),
            (Some(attacher), Verdict::Alarm(Reason::Foreign), None),
            "{case}"
        );
        assert!(
            matches!(decisions[..], [Decision::Admitted(_)]),
            "{case}: {decisions:?}"
        );
        let now = cell.shard(1);
        assert_eq!(
            (now.generation, now.spare),
            (lost.generation, None),
            "{case}"
        );
        assert_eq!(
            receipt(&cell, 1).and_then(|held| held.phase.volume()),
            Some(replacement),
            "{case}: the receipt keeps the retired volume as created"
        );
    }
}

/// The gate admits shard 2's handoff when one condition of the survey blocks shard 1's hosted replacement step: a
/// receipt past the next generation, a loss short of its run of complete views, or an attaching host the view
/// refuses.
#[test]
fn a_step_the_survey_s_records_stop_holds_no_handoff_of_another_shard() {
    use crate::failover::rollout::{Decision, Reason as Hold};
    use crate::failover::zone_loop::evidence::{HostEvidence, loss_run};
    use crate::failover::zone_loop::plan::{complete_loss, next_generation};
    use crate::failover::zone_loop::replace::admits;
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Row {
        Acts,
        Ahead,
        Unconfirmed,
        Attacher,
    }
    for row in [Row::Acts, Row::Ahead, Row::Unconfirmed, Row::Attacher] {
        let case = format!("{row:?}");
        let (mut cell, lost) = lost_zone();
        let replacement = created(&mut cell);
        let before = record_of(&cell, replacement);
        if row == Row::Unconfirmed {
            let unknown = condition(ListedVolumeState::InUse, VolumeStatus::InsufficientData);
            cell.fixture.world.volume(volume(2), unknown);
            let (_, outcomes) = cell.tick();
            let waited = replace_verdict(&outcomes);
            assert_eq!(waited, Some(Verdict::Wait(Reason::Unconfirmed)), "{case}");
            cell.fixture.world.volume(volume(2), in_use());
        }
        queue_handoff(&mut cell);
        let mut survey = super::deploy::surveyed_as(&mut cell, |_| {});
        if row == Row::Ahead {
            let view = survey.edit().observation.zone.as_mut().unwrap();
            let seen = view.shards.iter_mut().find(|seen| seen.shard == shard(1));
            let Ok(Some(records)) = &mut seen.unwrap().records else {
                panic!("{case}: the survey read shard 1");
            };
            let ahead = lost.generation.get() + 2;
            records.receipt.as_mut().unwrap().request.generation =
                crate::net::ownership::ShardGeneration::new(ahead).unwrap();
        }
        if row == Row::Attacher {
            let view = survey.edit().observation.zone.as_mut().unwrap();
            let owner = view
                .hosts
                .iter_mut()
                .find(|seen| seen.entry.host == lost.owner);
            owner.unwrap().verdict = HostEvidence::Lost;
        }
        assert_eq!(replace_hosts(&survey), [(1, Some(lost.owner))], "{case}");
        let view = survey.observation().zone.as_ref().unwrap();
        let held = records(view, shard(1)).unwrap();
        let needed = loss_run(cell.bounds.config().loss_ticks);
        let stops = (
            !next_generation(&held.record, held.receipt.as_ref().unwrap()),
            !complete_loss(&held.judgement, needed),
            admits(view, &held.record, lost.owner).is_some(),
        );
        let expected = (
            row == Row::Ahead,
            row == Row::Unconfirmed,
            row == Row::Attacher,
        );
        assert_eq!(stops, expected, "{case}: one stop a row");
        assert_eq!(cell.zone.designates(&survey), row == Row::Acts, "{case}");
        let outcomes = cell.actuate(&survey);
        let decisions = cell.zone.deployed().unwrap().decisions.clone();
        let verdict = match row {
            Row::Acts => {
                assert_eq!(effects(&outcomes), [Replaced::Recorded], "{case}");
                assert_eq!(decisions, [Decision::Refused(Hold::Enrolling)], "{case}");
                continue;
            }
            Row::Ahead => Verdict::Alarm(Reason::Step(ReconcileError::Conflict)),
            Row::Unconfirmed => Verdict::Wait(Reason::Unconfirmed),
            Row::Attacher => Verdict::Alarm(Reason::Attacher),
        };
        assert_eq!(
            replace_step(&outcomes, 1),
            (Some(lost.owner), verdict, None),
            "{case}"
        );
        assert!(
            matches!(decisions[..], [Decision::Admitted(_)]),
            "{case}: {decisions:?}"
        );
        assert_eq!(record_of(&cell, replacement), before, "{case}");
        assert_eq!(attach_requests(&cell, replacement), 0, "{case}");
        let now = cell.shard(1);
        assert_eq!(
            (now.generation, now.spare),
            (lost.generation, None),
            "{case}"
        );
    }
}

/// CORRELATED-HOLD with a hold that latches after the survey, for each effect on a created replacement: the attach
/// record, the attach request, the rejection of a foreign-attached spare and the flip. The actuation of the survey waits on
/// the hold and leaves the volume record, the attach requests and the spare slot as they stood.
#[test]
fn a_hold_latched_after_the_survey_stops_each_effect_on_the_created_volume() {
    let gate = StandbyGate::qualified();
    let foreign = crate::failover::attachments::InstanceId::new("i-0000beef").unwrap();
    for case in ["record", "attach", "reject", "fence", "flip"] {
        let (mut cell, lost) = lost_zone();
        let replacement = match case {
            "record" => created(&mut cell),
            "attach" => recorded(&mut cell),
            "flip" => fenced(&mut cell),
            _ => named(&mut cell),
        };
        if case == "reject" {
            cell.fixture.world.attach(replacement, foreign);
        }
        let survey = cell.survey();
        let before = (record_of(&cell, replacement), cell.shard(1));
        let sent = cell.attach_calls().len();
        let detached = |event: &&Event| matches!(event, Event::Detach(..));
        let detaches = cell.fixture.world.events().iter().filter(detached).count();
        let held = receipt(&cell, 1).unwrap();
        assert!(peer(&cell).latch(&gate, held.request).unwrap().value().held);
        let outcomes = cell.actuate(&survey);
        assert_eq!(
            replace_verdict(&outcomes),
            Some(Verdict::Wait(Reason::Held)),
            "{case}"
        );
        assert_eq!(
            (record_of(&cell, replacement), cell.shard(1)),
            before,
            "{case}"
        );
        assert_eq!(cell.attach_calls().len(), sent, "{case}");
        let events = cell.fixture.world.events();
        assert_eq!(events.iter().filter(detached).count(), detaches, "{case}");
        let now = receipt(&cell, 1).unwrap();
        assert_eq!(
            (now.attempt, now.phase, now.held),
            (1, Phase::Created(replacement), true),
            "{case}"
        );
        assert_eq!(cell.shard(1).generation, lost.generation);
    }
}

/// VERIFY-BEFORE-NAMING keeps a rejection whose write failed: the listing of a named replacement shows a foreign
/// instance, the rejection's first write fails without committing, and the foreign instance leaves before the next
/// tick. The loop still retires the replacement on the later clean listing and never flips to it.
#[test]
fn a_failed_rejection_is_repeated_after_the_foreign_attachment_leaves() {
    let (mut cell, lost) = lost_zone();
    let replacement = named(&mut cell);
    let foreign = crate::failover::attachments::InstanceId::new("i-0000beef").unwrap();
    cell.fixture.world.attach(replacement, foreign);
    cell.fault_next(Arm::Timeout { commit: false });
    let (_, outcomes) = cell.tick();
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Wait(Reason::Unknown)),
        "the rejection's write fails"
    );
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Fresh);
    cell.fixture.world.detach(replacement, foreign);
    for _ in 0..20 {
        cell.tick();
    }
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    assert_eq!(cell.shard(1).spare, None);
    assert_eq!(cell.shard(1).generation, lost.generation);
    assert_eq!(flip_breach(&cell, &lost), None);
}

/// The rejected volumes live in the loop's memory, so a rejection lasts beyond its process only through the
/// replacement's retired state. The listing of a replacement shows a foreign instance, before its naming as spare or
/// after it, and the foreign instance leaves before the next tick. The control is the loop that keeps running after
/// the rejection's first write fails without committing: it retires the replacement on the later clean listing and
/// never flips to it. A process that stops at that uncommitted write, or after the write that removes the named
/// spare and before the retired state, takes the rejection with it: the restarted loop reads the replacement's
/// record unused and its listing clean, and flips to it.
#[test]
fn a_rejection_short_of_the_retired_state_ends_with_its_process() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Stop {
        Never,
        FirstWrite,
        SpareRemoved,
    }
    let foreign = crate::failover::attachments::InstanceId::new("i-0000beef").unwrap();
    let cases = [
        (false, Stop::Never),
        (false, Stop::FirstWrite),
        (true, Stop::Never),
        (true, Stop::FirstWrite),
        (true, Stop::SpareRemoved),
    ];
    for (after_naming, stop) in cases {
        let case = format!("after naming {after_naming}, stop {stop:?}");
        let (mut cell, lost) = lost_zone();
        let replacement = match after_naming {
            true => named(&mut cell),
            false => attached(&mut cell),
        };
        cell.fixture.world.attach(replacement, foreign);
        match stop {
            Stop::Never | Stop::FirstWrite => {
                cell.fault_next(Arm::Timeout { commit: false });
                cell.faults.borrow_mut().survives = stop == Stop::Never;
            }
            Stop::SpareRemoved => {
                let faults = cell.faults.clone();
                let dies = move || faults.borrow_mut().dead = true;
                *cell.after.borrow_mut() = Some((Key::Shard(shard(1)), Box::new(dies)));
            }
        }
        let (_, outcomes) = cell.tick();
        assert_eq!(
            replace_verdict(&outcomes),
            Some(Verdict::Wait(Reason::Unknown)),
            "{case}"
        );
        assert_eq!(cell.restarts, usize::from(stop != Stop::Never), "{case}");
        assert_eq!(
            record_of(&cell, replacement).state,
            VolumeState::Fresh,
            "{case}"
        );
        let removed = stop == Stop::SpareRemoved || !after_naming;
        assert_eq!(cell.shard(1).spare.is_none(), removed, "{case}");
        cell.fixture.world.detach(replacement, foreign);
        for _ in 0..FLIP_TICKS {
            cell.tick();
        }
        let now = cell.shard(1);
        let retired = record_of(&cell, replacement).state == VolumeState::Retired;
        match stop {
            Stop::Never => {
                assert!(retired, "{case}");
                assert_eq!(
                    (now.generation, now.spare),
                    (lost.generation, None),
                    "{case}"
                );
            }
            Stop::FirstWrite | Stop::SpareRemoved => {
                assert!(!retired, "{case}");
                assert_eq!(now.generation.get(), lost.generation.get() + 1, "{case}");
                assert_eq!(now.active, replacement, "{case}");
            }
        }
        assert_eq!(flip_breach(&cell, &lost), None, "{case}");
    }
}

/// A rejection reads the spare slot in the retirement itself: the loop surveys an unnamed replacement whose listing
/// shows a foreign instance, another reconciler names the replacement spare, and the actuation of that survey
/// removes it from the spare slot and retires it.
#[test]
fn a_rejection_retires_a_replacement_named_after_the_survey() {
    let (mut cell, lost) = lost_zone();
    let replacement = attached(&mut cell);
    let foreign = crate::failover::attachments::InstanceId::new("i-0000beef").unwrap();
    cell.fixture.world.attach(replacement, foreign);
    let survey = cell.survey();
    let event = record_of(&cell, replacement).events[0];
    let target = crate::failover::retire::Target::of(&cell.shard(1));
    let mut second = peer(&cell);
    let attached = second
        .record_attach(replacement, event.host, event.era)
        .unwrap();
    second.add_spare(shard(1), target, &attached).unwrap();
    assert_eq!(cell.shard(1).spare, Some((replacement, event.host)));
    let outcomes = cell.actuate(&survey);
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Alarm(Reason::Foreign))
    );
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    assert_eq!(cell.shard(1).spare, None);
    assert_eq!(cell.shard(1).generation, lost.generation);
}

/// A foreign attachment in the survey's zone listing disqualifies the replacement even if the instance detaches
/// before actuation: a record that names another instance, and a record whose instance ID the listing could not
/// read, which lists as an empty entry and counts as foreign (LISTED-SPARE).
#[test]
fn a_foreign_attachment_in_the_survey_s_listing_rejects_the_replacement() {
    let foreign = crate::failover::attachments::InstanceId::new("i-0000beef").unwrap();
    for (after_naming, unreadable) in [(false, false), (true, false), (false, true), (true, true)] {
        let case = format!("after naming {after_naming}, unreadable {unreadable}");
        let (mut cell, lost) = lost_zone();
        let replacement = match after_naming {
            true => named(&mut cell),
            false => attached(&mut cell),
        };
        let record = match unreadable {
            true => String::new(),
            false => foreign.as_str().to_owned(),
        };
        let rows = |cell: &mut Cell, change: &dyn Fn(&mut Vec<String>)| {
            let listed = cell.fixture.world.volumes.iter_mut();
            listed
                .filter(|row| row.volume == replacement)
                .for_each(|row| change(&mut row.attachments));
        };
        rows(&mut cell, &|listed| listed.push(record.clone()));
        let survey = cell.survey();
        rows(&mut cell, &|listed| listed.retain(|id| *id != record));
        let outcomes = cell.actuate(&survey);
        assert_eq!(
            replace_verdict(&outcomes),
            Some(Verdict::Alarm(Reason::Foreign)),
            "{case}"
        );
        assert_eq!(
            record_of(&cell, replacement).state,
            VolumeState::Retired,
            "{case}"
        );
        assert_eq!(cell.shard(1).spare, None, "{case}");
        assert_eq!(cell.shard(1).generation, lost.generation, "{case}");
    }
}

#[test]
fn a_foreign_attachment_retires_a_replacement_whose_attaching_host_reads_lost() {
    let foreign = crate::failover::attachments::InstanceId::new("i-0000beef").unwrap();
    let waits = Some(Verdict::Wait(Reason::Attacher));
    let lose_attacher = |cell: &mut Cell| {
        let replacement = attached(cell);
        let attacher = record_of(cell, replacement).events[0].host;
        cell.lose(attacher.get());
        replacement
    };
    let (mut cell, _) = lost_zone();
    let replacement = lose_attacher(&mut cell);
    let mut waited = 0;
    let abandoned = loop {
        let (_, outcomes) = cell.tick();
        if replace_verdict(&outcomes) != waits {
            break outcomes;
        }
        waited += 1;
        assert!(waited < 40, "{outcomes:?}");
    };
    assert_eq!(replaced(&abandoned), [Replaced::Abandoned], "{abandoned:?}");
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    let (mut cell, lost) = lost_zone();
    let replacement = lose_attacher(&mut cell);
    for tick in 0..waited {
        let (_, outcomes) = cell.tick();
        assert_eq!(replace_verdict(&outcomes), waits, "tick {tick}");
    }
    assert!(record_of(&cell, replacement).state < VolumeState::Retired);
    let rows = cell.fixture.world.volumes.iter_mut();
    for row in rows.filter(|row| row.volume == replacement) {
        row.attachments.push(foreign.as_str().to_owned());
    }
    let attacher = record_of(&cell, replacement).events[0].host;
    let (survey, outcomes) = cell.tick();
    let view = survey.observation().zone.as_ref().unwrap();
    let read = view.hosts.iter().find(|view| view.entry.host == attacher);
    let read = read.map(|view| view.verdict);
    assert_eq!(
        read,
        Some(crate::failover::zone_loop::evidence::HostEvidence::Lost)
    );
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Alarm(Reason::Foreign)),
        "{outcomes:?}"
    );
    assert_eq!(replaced(&outcomes), [Replaced::Rejected], "{outcomes:?}");
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    assert_eq!(cell.shard(1).generation, lost.generation);
}

/// FLIP-ENTRY reports a flip only when this step committed it: the loop surveys its named, verified spare, another
/// reconciler flips the shard to it, and the actuation of that survey reads the shard past its target, waits, and
/// leaves the displaced volume's retirement to the next tick, which retires it.
#[test]
fn a_flip_another_reconciler_committed_is_not_reported_as_this_step_s() {
    let (mut cell, lost) = lost_zone();
    let spare = named(&mut cell);
    let survey = cell.survey();
    assert!(
        survey
            .plan()
            .steps
            .iter()
            .any(|step| matches!(step, Step::Replace { .. })),
        "the flip is planned"
    );
    let record = cell.shard(1);
    let (_, host) = record.spare.unwrap();
    let target = crate::failover::retire::Target::of(&record);
    let flipped_by_peer = peer_flip(&cell, target, (spare, host));
    assert!(flipped_by_peer.is_ok());
    let outcomes = cell.actuate(&survey);
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Wait(Reason::Moved))
    );
    assert!(effects(&outcomes).is_empty());
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Active);
    cell.now_us += 10 * S;
    cell.tick();
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    replaced_once(&cell, &lost, false).unwrap();
}

/// Arms an uncommitted timeout for the loop's next store write to `key`; the loop keeps running after it. With
/// `after`, the timeout is armed only once the loop has written that key in the same tick.
pub(super) fn fail_next_write_to(cell: &Cell, key: Key, after: Option<Key>) {
    let faults = cell.faults.clone();
    let arm = move || {
        let mut faults = faults.borrow_mut();
        faults.survives = true;
        faults.at = Some((faults.effects(), Arm::Timeout { commit: false }));
    };
    let armed: Option<(Key, Box<dyn FnOnce()>)> = Some((key, Box::new(arm)));
    *cell.hook.borrow_mut() = None;
    *cell.after.borrow_mut() = None;
    match after {
        None => *cell.hook.borrow_mut() = armed,
        Some(first) => {
            let hook = cell.hook.clone();
            let install = move || *hook.borrow_mut() = armed;
            *cell.after.borrow_mut() = Some((first, Box::new(install)));
        }
    }
}

/// RETIRE-DISPLACED across two flips of one shard in a surviving loop: the first displaced volume's retirement
/// fails on every tick from the flip on, so its record stays active and named by no shard, and its `error` listing counts beside
/// the loss of the shard's second volume, which holds until the operator's release. After the second flip and the
/// end of the fault, the loop retires both displaced volumes.
#[test]
fn a_second_flip_keeps_the_first_displaced_volume_s_retirement() {
    let (mut cell, lost) = lost_zone();
    let first = lost.active;
    for _ in 0..FLIP_TICKS {
        if cell.zone.fence_kept(shard(1)).is_some() {
            fail_next_write_to(&cell, Key::Volume(first), Some(Key::Shard(shard(1))));
        }
        cell.tick();
        if flipped(&cell, &lost) {
            break;
        }
    }
    let second = cell.shard(1);
    assert!(second.generation > lost.generation);
    assert_eq!(record_of(&cell, first).state, VolumeState::Active);
    cell.fixture.world.volume(second.active, error());
    let mut released = false;
    for _ in 0..FLIP_TICKS {
        fail_next_write_to(&cell, Key::Volume(first), None);
        cell.tick();
        let held = receipt(&cell, 1).filter(|held| held.held);
        if let Some(held) = held {
            let release = peer(&cell).release_hold(&OperatorRelease::diagnosed(), held.request);
            released = release.unwrap().value().released;
        }
        if cell.shard(1).generation > second.generation {
            break;
        }
    }
    assert!(
        released,
        "the unretired first volume counts beside the second loss"
    );
    assert!(cell.shard(1).generation > second.generation);
    assert_eq!(record_of(&cell, first).state, VolumeState::Active);
    *cell.hook.borrow_mut() = None;
    cell.faults.borrow_mut().at = None;
    for _ in 0..4 {
        cell.tick();
    }
    for displaced in [first, second.active] {
        assert_eq!(record_of(&cell, displaced).state, VolumeState::Retired);
        let listed = (cell.fixture.world.volumes.iter()).find(|row| row.volume == displaced);
        assert!(listed.unwrap().attachments.is_empty(), "{displaced:?}");
    }
    cell.clean();
}

#[test]
fn a_flip_whose_shard_write_commits_and_whose_step_then_unwinds_keeps_its_retirement_queued() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let (mut cell, lost) = lost_zone();
    fenced(&mut cell);
    let unwind: Box<dyn FnOnce()> = Box::new(|| panic!("the flip's shard write committed"));
    *cell.after.borrow_mut() = Some((Key::Shard(shard(1)), unwind));
    let mut unwound = false;
    for _ in 0..20 {
        unwound = catch_unwind(AssertUnwindSafe(|| cell.tick())).is_err();
        if unwound {
            break;
        }
    }
    assert!(unwound, "the step unwinds behind the flip's shard write");
    assert!(flipped(&cell, &lost), "the flip's shard write commits");
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Active);
    assert!(
        (cell.zone.displaced).contains_key(&(shard(1), lost.active)),
        "the unwound step keeps the displaced volume's retirement queued"
    );
    cell.after_actuate();
    for _ in 0..4 {
        cell.tick();
    }
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    assert!(cell.zone.displaced.is_empty(), "the retirement settles");
    replaced_once(&cell, &lost, false).unwrap();
}

/// Lists shard 1 in the directory the next survey reads, or omits it.
pub(super) fn list_shard_1(cell: &mut Cell, listed: bool) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    let hosts = listing.hosts.len() as u64;
    let shards = super::directory::listing(hosts, cell.fixture.shards).shards;
    listing.shards = shards;
    if !listed {
        listing.shards.retain(|entry| entry.shard != shard(1));
    }
    listing.version += 1;
    cell.fixture.listing = Some(listing);
}

/// RETIRE-DISPLACED for a shard the directory omits after the flip: the loop reads the shard record itself. With
/// the flip committed and its retirement failed, the displaced volume is retired while the shard stays omitted.
/// With the flip's write uncommitted, the shard record still names the volume active, so the loop writes nothing
/// to the volume's record and keeps the pair.
#[test]
fn a_displaced_volume_is_retired_after_the_directory_omits_its_shard() {
    for flips in [true, false] {
        let (mut cell, lost) = lost_zone();
        let first = lost.active;
        fenced(&mut cell);
        let failing = match flips {
            true => Key::Volume(first),
            false => Key::Shard(shard(1)),
        };
        fail_next_write_to(&cell, failing, flips.then_some(Key::Shard(shard(1))));
        cell.tick();
        assert_eq!(flipped(&cell, &lost), flips);
        assert_eq!(record_of(&cell, first).state, VolumeState::Active);
        assert!(cell.zone.displaced.contains_key(&(shard(1), first)));
        *cell.hook.borrow_mut() = None;
        *cell.after.borrow_mut() = None;
        cell.faults.borrow_mut().at = None;
        list_shard_1(&mut cell, false);
        let key = Key::Volume(first);
        let versions = cell.store().0.borrow().versions(&key).len();
        for _ in 0..4 {
            cell.tick();
        }
        let written = cell.store().0.borrow().versions(&key).len() - versions;
        let state = record_of(&cell, first).state;
        let kept = cell.zone.displaced.contains_key(&(shard(1), first));
        let expected = match flips {
            true => (VolumeState::Retired, false, 1),
            false => (VolumeState::Active, true, 0),
        };
        assert_eq!((state, kept, written), expected, "flips {flips}");
        assert_eq!(flipped(&cell, &lost), flips, "flips {flips}");
    }
}

#[test]
fn a_displaced_volume_s_retirement_stands_as_a_debt_while_its_shard_s_record_is_wide() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    for listed in [true, false] {
        let (mut cell, lost) = lost_zone();
        let first = lost.active;
        fenced(&mut cell);
        fail_next_write_to(&cell, Key::Volume(first), Some(Key::Shard(shard(1))));
        cell.tick();
        assert!(flipped(&cell, &lost), "listed {listed}");
        let pair = (shard(1), first);
        assert!(cell.zone.displaced.contains_key(&pair), "listed {listed}");
        *cell.hook.borrow_mut() = None;
        *cell.after.borrow_mut() = None;
        cell.faults.borrow_mut().at = None;
        list_shard_1(&mut cell, listed);
        let mut owner = super::actuate::owner(cell.store());
        let read = owner.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        owner.bump(&read).unwrap();
        chain_ending_at(&cell, NARROW_END + 1);
        let key = Key::Volume(first);
        let versions = cell.store().0.borrow().versions(&key).len();
        let debt = cell.zone.displaced.get(&pair).copied();
        for _ in 0..4 {
            cell.tick();
        }
        assert_eq!(
            cell.store().0.borrow().versions(&key).len(),
            versions,
            "listed {listed}"
        );
        assert_eq!(record_of(&cell, first).state, VolumeState::Active);
        assert_eq!(
            cell.zone.displaced.get(&pair).copied(),
            debt,
            "listed {listed}: the debt stands as it was queued"
        );
        chain_ending_at(&cell, NARROW_END);
        for _ in 0..4 {
            cell.tick();
        }
        assert_eq!(
            record_of(&cell, first).state,
            VolumeState::Retired,
            "listed {listed}"
        );
        assert!(cell.zone.displaced.is_empty(), "listed {listed}");
    }
}

/// RETIRE-DISPLACED takes the tick's write ahead of the release of a census entry outside the view. At one write
/// per tick, shard 1 flips and the retirement of its displaced volume fails, and the next directory lists no
/// shard. Shard 2's record names its standby, so the census keeps its slot and every tick asks for its release,
/// which waits. The loop retires the displaced volume, and the kept slot stays.
#[test]
fn a_kept_slot_outside_the_view_leaves_the_ticks_one_write_to_a_displaced_volumes_retirement() {
    let mut config = super::config::config_of(8);
    config.writes_per_tick = 1;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap());
    cell.fixture.waiting = true;
    cell.run_until(400, Cell::designated);
    let lost = cell.shard(1);
    let first = lost.active;
    cell.fixture.world.volume(first, error());
    for _ in 0..400 {
        if flipped(&cell, &lost) {
            break;
        }
        if cell.zone.fence_kept(shard(1)).is_some() {
            fail_next_write_to(&cell, Key::Volume(first), Some(Key::Shard(shard(1))));
        }
        cell.tick();
    }
    assert!(flipped(&cell, &lost));
    assert_eq!(record_of(&cell, first).state, VolumeState::Active);
    assert!(cell.zone.displaced.contains_key(&(shard(1), first)));
    *cell.hook.borrow_mut() = None;
    *cell.after.borrow_mut() = None;
    cell.faults.borrow_mut().at = None;
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.shards.clear();
    listing.version += 1;
    cell.fixture.listing = Some(listing);
    let kept = super::actuate::census_of(cell.store())
        .unwrap()
        .slot(shard(2));
    assert_eq!(kept.map(|slot| slot.host), cell.shard(2).standby);
    let mut waited = 0;
    for _ in 0..8 {
        let outcomes = cell.tick().1;
        waited += (outcomes.iter())
            .filter(|outcome| {
                matches!(outcome.step, Step::Release { shard: held, .. } if held == shard(2))
                    && outcome.verdict == Verdict::Wait(Reason::Moved)
            })
            .count();
    }
    assert_eq!(record_of(&cell, first).state, VolumeState::Retired);
    assert!(!cell.zone.displaced.contains_key(&(shard(1), first)));
    assert!(waited > 0, "shard 2's kept slot takes its release");
    let census = super::actuate::census_of(cell.store()).unwrap();
    assert_eq!(census.slot(shard(2)), kept);
}

/// A rejection whose write failed waits while the directory omits its shard: the plan holds no step for the shard,
/// so the loop neither names nor flips the replacement and writes nothing for it. Once the directory lists the
/// shard again, the loop retires the replacement from its memory, after the foreign instance has left.
#[test]
fn a_rejection_waits_while_the_directory_omits_its_shard() {
    let foreign = crate::failover::attachments::InstanceId::new("i-0000beef").unwrap();
    let (mut cell, lost) = lost_zone();
    let replacement = named(&mut cell);
    let spare = cell.shard(1).spare;
    cell.fixture.world.attach(replacement, foreign);
    cell.fault_next(Arm::Timeout { commit: false });
    let (_, outcomes) = cell.tick();
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Wait(Reason::Unknown))
    );
    cell.fixture.world.detach(replacement, foreign);
    list_shard_1(&mut cell, false);
    for _ in 0..10 {
        cell.tick();
    }
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Fresh);
    assert_eq!(cell.shard(1).spare, spare);
    assert!(!flipped(&cell, &lost));
    assert!(cell.zone.rejected.contains_key(&replacement));
    list_shard_1(&mut cell, true);
    for _ in 0..6 {
        cell.tick();
    }
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    assert_eq!(cell.shard(1).spare, None);
    assert!(!flipped(&cell, &lost));
    assert!(cell.zone.rejected.is_empty());
}

/// The status part of a tick at the cell's current time.
fn part_of(cell: &mut Cell) -> crate::failover::report::status::ZonePart {
    let directory = Ok(cell.fixture.directory());
    let world = &mut cell.fixture.world;
    cell.zone.tick(directory, world, cell.now_us).part
}

/// The listed volumes in `error` whose record reads short of retired and that no shard record names active or
/// spare: a displaced volume whose retirement no process finished.
fn stranded(cell: &Cell) -> Vec<VolumeId> {
    let records: Vec<ShardRecord> = (1..=cell.fixture.shards)
        .map(|number| cell.shard(number))
        .collect();
    let named = |volume: VolumeId| {
        (records.iter()).any(|record| {
            record.active == volume || record.spare.is_some_and(|spare| spare.0 == volume)
        })
    };
    let rows = cell.fixture.world.volumes.iter();
    rows.filter(|row| row.condition == error())
        .map(|row| row.volume)
        .filter(|&volume| !named(volume))
        .filter(|&volume| {
            let key = Key::Volume(volume);
            let item = cell.store().0.borrow().current(&key).cloned();
            item.is_some_and(|item| {
                VolumeRecord::decode(&item.value).unwrap().state < VolumeState::Retired
            })
        })
        .collect()
}

/// What one run of the history of `a_crash_between_the_flip_and_the_retirement_strands_the_displaced_volume` read.
#[derive(Debug, PartialEq, Eq)]
struct Stranding {
    /// The stranded volumes after the flip and ten more ticks.
    stranded: Vec<VolumeId>,
    /// The part's blocker counts, held receipts and lost active volumes on a tick before the second loss.
    quiet: (u32, u32, u32),
    /// The part's count of unnamed volumes on that tick.
    unnamed: Option<u64>,
    /// The count of other impaired volumes shard 2's loss read, and whether its receipt latched held.
    beside: (usize, bool),
}

/// RETIRE-DISPLACED under a crash: the process stops right after the flip's shard write commits and before the
/// displaced volume's retirement, and a restarted loop runs on. No later tick retires the displaced volume: its
/// record stays active, no shard names it, and the status part shows no blocker, no held receipt and no lost active
/// volume for it. The part counts it as one unnamed volume, the `volume-unnamed` alarm's signal, from the first
/// complete tick after the crash. Its `error` listing counts beside the next loss in the zone, so shard 2's loss latches a held
/// receipt and reads `ReplacementHeld` with `CorrelatedHold`, the status counts one held receipt (the
/// `replacement-held` alarm's signal), and no provider call follows. The operator clears it with two acts: the
/// retirement of the displaced volume, after which shard 2's loss reads no other impaired volume, and the release
/// of the hold, after which shard 2 flips once. The run without the crash is the control: the displaced volume is
/// retired in the flip's step, nothing is stranded, and shard 2's loss provisions with no hold.
#[test]
fn a_crash_between_the_flip_and_the_retirement_strands_the_displaced_volume() {
    use crate::failover::report::alarm_tests::controls::{self, Twin};
    use crate::failover::report::status::{RECEIPTS, ReceiptCount};
    let held_at = at(RECEIPTS, ReceiptCount::Held);
    let lost_at =
        crate::failover::report::status::health_at(Some(crate::failover::loss::Health::Lost));
    let others_of = |cell: &mut Cell, number: u32| {
        let survey = cell.survey();
        let view = survey.observation().zone.as_ref().unwrap();
        let found = view.shards.iter().find(|held| held.shard == shard(number));
        let records = found.unwrap().records.as_ref().unwrap().as_ref().unwrap();
        records.judgement.others
    };
    let run = |crash: bool| {
        let (mut cell, lost) = lost_zone();
        cell.fixture.waiting = true;
        fenced(&mut cell);
        if crash {
            let faults = cell.faults.clone();
            let stop = move || faults.borrow_mut().dead = true;
            *cell.after.borrow_mut() = Some((Key::Shard(shard(1)), Box::new(stop)));
        }
        cell.tick();
        assert_eq!(cell.restarts, usize::from(crash));
        assert_eq!(cell.shard(1).generation.get(), lost.generation.get() + 1);
        for _ in 0..10 {
            cell.tick();
        }
        replaced_once(&cell, &lost, crash).unwrap();
        let stranded_after = stranded(&cell);
        let part = part_of(&mut cell);
        let quiet = (
            part.blockers.iter().sum::<u32>(),
            part.receipts[held_at],
            part.volumes[lost_at],
        );
        let unnamed = part.unnamed_volumes;
        cell.fixture.world.volume(lost.other.active, error());
        for _ in 0..10 {
            cell.tick();
        }
        let beside = others_of(&mut cell, 2);
        let held = receipt(&cell, 2).is_some_and(|held| held.held);
        let seen = Stranding {
            stranded: stranded_after,
            quiet,
            unnamed,
            beside: (beside, held),
        };
        (cell, lost, seen)
    };

    let (mut control, lost, seen) = run(false);
    let clean = Stranding {
        stranded: Vec::new(),
        quiet: (0, 0, 0),
        unnamed: Some(0),
        beside: (0, false),
    };
    assert_eq!(seen, clean, "the run without the crash");
    assert_eq!(record_of(&control, lost.active).state, VolumeState::Retired);
    control.run_until(FLIP_TICKS, |cell| {
        cell.shard(2).generation > lost.other.generation
    });
    assert!(control.shard(2).generation > lost.other.generation);
    let unheld = part_of(&mut control).receipts[held_at];

    let (mut cell, lost, seen) = run(true);
    let held = Stranding {
        stranded: vec![lost.active],
        quiet: (0, 0, 0),
        unnamed: Some(1),
        beside: (1, true),
    };
    assert_eq!(seen, held, "the run with the crash");
    let unnamed = Twin {
        fault: seen.unnamed,
        clean: clean.unnamed,
    };
    assert_eq!(unnamed, controls::volume_unnamed(), "volume-unnamed");
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Active);
    let (survey, _) = cell.tick();
    let plan = (survey.plan().shards.iter()).find(|plan| plan.shard == shard(2));
    let plan = plan.unwrap();
    assert_eq!(
        (plan.state, plan.blocker),
        (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold))
    );
    let part = part_of(&mut cell);
    assert_eq!(part.blockers[Blocker::CorrelatedHold.position()], 1);
    assert_eq!(part.volumes[lost_at], 1);
    assert_eq!(part.unnamed_volumes, Some(1));
    let alarm = Twin {
        fault: part.receipts[held_at],
        clean: unheld,
    };
    assert_eq!(alarm, controls::replacement_held(), "replacement-held");
    assert_eq!(calls(&cell), 1, "no create for shard 2 under the hold");

    let retired = peer(&cell).retire(shard(1), lost.active);
    assert!(retired.is_ok(), "{retired:?}");
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    assert_eq!(stranded(&cell), []);
    for _ in 0..10 {
        cell.tick();
    }
    assert_eq!(others_of(&mut cell, 2), 0);
    let latched = receipt(&cell, 2).unwrap();
    assert!(
        latched.held && calls(&cell) == 1,
        "the retirement alone leaves the latched hold"
    );
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), latched.request);
    assert!(released.unwrap().value().released);
    cell.run_until(FLIP_TICKS, |cell| {
        cell.shard(2).generation > lost.other.generation
    });
    assert_eq!(
        cell.shard(2).generation.get(),
        lost.other.generation.get() + 1
    );
    let part = part_of(&mut cell);
    assert_eq!((part.receipts[held_at], part.unnamed_volumes), (0, Some(0)));
    assert_eq!(calls(&cell), 2);
    cell.clean();
}

/// The step rechecks the loss evidence the plan decided on: a survey whose shard reads its loss confirmed from the
/// tick before on a view that is incomplete now plans no replacement, and a replace step planted into that survey
/// starts no receipt.
#[test]
fn a_planted_step_starts_no_receipt_on_an_incomplete_view() {
    let (mut cell, _lost) = lost_zone();
    let judged = |survey: &crate::failover::zone_loop::plan::Survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        view.shards[0]
            .records
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .judgement
    };
    let mut confirmed = None;
    for _ in 0..10 {
        let survey = cell.survey();
        cell.now_us += 10 * S;
        if judged(&survey).confirmed {
            confirmed = Some(survey);
            break;
        }
    }
    assert!(confirmed.is_some() && receipt(&cell, 1).is_none());
    let unknown = condition(ListedVolumeState::InUse, VolumeStatus::InsufficientData);
    cell.fixture.world.volume(volume(2), unknown);
    let mut survey = cell.survey();
    let now = judged(&survey);
    assert!(now.confirmed && !now.complete && now.others == 0, "{now:?}");
    let replaces = |step: &Step| matches!(step, Step::Replace { .. });
    assert!(!survey.plan().steps.iter().any(replaces));
    survey.edit().plan.steps.push(Step::Replace {
        shard: shard(1),
        target: crate::failover::retire::Target::of(&cell.shard(1)),
        host: None,
    });
    let outcomes = cell.actuate(&survey);
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Wait(Reason::Unconfirmed))
    );
    assert_eq!(receipt(&cell, 1), None);
    assert_eq!(calls(&cell), 0);
}

/// CORRELATED-HOLD needs the active volume's own loss in the abandon too: a created replacement reads lost while
/// the active volume reads in use again and another volume reads impaired. The loop retires the lost replacement
/// and the receipt's next attempt opens unheld, with no provider call while the active volume's loss does not read.
#[test]
fn an_abandon_over_a_recovered_volume_opens_the_next_attempt_unheld() {
    let (mut cell, lost) = lost_zone();
    let first = created(&mut cell);
    cell.fixture.world.volume(volume(1), in_use());
    cell.fixture.world.volume(volume(2), warning());
    cell.fixture.world.volume(first, error());
    for _ in 0..20 {
        cell.tick();
        if receipt(&cell, 1).unwrap().attempt > 1 {
            break;
        }
    }
    let next = receipt(&cell, 1).unwrap();
    assert_eq!(
        (next.attempt, next.phase, next.held),
        (2, Phase::Open, false),
        "a peer's impairment holds no receipt over a recovered volume"
    );
    assert_eq!(record_of(&cell, first).state, VolumeState::Retired);
    for _ in 0..6 {
        cell.tick();
    }
    assert!(!receipt(&cell, 1).unwrap().held);
    assert_eq!(calls(&cell), 1);
    assert_eq!(cell.shard(1).generation, lost.generation);
}

/// VERIFY-BEFORE-NAMING after the naming: a named replacement whose listing no longer shows its attaching host's
/// instance raises `Foreign`, gets no further attach request and is not flipped.
#[test]
fn a_named_spare_without_its_own_attachment_alarms_and_takes_no_attach() {
    let (mut cell, lost) = lost_zone();
    cell.fixture.waiting = true;
    let replacement = named(&mut cell);
    let (_, host) = cell.shard(1).spare.unwrap();
    let own = super::directory::instance(host.get());
    cell.fixture.world.detach(replacement, own);
    let sent = cell.attach_calls().len();
    let mut alarms = 0;
    for _ in 0..10 {
        let (_, outcomes) = cell.tick();
        alarms += usize::from(replace_verdict(&outcomes) == Some(Verdict::Alarm(Reason::Foreign)));
    }
    assert_eq!(alarms, 10);
    assert_eq!(
        cell.attach_calls().len(),
        sent,
        "no attach request for a named spare"
    );
    assert_eq!(cell.shard(1).generation, lost.generation);
    assert_eq!(cell.shard(1).spare, Some((replacement, host)));
}

/// IDEMPOTENT-PROVISIONING when the lost reply's volume lists in `error`: the create's reply is lost after the
/// provider made the volume, which has no record and reads `error`. The loop repeats the same token after the settle
/// time, records that volume, reads it lost, retires it and flips to the volume of the next attempt's token.
#[test]
fn a_lost_reply_whose_volume_reads_error_is_settled_under_the_same_token() {
    let (mut cell, lost) = lost_zone();
    cell.fixture.world.provider.lose = 1;
    let mut first = None;
    for _ in 0..FLIP_TICKS {
        cell.tick();
        if first.is_none()
            && let Some(&(_, volume)) = made(&cell).first()
        {
            assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Issued);
            cell.fixture.world.volume(volume, error());
            first = Some(volume);
        }
        if flipped(&cell, &lost) {
            break;
        }
    }
    let first = first.expect("the lost create made a volume");
    let calls = cell.fixture.world.provider.layouts.iter();
    let tokens: Vec<&str> = calls.map(|(token, _)| token.as_str()).collect();
    assert_eq!(tokens.len(), 3, "{tokens:?}");
    assert_eq!(tokens[0], tokens[1], "the unknown create repeats its token");
    assert_ne!(tokens[1], tokens[2], "the next attempt has its own token");
    assert_eq!(record_of(&cell, first).state, VolumeState::Retired);
    let made = made(&cell);
    assert_eq!(made.len(), 2, "one volume for each token");
    let now = cell.shard(1);
    assert_eq!(now.generation.get(), lost.generation.get() + 1);
    assert_eq!(now.active, made[1].1);
    assert_eq!(flip_breach(&cell, &lost), None);
    cell.clean();
}

/// ONE-ATTEMPT for the replacement's effects: two shards replace their volumes side by side, at `calls_per_tick = 1`
/// with the default write budget and at `writes_per_tick = 1` too. No tick sends more than one provider or attach
/// call, and a step past the budget waits with `Budget`. A one-write budget allows at most one budgeted
/// store-writing replacement effect per tick. The correlated hold starts and latches independently of that budget.
/// A displaced volume's failed retirement retries on a tick with write budget left after planned steps.
#[test]
fn replacement_steps_share_the_tick_s_write_and_call_budgets() {
    for one_write in [false, true] {
        let mut config = super::config::config_of(8);
        config.replacements_inflight_max = 2;
        if one_write {
            config.writes_per_tick = 1;
        }
        let mut cell = Cell::with(4, 2, true, config.validate().unwrap().with_calls(1));
        cell.run_until(400, Cell::designated);
        assert!(cell.designated());
        let before = [cell.shard(1), cell.shard(2)];
        for record in &before {
            cell.fixture.world.volume(record.active, error());
        }
        let moved = |cell: &Cell, number: u32| {
            cell.shard(number).generation > before[number as usize - 1].generation
        };
        let (mut waited, mut over_budget, mut retried_beside_a_write) = (0, 0, 0);
        let detached = |cell: &Cell| {
            let events = cell.fixture.world.events();
            let detach = |event: &&Event| matches!(event, Event::Detach(..));
            events.iter().filter(detach).count()
        };
        for _ in 0..400 {
            let held: Vec<Receipt> = [1, 2]
                .into_iter()
                .filter_map(|number| receipt(&cell, number).filter(|held| held.held))
                .collect();
            if held.len() == 2 {
                for held in held {
                    let released =
                        peer(&cell).release_hold(&OperatorRelease::diagnosed(), held.request);
                    assert!(released.unwrap().value().released);
                }
            }
            if !moved(&cell, 1) && cell.zone.fence_kept(shard(1)).is_none() {
                *cell.hook.borrow_mut() = None;
                *cell.after.borrow_mut() = None;
            } else if !moved(&cell, 1) {
                let first = Some(Key::Shard(shard(1)));
                fail_next_write_to(&cell, Key::Volume(before[0].active), first);
            } else {
                *cell.hook.borrow_mut() = None;
                *cell.after.borrow_mut() = None;
                cell.faults.borrow_mut().at = None;
            }
            let pending =
                moved(&cell, 1) && record_of(&cell, before[0].active).state != VolumeState::Retired;
            let calls_before = calls(&cell) + cell.attach_calls().len() + detached(&cell);
            let (_, outcomes) = cell.tick();
            let sent = calls(&cell) + cell.attach_calls().len() + detached(&cell) - calls_before;
            assert!(sent <= 1, "{sent} calls in one tick, one write {one_write}");
            let wrote = (outcomes.iter())
                .filter(|outcome| {
                    outcome.verdict != Verdict::Wait(Reason::Budget)
                        && matches!(
                            outcome.replaced,
                            Some(
                                Replaced::Decided(Decision::Provision(_))
                                    | Replaced::Created(_)
                                    | Replaced::Recorded
                                    | Replaced::Named
                                    | Replaced::Flipped
                                    | Replaced::Abandoned
                                    | Replaced::Rejected
                            )
                        )
                })
                .count();
            assert!(
                !one_write || wrote <= 1,
                "{wrote} budgeted replacement writes in one tick"
            );
            over_budget += (outcomes.iter())
                .filter(|outcome| outcome.verdict == Verdict::Wait(Reason::Budget))
                .count();
            let retired = record_of(&cell, before[0].active).state == VolumeState::Retired;
            if pending && wrote == 1 {
                waited += 1;
                retried_beside_a_write += usize::from(retired);
            }
            if moved(&cell, 1) && moved(&cell, 2) && retired {
                break;
            }
        }
        assert!(moved(&cell, 1) && moved(&cell, 2));
        assert!(over_budget > 0, "a step past the budget waits");
        assert!(detached(&cell) >= 4, "both fences sent their detaches");
        if one_write {
            assert!(
                waited > 0,
                "a displaced retirement met a tick whose write was taken"
            );
            assert_eq!(retried_beside_a_write, 0);
        }
        for record in &before {
            assert_eq!(record_of(&cell, record.active).state, VolumeState::Retired);
        }
        assert_eq!(made(&cell).len(), 2);
        cell.clean();
    }
}

/// With `writes_per_tick = 1`, actuation writes every planned correlated hold, even when an earlier hold spends the
/// write budget or a create spends both the write and call budgets. In the last case one tick runs while shard 1's
/// receipt is held, so its step leaves the plan and the tried steps (WRITE-YIELD), and the later actuation runs
/// shard 1's create before shard 2's hold, in plan order.
#[test]
fn a_correlated_hold_is_written_on_a_tick_whose_budget_is_spent() {
    let zone = |calls_per_tick: u32| {
        let mut config = super::config::config_of(8);
        config.replacements_inflight_max = 2;
        config.writes_per_tick = 1;
        let mut cell = Cell::with(
            4,
            2,
            true,
            config.validate().unwrap().with_calls(calls_per_tick),
        );
        cell.run_until(400, Cell::designated);
        let active = [cell.shard(1).active, cell.shard(2).active];
        (cell, active)
    };
    let held = |cell: &Cell, number: u32| receipt(cell, number).is_some_and(|held| held.held);
    let ticked_until_receipt = |cell: &mut Cell, number: u32| {
        for _ in 0..40 {
            if let Some(held) = receipt(cell, number) {
                return held;
            }
            cell.tick();
        }
        panic!("no receipt of shard {number} within 40 ticks");
    };
    let correlated = |survey: &Survey, number: u32| {
        let shards = &survey.observation().zone.as_ref().unwrap().shards;
        let view = shards.iter().find(|view| view.shard == shard(number));
        let records = view.and_then(|view| view.records.as_ref().ok()?.as_ref());
        records.is_some_and(|records| records.judgement.others > 0 && records.judgement.confirmed)
    };
    let surveyed_until = |cell: &mut Cell, ready: &dyn Fn(&Survey) -> bool| {
        for _ in 0..20 {
            let survey = cell.survey();
            if ready(&survey) {
                return survey;
            }
            cell.now_us += 10 * S;
        }
        panic!("no survey within 20 reads the correlated loss");
    };

    let (mut cell, active) = zone(8);
    for volume in active {
        cell.fixture.world.volume(volume, error());
    }
    ticked_until_receipt(&mut cell, 1);
    assert!(
        held(&cell, 1) && held(&cell, 2),
        "two holds start on one tick"
    );
    cell.fixture.world.volume(active[0], in_use());
    for _ in 0..20 {
        cell.tick();
    }
    assert!(
        held(&cell, 2),
        "the hold outlives the other volume's recovery"
    );
    assert_eq!(calls(&cell), 0);

    let (mut cell, active) = zone(8);
    cell.fixture.world.volume(active[1], error());
    let open = ticked_until_receipt(&mut cell, 2);
    assert!(!open.held && !open.released, "{open:?}");
    cell.fixture.world.volume(active[0], error());
    let both = |survey: &Survey| correlated(survey, 1) && correlated(survey, 2);
    let survey = surveyed_until(&mut cell, &both);
    cell.actuate(&survey);
    assert!(
        held(&cell, 1) && held(&cell, 2),
        "a hold starts and a pending receipt latches on one tick"
    );

    let (mut cell, active) = zone(1);
    cell.fixture.world.volume(active[0], error());
    cell.fixture.world.volume(active[1], warning());
    let first = ticked_until_receipt(&mut cell, 1);
    assert!(first.held, "{first:?}");
    cell.tick();
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), first.request);
    assert!(released.unwrap().value().released);
    cell.fixture.world.volume(active[1], error());
    let second = |survey: &Survey| correlated(survey, 2);
    let survey = surveyed_until(&mut cell, &second);
    let outcomes = cell.actuate(&survey);
    let created = |outcome: &Outcome| outcome.replaced == Some(Replaced::Created(Ok(())));
    assert!(
        outcomes.iter().any(created),
        "shard 1's create spends the tick's write and call: {outcomes:?}"
    );
    assert!(held(&cell, 2), "a hold starts after a create on one tick");
    assert_eq!(calls(&cell), 1);
}

/// VERIFY-BEFORE-NAMING for a draining attaching host: a host that attaches the replacement without owning the shard
/// and then drains raises `Attacher`, takes no attach request and is neither named nor flipped to; the shard's owner
/// that drains after its attach record still takes the replacement, since the flip keeps it the owner.
#[test]
fn a_draining_attaching_host_is_admitted_only_as_the_shard_s_owner() {
    let (mut cell, lost) = lost_zone();
    cell.fixture.waiting = true;
    cell.drain(lost.owner);
    let replacement = recorded(&mut cell);
    let attacher = record_of(&cell, replacement).events[0].host;
    assert_ne!(attacher, lost.owner);
    cell.drain(attacher);
    let sent = cell.attach_calls().len();
    let mut alarms = 0;
    for _ in 0..20 {
        let (_, outcomes) = cell.tick();
        alarms += usize::from(replace_verdict(&outcomes) == Some(Verdict::Alarm(Reason::Attacher)));
    }
    assert_eq!(alarms, 20);
    assert_eq!(cell.attach_calls().len(), sent);
    assert_eq!(cell.shard(1).spare, None);
    assert_eq!(cell.shard(1).generation, lost.generation);
    cell.list(attacher, DirectoryState::Retired);
    let (_, outcomes) = cell.tick();
    assert_eq!(effects(&outcomes), [Replaced::Abandoned]);
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    let now = cell.shard(1);
    assert!(
        now.active != replacement && now.owner != attacher,
        "{now:?}"
    );

    let (mut cell, lost) = lost_zone();
    let replacement = recorded(&mut cell);
    assert_eq!(record_of(&cell, replacement).events[0].host, lost.owner);
    cell.drain(lost.owner);
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    replaced_once(&cell, &lost, false).unwrap();
    assert_eq!(cell.shard(1).owner, lost.owner);
}

/// The replacement's attach record needs its host's report at `MIN_ERA` or later: a survey whose report of the
/// planned host reads an earlier era records nothing and raises `Era`.
#[test]
fn a_replacement_host_below_the_era_floor_records_no_attach() {
    let (mut cell, _lost) = lost_zone();
    let replacement = created(&mut cell);
    let mut survey = cell.survey();
    let planned = survey.plan().steps.iter().find_map(|step| match *step {
        Step::Replace { host, .. } => host,
        _ => None,
    });
    let planned = planned.expect("the plan chose the replacement's host");
    let view = survey.edit().observation.zone.as_mut().unwrap();
    let held = (view.hosts.iter_mut()).find(|held| held.entry.host == planned);
    let report = held.unwrap().report.as_mut().unwrap();
    std::sync::Arc::make_mut(report).host.build.era = crate::failover::records::MIN_ERA - 1;
    let outcomes = cell.actuate(&survey);
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Alarm(Reason::Era))
    );
    let record = record_of(&cell, replacement);
    assert_eq!(
        (record.state, record.events.len()),
        (VolumeState::Provisioning, 0)
    );
}

/// The replacement's first attach record needs its host admitted (`admits`): a survey whose view reads the planned
/// host lost records nothing on the replacement and raises `Attacher`.
#[test]
fn a_replacement_host_the_view_reads_lost_records_no_attach() {
    let (mut cell, _lost) = lost_zone();
    let replacement = created(&mut cell);
    let mut survey = cell.survey();
    let planned = survey.plan().steps.iter().find_map(|step| match *step {
        Step::Replace { host, .. } => host,
        _ => None,
    });
    let planned = planned.expect("the plan chose the replacement's host");
    let view = survey.edit().observation.zone.as_mut().unwrap();
    let held = (view.hosts.iter_mut()).find(|held| held.entry.host == planned);
    held.unwrap().verdict = crate::failover::zone_loop::evidence::HostEvidence::Lost;
    let outcomes = cell.actuate(&survey);
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Alarm(Reason::Attacher))
    );
    let record = record_of(&cell, replacement);
    assert_eq!(
        (record.state, record.events.len()),
        (VolumeState::Provisioning, 0)
    );
}

/// The world's attach oracle for a replacement: an attach request to the instance of a host other than the one the
/// replacement's attach event names records a break.
#[test]
fn a_replacement_attach_to_another_instance_records_a_break() {
    use crate::failover::zone_loop::sources::Attacher;
    let (mut cell, lost) = lost_zone();
    let replacement = recorded(&mut cell);
    let host = record_of(&cell, replacement).events[0].host;
    let other = (1..=4)
        .map(crate::failover::sim::host)
        .find(|other| *other != host && *other != lost.record.owner)
        .unwrap();
    let world = &mut cell.fixture.world;
    let breaks = world.breaks.len();
    Attacher::attach(
        world,
        replacement,
        crate::failover::sim::instance(other.get()),
    );
    assert_eq!(
        world.breaks.len(),
        breaks + 1,
        "an attach to another instance records a break"
    );
    Attacher::attach(
        world,
        replacement,
        crate::failover::sim::instance(host.get()),
    );
    assert_eq!(world.breaks.len(), breaks + 1);
}

/// Each store read the replacement step returns as `Wait(Store)` counts one step error in the status's events:
/// the case fails the `n`th store request of the actuation, for each `n` that reaches the step's own reads.
#[test]
fn a_failed_replacement_read_counts_a_step_error() {
    let mut reached = 0;
    for passes in 0..16 {
        let (mut cell, _lost) = lost_zone();
        created(&mut cell);
        let survey = cell.survey();
        let before: u32 = cell.zone.telemetry.events.errors.iter().sum();
        for _ in 0..passes {
            cell.store().schedule(Arm::Pass);
        }
        cell.store().schedule(Arm::Unavailable);
        let outcomes = cell.actuate(&survey);
        cell.store().0.borrow_mut().unschedule();
        if replace_verdict(&outcomes) != Some(Verdict::Wait(Reason::Store)) {
            continue;
        }
        reached += 1;
        let after: u32 = cell.zone.telemetry.events.errors.iter().sum();
        assert_eq!(after - before, 1, "the failed read at request {passes}");
    }
    assert!(reached > 0, "a failed read reached the replacement step");
}

/// FLIP-ENTRY through the loop: the loop surveys its named, verified spare, the shard record's spare slot then
/// changes to another unused volume of the same host, and the actuation of that survey flips nothing: the shard
/// keeps its generation, its active volume and the other spare.
#[test]
fn the_loop_flips_only_to_the_spare_it_verified() {
    for settled in [false, true] {
        let (mut cell, lost) = lost_zone();
        let spare = match settled {
            true => fenced(&mut cell),
            false => named(&mut cell),
        };
        let survey = cell.survey();
        let (_, host) = cell.shard(1).spare.unwrap();
        let era = record_of(&cell, spare).events[0].era;
        let other = VolumeId::new("vol-0f").unwrap();
        let mut second = peer(&cell);
        second
            .provision(
                shard(1),
                other,
                crate::failover::sim::layout(),
                crate::failover::records::Reach::Shared,
            )
            .unwrap();
        second.record_attach(other, host, era).unwrap();
        let mut client = reconciler_client(cell.store());
        let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        let swapped = ShardRecord {
            spare: Some((other, host)),
            ..*read.value()
        };
        client.replace(&read, swapped).unwrap();
        let detached = |event: &&Event| matches!(event, Event::Detach(..));
        let detaches = cell.fixture.world.events().iter().filter(detached).count();
        let outcomes = cell.actuate(&survey);
        assert_eq!(
            replace_verdict(&outcomes),
            Some(Verdict::Wait(Reason::Moved)),
            "{settled}"
        );
        let events = cell.fixture.world.events();
        assert_eq!(
            events.iter().filter(detached).count(),
            detaches,
            "{settled}"
        );
        let now = cell.shard(1);
        assert_eq!(
            (now.generation, now.active, now.spare),
            (lost.generation, lost.active, Some((other, host))),
            "{settled}"
        );
        assert_eq!(flip_breach(&cell, &lost), None, "{settled}");
    }
}

/// LOSS-NEEDS-EVIDENCE per effect at each configured run: with `loss_ticks` 2 and 3, an open receipt over a volume
/// still in `error` makes no create on the incomplete tick or on the complete ticks after it until the run of
/// complete views reaches `loss_ticks`, and creates on the tick that completes the run.
#[test]
fn the_create_waits_for_the_configured_run_of_complete_views() {
    for loss_ticks in [2u32, 3] {
        let mut config = super::config::config_of(8);
        config.loss_ticks = loss_ticks;
        let mut cell = Cell::with(4, 2, true, config.validate().unwrap());
        cell.run_until(80, Cell::designated);
        cell.fixture.world.volume(volume(1), error());
        for _ in 0..20 {
            let survey = cell.survey();
            let open =
                (survey.plan().steps.iter()).any(|step| matches!(step, Step::Replace { .. }));
            if open {
                let outcomes = cell.actuate(&survey);
                assert_eq!(effects(&outcomes).len(), 1, "the receipt's start");
                cell.now_us += 10 * S;
                break;
            }
            cell.actuate(&survey);
            cell.now_us += 10 * S;
        }
        assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Open);
        let unknown = condition(ListedVolumeState::InUse, VolumeStatus::InsufficientData);
        cell.fixture.world.volume(volume(2), unknown);
        cell.tick();
        cell.fixture.world.volume(volume(2), in_use());
        for view in 1..loss_ticks {
            let (_, outcomes) = cell.tick();
            assert_eq!(
                replace_verdict(&outcomes),
                Some(Verdict::Wait(Reason::Unconfirmed)),
                "complete view {view} of {loss_ticks}"
            );
            assert_eq!(calls(&cell), 0);
        }
        cell.tick();
        assert_eq!(calls(&cell), 1, "the create on complete view {loss_ticks}");
    }
}

/// CORRELATED-HOLD with a hold that latches after the survey of an open receipt: the actuation of that survey sends
/// no create and leaves the receipt held and open.
#[test]
fn a_hold_latched_after_the_survey_stops_the_create() {
    let (mut cell, _lost) = lost_zone();
    for _ in 0..20 {
        cell.tick();
        if receipt(&cell, 1).is_some() {
            break;
        }
    }
    let open = receipt(&cell, 1).unwrap();
    assert_eq!(open.phase, Phase::Open);
    let survey = cell.survey();
    let latched = peer(&cell).latch(&StandbyGate::qualified(), open.request);
    assert!(latched.unwrap().value().held);
    let outcomes = cell.actuate(&survey);
    assert_eq!(
        replace_verdict(&outcomes),
        Some(Verdict::Wait(Reason::Held))
    );
    assert_eq!(calls(&cell), 0);
    let now = receipt(&cell, 1).unwrap();
    assert_eq!((now.attempt, now.phase, now.held), (1, Phase::Open, true));
}

/// `ZoneConfig::validate` requires `calls_per_tick > enroll_inflight_max`, so the call the `Replace` steps keep
/// (CALL-ROTATION) leaves every enrollment in flight its attach request. Two enrollments are in flight and each
/// sends its attach request on every tick, since the control plane answers unknown and `attach_settle_us` is one
/// tick; shard 3's active volume then reads lost. At the first admitted budget, three calls, the replacement's
/// create is sent on a tick on which both enrollments request, and no attach step waits on the budget. At two
/// calls, the budget validation refuses, the create is sent beside one enrollment's request, and the other
/// enrollment's attach step waits on the budget.
#[test]
fn a_replacement_s_create_is_sent_on_a_tick_on_which_every_enrollment_requests() {
    for budget in [3, 2] {
        let mut config = super::config::config_of(8);
        config.enroll_inflight_max = 2;
        config.calls_per_tick = 3;
        config.attach_settle_us = config.tick_us;
        let mut cell = Cell::with(12, 3, true, config.validate().unwrap().with_calls(budget));
        let faults = &mut cell.fixture.world.faults.attach;
        faults.extend([AttachFault::Unknown { attached: false }; 256]);
        let ticked = |cell: &mut Cell| {
            let events = cell.fixture.world.events().len();
            let (_, outcomes) = cell.tick();
            let requests = (cell.fixture.world.events()[events..].iter())
                .filter(|event| matches!(event, super::world::Event::Attach(..)))
                .count();
            (requests, outcomes)
        };
        for _ in 0..20 {
            if ticked(&mut cell).0 == 2 {
                break;
            }
        }
        cell.fixture.world.volume(volume(3), error());
        let (mut created, mut waits, mut withheld) = (None, 0, 0);
        for _ in 0..40 {
            let (requests, outcomes) = ticked(&mut cell);
            let attach_waits = |outcome: &&Outcome| {
                matches!(outcome.step, Step::Attach { .. })
                    && outcome.verdict == Verdict::Wait(Reason::Budget)
            };
            let waiting = outcomes.iter().filter(attach_waits).count();
            withheld += waiting;
            assert_eq!(
                requests + waiting,
                2,
                "each enrollment in flight requests or waits on the budget"
            );
            let replace = |outcome: &&Outcome| matches!(outcome.step, Step::Replace { .. });
            let step = outcomes.iter().find(replace);
            if step.is_some_and(|outcome| outcome.replaced == Some(Replaced::Created(Ok(())))) {
                created = Some((requests, waiting));
                break;
            }
            let budgeted = Some(Verdict::Wait(Reason::Budget));
            waits += usize::from(step.map(|outcome| outcome.verdict) == budgeted);
        }
        assert_eq!((calls(&cell), waits), (1, 0), "{budget} calls");
        match budget {
            3 => assert_eq!((created, withheld), (Some((2, 0)), 0)),
            _ => assert_eq!(created, Some((1, 1))),
        }
    }
}

/// One tick on which shard 1's owner reports its entry of the active volume at the record's tenure as withdrawn,
/// with a flip request when `flip` holds; every other host reports no entry, as [`Cell::tick`]'s hosts do.
fn tick_withdrawn(cell: &mut Cell, flip: bool) -> (Survey, Vec<Outcome>) {
    let record = cell.shard(1);
    let name = record.active;
    let owned = VolumeEntry {
        serving: Some(Serving::Withdrawn),
        flip,
        ..entry(name.as_str(), 1, record.generation.get(), record.attempts)
    };
    let survey = cell.survey_of(|number| match number == record.owner.get() {
        true => vec![owned],
        false => Vec::new(),
    });
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    (survey, outcomes)
}

/// The ticks shard 2's volume reads impaired in [`impaired_over_a_created_receipt`].
const IMPAIRED_TICKS: usize = 10;
/// The ticks of that history after shard 2's volume reads in use again, on which shard 1's owner still reports.
const RECOVERED_TICKS: usize = 3;

/// What one tick of [`impaired_over_a_created_receipt`] read for shard 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    /// The survey's state and blocker.
    row: (ShardState, Option<Blocker>),
    /// Whether the plan holds the shard's `Replace` step.
    replace: bool,
    /// Whether the survey's records meet `plan::hold_due`.
    due: bool,
}

/// What the store and the doubles hold of shard 1's replacement: the stored versions of its receipt, the provider
/// calls, the attach requests and the committed flips of the zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Effects {
    versions: usize,
    creates: usize,
    attaches: usize,
    flips: usize,
}

fn effects_of(cell: &Cell) -> Effects {
    let store = cell.store().0.borrow();
    Effects {
        versions: store.versions(&Key::Replacement(shard(1))).len(),
        creates: calls(cell),
        attaches: cell.attach_calls().len(),
        flips: store.flips.len(),
    }
}

/// The zone of [`impaired_over_a_created_receipt`] after its last tick, with what the history read.
struct Impaired {
    cell: Cell,
    /// Shard 1's record before its loss.
    lost: Lost,
    /// Shard 1's receipt as the create left it.
    before: Receipt,
    /// The reading of each tick from the first that lists shard 2's volume impaired.
    ticks: Vec<Seen>,
    /// [`effects_of`] before the first of those ticks.
    effects: Effects,
}

/// An isolated loss of shard 1's volume whose receipt stands at `Created`, unheld and unreleased, when shard 2's
/// volume reads impaired for [`IMPAIRED_TICKS`] ticks and then in use again for [`RECOVERED_TICKS`] more. On each
/// of those ticks shard 1's owner reports its withdrawn entry, with a flip request when `requested` holds.
fn impaired_over_a_created_receipt(requested: bool) -> Impaired {
    let (mut cell, lost) = lost_zone();
    cell.fixture.waiting = true;
    let made = created(&mut cell);
    let before = receipt(&cell, 1).unwrap();
    assert_eq!(before.phase, Phase::Created(made));
    assert_eq!((before.held, before.released), (false, false));
    let effects = effects_of(&cell);
    let mut ticks = Vec::new();
    cell.fixture.world.volume(volume(2), warning());
    for tick in 0..IMPAIRED_TICKS + RECOVERED_TICKS {
        if tick == IMPAIRED_TICKS {
            cell.fixture.world.volume(volume(2), in_use());
        }
        let (survey, _) = tick_withdrawn(&mut cell, requested);
        let plan = (survey.plan().shards.iter())
            .find(|plan| plan.shard == shard(1))
            .unwrap();
        let view = survey.observation().zone.as_ref().unwrap();
        ticks.push(Seen {
            row: (plan.state, plan.blocker),
            replace: (survey.plan().steps.iter())
                .any(|step| matches!(step, Step::Replace { shard: at, .. } if *at == shard(1))),
            due: hold_due(records(view, shard(1)).unwrap(), false),
        });
    }
    Impaired {
        cell,
        lost,
        before,
        ticks,
        effects,
    }
}

/// The ticks each case runs after the last tick of [`impaired_over_a_created_receipt`], with no flip request.
const ENDED_TICKS: usize = 120;
/// The tick of [`ENDED_TICKS`], counted from 0, on which the loop flips shard 1 over its created, unheld receipt
/// when shard 2's volume reads in use.
const FLIP_TICK: usize = 66;

/// ONE-STATE ahead of CORRELATED-HOLD: while shard 1's owner requests its volume's retirement the shard reads
/// `RetirementRequested` on every tick, also on each tick its records meet `plan::hold_due` over a created, unheld
/// receipt beside shard 2's impaired volume. The plan holds no `Replace` for it on any of those ticks, so the loop
/// writes no version of the receipt, the latch included, makes no create, requests no attach and flips nothing.
/// Once the request has ended, shard 2's volume reads in use again and shard 1's records meet `hold_due` on no
/// tick, so nothing carries the impairment forward: the receipt takes no hold, no release and no further attempt,
/// and the loop's own step flips the shard once to the receipt's volume, on tick [`FLIP_TICK`] of those ticks.
#[test]
fn a_retirement_request_over_a_created_receipt_writes_no_hold_beside_an_impaired_volume() {
    let requested = (
        ShardState::RetirementRequested,
        Some(Blocker::RetirementRequested),
    );
    let Impaired {
        mut cell,
        lost,
        before,
        ticks,
        effects,
    } = impaired_over_a_created_receipt(true);
    let unheld = before.clone();
    for (tick, read) in ticks.iter().enumerate() {
        assert_eq!(read.row, requested, "tick {tick}");
        assert!(!read.replace, "tick {tick} plans the shard's replace step");
        assert_eq!(
            read.due,
            tick < IMPAIRED_TICKS,
            "tick {tick}: the hold is due while shard 2's volume reads impaired, and on no later tick"
        );
    }
    assert_eq!(
        effects_of(&cell),
        effects,
        "the receipt's versions, the creates, the attach requests and the flips"
    );
    assert_eq!(receipt(&cell, 1), Some(before));
    assert_eq!(cell.shard(1).generation, lost.generation);
    let mut flip = None;
    for tick in 0..ENDED_TICKS {
        tick_withdrawn(&mut cell, false);
        if flip.is_none() && flipped(&cell, &lost) {
            flip = Some(tick);
        }
    }
    let after = receipt(&cell, 1).unwrap();
    assert_eq!(made(&cell).len(), 1);
    assert_eq!(flip_breach(&cell, &lost), None);
    assert_eq!(
        flip,
        Some(FLIP_TICK),
        "the loop's own step flips the shard once the request has ended"
    );
    assert_eq!(
        (after.held, after.released, after.attempt),
        (false, false, unheld.attempt),
        "the receipt takes no hold, no release and no further attempt"
    );
    let mark = after
        .fence
        .expect("the fence's first barrier writes its mark");
    assert_eq!(mark.volume, lost.active);
    let unmarked = crate::failover::loss::Receipt {
        fence: None,
        ..after.clone()
    };
    assert_eq!(unmarked, unheld);
    assert_eq!(
        effects_of(&cell).versions,
        effects.versions + 2,
        "the receipt takes the fence's two write-backs alone after the request's end"
    );
    replaced_once(&cell, &lost, false).unwrap();
    cell.clean();
}

/// CORRELATED-HOLD over a created receipt, on the history of the case above with no flip request on the owner's
/// entry: the first tick that reads shard 2's volume impaired plans shard 1's `Replace`, whose one write latches
/// the receipt held at the same attempt and volume. The shard reads `ReplacementHeld` on every later tick, after
/// shard 2's volume reads in use again too, and the loop makes no create, requests no attach and flips nothing
/// until the operator's release, after which it flips once to the receipt's volume.
#[test]
fn without_the_request_the_impairment_latches_the_created_receipt_until_the_release() {
    let Impaired {
        mut cell,
        lost,
        before,
        ticks,
        effects,
    } = impaired_over_a_created_receipt(false);
    let latching = Seen {
        row: (
            ShardState::Replacing {
                phase: before.phase,
            },
            None,
        ),
        replace: true,
        due: true,
    };
    let held = Seen {
        row: (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold)),
        replace: false,
        due: false,
    };
    assert_eq!(ticks[0], latching);
    for (tick, read) in ticks.iter().enumerate().skip(1) {
        assert_eq!(*read, held, "tick {tick}");
    }
    let latched = Receipt {
        held: true,
        ..before
    };
    let one_write = Effects {
        versions: effects.versions + 1,
        ..effects
    };
    assert_eq!(receipt(&cell, 1).as_ref(), Some(&latched));
    assert_eq!(effects_of(&cell), one_write);
    for _ in 0..ENDED_TICKS {
        tick_withdrawn(&mut cell, false);
    }
    assert_eq!(
        receipt(&cell, 1).as_ref(),
        Some(&latched),
        "the hold outlives the impairment"
    );
    assert_eq!(effects_of(&cell), one_write);
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), before.request);
    assert!(released.unwrap().value().released);
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    replaced_once(&cell, &lost, false).unwrap();
    cell.clean();
}

/// Gives shard `number` the layout `layout` in the directory's listing and in the record of its active volume,
/// ahead of the zone's first tick.
fn restate(cell: &mut Cell, number: u32, layout: Layout) {
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.shards[number as usize - 1].layout = layout;
    plant_volume(cell, number, |record| record.layout = layout);
}

/// A zone of two shards whose second shard holds a layout of its own, twice the units of the first's, in the
/// directory and in its volume's record. The second shard's volume is lost, and its replacement's record holds
/// the second shard's layout. A replacement that took the first shard's layout, the zone's most common one or a
/// layout of the loop's own would hold the smaller one.
#[test]
fn a_lost_volume_s_replacement_takes_the_layout_its_shard_states_in_a_directory_of_two_layouts() {
    let mut cell = Cell::new(4, 2);
    let common = crate::failover::sim::layout();
    let own = Layout {
        units: 2 * common.units,
        ..common
    };
    restate(&mut cell, 2, own);
    cell.run_until(80, Cell::designated);
    assert!(cell.designated());
    let before = cell.shard(2);
    assert_eq!(record_of(&cell, cell.shard(1).active).layout, common);
    assert_eq!(record_of(&cell, before.active).layout, own);
    cell.fixture.world.volume(before.active, error());
    let flipped = |cell: &Cell| cell.shard(2).generation > before.generation;
    cell.run_until(FLIP_TICKS, flipped);
    assert!(flipped(&cell));
    assert_ne!(cell.shard(2).active, before.active);
    assert_eq!(record_of(&cell, cell.shard(2).active).layout, own);
}

/// LOST-VOLUME-LAYOUT: a newer directory states for shard 1 another layout than its volume's record holds, and
/// the volume is lost. Each tick's replace step raises `Reason::Step` with `ReconcileError::Layout` whose tag
/// states the record's layout, the shard holds no receipt and the provider gets no call. Once a directory states
/// the record's layout again, the loop replaces the volume under that layout. A step that took the directory's
/// layout would open its receipt on the first tick.
#[test]
fn a_directory_that_states_another_layout_than_the_lost_volume_s_record_opens_no_receipt() {
    use crate::failover::records::LayoutRefusal;
    let (mut cell, lost) = lost_zone();
    let held = record_of(&cell, lost.active).layout;
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.shards[0].layout.units = 2 * held.units;
    let differs = LayoutRefusal::Tag { listed: Some(held) };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(differs)));
    assert!(alarms(&mut cell, alarm));
    for _ in 0..3 {
        let (_, outcomes) = cell.tick();
        assert_eq!(replace_verdict(&outcomes), Some(alarm));
    }
    assert_eq!(receipt(&cell, 1), None);
    assert_eq!(calls(&cell), 0);
    assert!(!flipped(&cell, &lost));
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.shards[0].layout = held;
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    assert!(flipped(&cell, &lost));
    assert_eq!(record_of(&cell, cell.shard(1).active).layout, held);
}

/// ADMIT-BEFORE-RECEIPT: the provider refuses the layout of shard 1's lost volume. Each tick's replace step
/// raises the provider's refusal, the shard holds no receipt and the provider gets no create. Once the provider
/// admits the layout, the loop replaces the volume. A step that wrote its receipt behind
/// `Layout::check_created` alone would hold an open receipt on the first tick.
#[test]
fn a_layout_the_provider_refuses_opens_no_receipt_until_the_provider_admits_it() {
    let (mut cell, lost) = lost_zone();
    let held = record_of(&cell, lost.active).layout;
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let clause = crate::failover::records::LayoutRefusal::TooWide {
        units: held.units,
        max: held.units - 1,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    assert!(alarms(&mut cell, alarm));
    for _ in 0..3 {
        let (_, outcomes) = cell.tick();
        assert_eq!(replace_verdict(&outcomes), Some(alarm));
    }
    assert_eq!(receipt(&cell, 1), None);
    assert_eq!(calls(&cell), 0);
    cell.fixture.world.provider.volume_units = None;
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    assert!(flipped(&cell, &lost));
    assert_eq!(record_of(&cell, cell.shard(1).active).layout, held);
}

/// CORRELATED-HOLD ahead of the layout stops: shard 1's volume is lost beside shard 2's impaired volume while a
/// layout stop stands, first a directory that states another layout than the volume's record and then a provider
/// that refuses the record's layout. The step writes the held receipt under the record's layout. The peer
/// recovers and the stop's cause is put right, and the provider gets no create until the operator's release. A
/// step that stopped ahead of the receipt would open an unheld receipt once the peer had recovered and send its
/// create with no release.
#[test]
fn a_correlated_loss_at_a_layout_stop_holds_its_receipt_and_creates_nothing_ahead_of_the_release() {
    for refusing in [false, true] {
        let (mut cell, lost) = lost_zone();
        let held = record_of(&cell, lost.active).layout;
        cell.fixture.world.volume(volume(2), warning());
        if refusing {
            cell.fixture.world.provider.volume_units = Some(held.units + 1);
        } else {
            let listing = cell.fixture.listing.as_mut().unwrap();
            listing.version += 1;
            listing.shards[0].layout.units = 2 * held.units;
        }
        for _ in 0..10 {
            cell.tick();
        }
        let latched = receipt(&cell, 1).expect("the hold latches a receipt at the stop");
        assert!(latched.held, "refusing {refusing}: {latched:?}");
        assert_eq!(latched.layout, held, "refusing {refusing}");
        assert_eq!(calls(&cell), 0);
        cell.fixture.world.volume(volume(2), in_use());
        if refusing {
            cell.fixture.world.provider.volume_units = None;
        } else {
            let listing = cell.fixture.listing.as_mut().unwrap();
            listing.version += 1;
            listing.shards[0].layout = held;
        }
        for _ in 0..10 {
            cell.tick();
        }
        assert!(receipt(&cell, 1).unwrap().held, "refusing {refusing}");
        assert_eq!(
            calls(&cell),
            0,
            "refusing {refusing}: no create ahead of the release"
        );
        assert!(!flipped(&cell, &lost));
        let mut operator = Reconciler::new(reconciler_client(cell.store()));
        let released = operator.release_hold(&OperatorRelease::diagnosed(), latched.request);
        assert!(released.unwrap().value().released);
        cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
        assert!(flipped(&cell, &lost), "refusing {refusing}");
        assert_eq!(record_of(&cell, cell.shard(1).active).layout, held);
    }
}

#[test]
fn a_correlated_loss_beside_a_refused_directory_layout_holds_its_receipt_and_creates_nothing_ahead_of_the_release()
 {
    let mut cell = Cell::new(4, 2);
    let stated = crate::failover::sim::layout();
    let (slots, entries) = (u64::from(stated.slots), u64::from(stated.entries));
    let units = crate::failover::records::prefix_floor(slots, entries).unwrap();
    let recorded = Layout { units, ..stated };
    assert_eq!(recorded.check_floor(), Ok(()));
    assert!(recorded.check_created().is_err());
    assert_eq!(stated.check_created(), Ok(()));
    restate(&mut cell, 1, recorded);
    cell.run_until(80, Cell::designated);
    assert!(cell.designated());
    let lost = cell.shard(1);
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.shards[0].layout = stated;
    cell.fixture.world.provider.volume_units = Some(stated.units + 1);
    cell.fixture.world.volume(volume(2), warning());
    cell.fixture.world.volume(volume(1), error());
    for _ in 0..10 {
        cell.tick();
    }
    let latched = receipt(&cell, 1).expect(
        "the record's layout passes the floor alone, the directory's can be created and the provider refuses \
         it: the hold latches a receipt",
    );
    assert!(latched.held, "{latched:?}");
    assert_eq!(latched.layout, stated);
    assert_eq!(calls(&cell), 0);
    cell.fixture.world.volume(volume(2), in_use());
    for _ in 0..10 {
        cell.tick();
    }
    cell.fixture.world.provider.volume_units = None;
    for _ in 0..10 {
        cell.tick();
    }
    assert_eq!(
        receipt(&cell, 1).as_ref(),
        Some(&latched),
        "the peer recovers and then the provider admits the layout: the one held receipt stands"
    );
    assert_eq!(calls(&cell), 0, "no create ahead of the release");
    assert!(!flipped(&cell, &lost));
    let mut operator = Reconciler::new(reconciler_client(cell.store()));
    let released = operator.release_hold(&OperatorRelease::diagnosed(), latched.request);
    assert!(released.unwrap().value().released);
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    assert!(flipped(&cell, &lost));
    assert_eq!(record_of(&cell, cell.shard(1).active).layout, stated);
}

#[test]
fn a_receipt_released_under_a_layout_that_the_provider_refuses_keeps_it_through_a_restated_directory()
 {
    use crate::failover::loss::Provider as _;
    let mut cell = Cell::new(4, 2);
    let stated = crate::failover::sim::layout();
    let (slots, entries) = (u64::from(stated.slots), u64::from(stated.entries));
    let units = crate::failover::records::prefix_floor(slots, entries).unwrap();
    let recorded = Layout { units, ..stated };
    assert!(recorded.check_created().is_err());
    restate(&mut cell, 1, recorded);
    cell.run_until(80, Cell::designated);
    assert!(cell.designated());
    let lost = cell.shard(1);
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.shards[0].layout = stated;
    cell.fixture.world.provider.volume_units = Some(stated.units + 1);
    cell.fixture.world.volume(volume(2), warning());
    cell.fixture.world.volume(volume(1), error());
    for _ in 0..10 {
        cell.tick();
    }
    let latched = receipt(&cell, 1).expect("the hold latches a receipt");
    assert_eq!((latched.held, latched.layout), (true, stated));
    let restated = Layout {
        units: stated.units - 2,
        ..stated
    };
    assert_eq!(restated.check_created(), Ok(()));
    let provider = &cell.fixture.world.provider;
    assert_eq!(provider.admits(&restated), Ok(()));
    let refusal = provider.admits(&stated).unwrap_err();
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.shards[0].layout = restated;
    cell.fixture.world.volume(volume(2), in_use());
    let mut operator = Reconciler::new(reconciler_client(cell.store()));
    let released = operator.release_hold(&OperatorRelease::diagnosed(), latched.request);
    assert!(released.unwrap().value().released);
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(refusal)));
    for tick in 0..10 {
        let (_, outcomes) = cell.tick();
        assert_eq!(replace_verdict(&outcomes), Some(alarm), "tick {tick}");
    }
    let kept = receipt(&cell, 1).unwrap();
    assert_eq!(
        (kept.layout, kept.phase, kept.released),
        (stated, Phase::Open, true),
        "the released receipt keeps the layout it was held under, whatever the directory states then"
    );
    assert_eq!(calls(&cell), 0);
    cell.fixture.world.provider.volume_units = None;
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    assert!(
        flipped(&cell, &lost),
        "the provider's admission of the receipt's layout ends the stop"
    );
    assert_eq!(record_of(&cell, cell.shard(1).active).layout, stated);
}

fn stop_between_the_create_s_writes(cell: &mut Cell) -> VolumeId {
    let key = Key::Replacement(shard(1));
    let mut armed = false;
    for _ in 0..FLIP_TICKS {
        let open = receipt(cell, 1).is_some_and(|held| held.phase == Phase::Open);
        if open && !armed {
            fail_next_write_to(cell, key, Some(key));
            armed = true;
        }
        cell.tick();
        if receipt(cell, 1).is_some_and(|held| held.phase != Phase::Open) {
            break;
        }
    }
    let held = receipt(cell, 1).unwrap();
    assert_eq!((held.phase, held.held), (Phase::Issued, false));
    let made = made(cell);
    assert_eq!(made.len(), 1);
    let record = record_of(cell, made[0].1);
    assert_eq!(
        (record.shard, record.state),
        (Some(shard(1)), VolumeState::Provisioning)
    );
    let row = condition(ListedVolumeState::Creating, VolumeStatus::Ok);
    cell.fixture.world.volume(made[0].1, row);
    made[0].1
}

#[test]
fn a_create_stopped_between_its_volume_record_and_its_receipt_settles_on_the_retry_of_its_token() {
    for restart in [false, true] {
        let (mut cell, lost) = lost_zone();
        let made = stop_between_the_create_s_writes(&mut cell);
        if restart {
            cell.restart();
        }
        let mut slow = 6;
        for tick in 0..FLIP_TICKS {
            cell.tick();
            let held = receipt(&cell, 1);
            assert!(
                held.as_ref().is_none_or(|held| !held.held),
                "restart {restart}, tick {tick}: {held:?}"
            );
            let created = held.is_some_and(|held| held.phase == Phase::Created(made));
            slow -= usize::from(created && slow > 0);
            if slow == 0 {
                let row = condition(ListedVolumeState::Available, VolumeStatus::Ok);
                cell.fixture.world.volume(made, row);
            }
            if flipped(&cell, &lost) {
                break;
            }
        }
        assert_eq!(cell.shard(1).active, made, "restart {restart}");
        for _ in 0..4 {
            cell.tick();
        }
        replaced_once(&cell, &lost, false).unwrap();
    }
}

#[test]
fn a_create_stopped_between_its_two_writes_still_holds_beside_another_shard_s_impaired_volume() {
    let (mut cell, lost) = lost_zone();
    let made = stop_between_the_create_s_writes(&mut cell);
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    cell.fixture.world.volume(lost.other.active, impaired);
    let calls = calls(&cell);
    let (_, outcomes) = cell.tick();
    assert_eq!(
        replaced(&outcomes),
        [Replaced::Latched],
        "the step latches the hold"
    );
    for tick in 0..20 {
        let held = receipt(&cell, 1).unwrap();
        assert_eq!(
            (held.phase, held.held),
            (Phase::Issued, true),
            "tick {tick}"
        );
        cell.tick();
    }
    assert!(!flipped(&cell, &lost));
    assert_eq!(self::calls(&cell), calls, "the held create sends no token");
    assert_eq!(record_of(&cell, made).state, VolumeState::Provisioning);
}

#[path = "replace_attach_host.rs"]
mod attach_host;
#[path = "replace_barrier.rs"]
mod barrier;
#[path = "replace_fence.rs"]
pub(super) mod fence;
#[path = "replace_foreign.rs"]
mod foreign;
#[path = "replace_stage.rs"]
mod stage;

/// The directory and the volume's record state for shard 1 a layout that passes `Layout::check_floor` and fails
/// `Layout::check_created`. The zone starts and names a standby for each shard. Shard 1's active volume then reads lost: each tick's replace
/// step raises `Reason::Step` with `ReconcileError::Layout`, and the shard keeps its volume with no receipt.
#[test]
fn a_shard_whose_stated_layout_passes_the_floor_alone_serves_and_its_lost_volume_alarms_layout() {
    let mut cell = Cell::new(4, 2);
    let held = crate::failover::sim::layout();
    let (slots, entries) = (u64::from(held.slots), u64::from(held.entries));
    let units = crate::failover::records::prefix_floor(slots, entries).unwrap();
    let stated = Layout { units, ..held };
    assert_eq!(stated.check_floor(), Ok(()));
    let clause = stated.check_created().unwrap_err();
    restate(&mut cell, 1, stated);
    cell.run_until(80, Cell::designated);
    assert!(cell.designated());
    let lost = cell.shard(1);
    cell.fixture.world.volume(volume(1), error());
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    assert!(alarms(&mut cell, alarm));
    for _ in 0..3 {
        let (_, outcomes) = cell.tick();
        assert_eq!(replace_verdict(&outcomes), Some(alarm));
    }
    assert!(!flipped(&cell, &lost));
    assert_eq!(receipt(&cell, 1), None);
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.shards[0].layout = held;
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    assert!(flipped(&cell, &lost));
    assert_eq!(record_of(&cell, cell.shard(1).active).layout, held);
}
