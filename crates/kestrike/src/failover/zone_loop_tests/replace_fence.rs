use crate::failover::attachments::InstanceId;
use crate::failover::loss::Phase;
use crate::failover::reconcile::{Fence, Flip, ReconcileError, Settle, StandbyGate};
use crate::failover::records::{EventKind, VolumeId, VolumeRecord, VolumeState};
use crate::failover::retire::Target;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Tick, Verdict};
use crate::failover::zone_loop::observe::ShardView;
use crate::failover::zone_loop::plan::Survey;
use crate::failover::zone_loop::reclaim::{Fenced as Stepped, Marks};
use crate::failover::zone_loop::replace::Replaced;
use crate::failover::zone_loop::sources::DetachReply;
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use super::super::actuate::{Cell, Faults, plant_record, plant_stored, shard};
use super::super::directory::instance;
use super::super::observe::{S, in_use, unvalued};
use super::super::turns::replace_of;
use super::super::world::{DetachFault, Event};
use super::{FLIP_TICKS, Lost, flipped, lost_zone, named, peer, receipt, record_of};

const SETTLE_US: u64 = 300 * S;
const TICK_US: u64 = 10 * S;

struct Fenced {
    cell: Cell,
    lost: Lost,
    spare: VolumeId,
    bound: Vec<InstanceId>,
}

fn fenced_zone() -> Fenced {
    let (mut cell, lost) = lost_zone();
    let spare = named(&mut cell);
    let bound = listed(&cell, lost.active);
    assert!(bound.contains(&instance(lost.owner.get())), "{bound:?}");
    Fenced {
        cell,
        lost,
        spare,
        bound,
    }
}

fn listed(cell: &Cell, volume: VolumeId) -> Vec<InstanceId> {
    let rows = cell.fixture.world.volumes.iter();
    let row = rows.clone().find(|row| row.volume == volume).unwrap();
    let ids = row.attachments.iter().filter_map(|id| InstanceId::new(id));
    ids.collect()
}

struct Turn {
    at: u64,
    step: Option<Outcome>,
    detaches: Vec<(VolumeId, InstanceId)>,
}

fn turn(cell: &mut Cell) -> Turn {
    let (at, from) = (cell.now_us, cell.fixture.world.events().len());
    let (_, outcomes) = cell.tick();
    let events = cell.fixture.world.events();
    let detaches = events[from..].iter().filter_map(|event| match *event {
        Event::Detach(volume, instance) => Some((volume, instance)),
        _ => None,
    });
    Turn {
        at,
        step: replace_of(&outcomes, 1),
        detaches: detaches.collect(),
    }
}

fn verdict(turn: &Turn) -> Option<Verdict> {
    turn.step.map(|step| step.verdict)
}

fn turns_to_flip(cell: &mut Cell, lost: &Lost) -> Vec<Turn> {
    let mut turns = Vec::new();
    while turns.len() < FLIP_TICKS && !flipped(cell, lost) {
        turns.push(turn(cell));
    }
    assert!(flipped(cell, lost), "no flip within {FLIP_TICKS} ticks");
    turns
}

fn generation_once(cell: &Cell, lost: &Lost) {
    let now = cell.shard(1);
    assert_eq!(now.generation.get(), lost.generation.get() + 1);
    let flips = cell.store().0.borrow().flips.clone();
    assert_eq!(flips, [lost.generation.get()]);
    assert_eq!(record_of(cell, lost.active).state, VolumeState::Retired);
    assert!(listed(cell, lost.active).is_empty());
}

fn kept(cell: &mut Cell) -> u64 {
    for _ in 0..FLIP_TICKS {
        if let Some(at) = cell.zone.fence_kept(shard(1)).flatten() {
            return at;
        }
        turn(cell);
    }
    panic!("no first listing within {FLIP_TICKS} ticks");
}

fn stage_limit(cell: &Cell) -> u64 {
    let from = cell.zone.stage_from(shard(1));
    from.expect("the loop counts shard 1's loss stage") + 3 * SETTLE_US
}

fn sorted(mut ids: Vec<InstanceId>) -> Vec<InstanceId> {
    ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    ids
}

#[test]
fn the_fence_detaches_each_bound_instance_and_flips_once_behind_two_settled_listings() {
    let Fenced {
        mut cell,
        lost,
        bound,
        ..
    } = fenced_zone();
    assert_eq!(bound.len(), 2, "the owner and the standby: {bound:?}");
    let first = turn(&mut cell);
    assert_eq!(verdict(&first), Some(Verdict::Wait(Reason::Settling)));
    let replaced = first.step.and_then(|step| step.replaced);
    assert_eq!(replaced, Some(Replaced::Fenced(DetachReply::Accepted)));
    assert!(
        first
            .detaches
            .iter()
            .all(|&(volume, _)| volume == lost.active)
    );
    let sent = first
        .detaches
        .iter()
        .map(|&(_, instance)| instance)
        .collect();
    assert_eq!(sorted(sent), sorted(bound));
    assert!(!flipped(&cell, &lost));
    let origin = first.at + 2 * TICK_US;
    let turns = turns_to_flip(&mut cell, &lost);
    let (last, waits) = turns.split_last().unwrap();
    for waited in waits {
        assert_eq!(
            verdict(waited),
            Some(Verdict::Wait(Reason::Settling)),
            "{}",
            waited.at
        );
        assert!(waited.detaches.is_empty(), "{}", waited.at);
    }
    assert_eq!(
        last.step.and_then(|step| step.replaced),
        Some(Replaced::Flipped)
    );
    assert!(
        last.at >= origin + TICK_US + 2 * SETTLE_US,
        "{} {origin}",
        last.at
    );
    assert!(
        last.at < origin + 2 * TICK_US + 2 * SETTLE_US,
        "{} {origin}",
        last.at
    );
    generation_once(&cell, &lost);
    cell.clean();
}

#[derive(Debug, Clone, Copy)]
enum Unread {
    Empty,
    Malformed,
    Failed,
    OwnEmpty,
    OwnMalformed,
}

#[test]
fn an_unreadable_entry_or_a_failed_listing_drops_the_first_listing() {
    let cases = [
        Unread::Empty,
        Unread::Malformed,
        Unread::Failed,
        Unread::OwnEmpty,
        Unread::OwnMalformed,
    ];
    for unread in cases {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let at = kept(&mut cell);
        let limit = cell.zone.fence_from(shard(1)).unwrap() + 3 * SETTLE_US;
        let world = &mut cell.fixture.world;
        let row = world
            .volumes
            .iter_mut()
            .find(|row| row.volume == lost.active);
        match unread {
            Unread::Empty => row.unwrap().attachments.push(String::new()),
            Unread::Malformed => row.unwrap().attachments.push("i-0BAD".to_owned()),
            Unread::Failed => {
                world.faults.unlisted.insert(lost.active);
            }
            Unread::OwnEmpty | Unread::OwnMalformed => {
                let entry = match unread {
                    Unread::OwnEmpty => String::new(),
                    _ => "i-0BAD".to_owned(),
                };
                let scripted = std::iter::repeat_n(vec![entry], 64).collect();
                world.faults.listings.insert(lost.active, scripted);
            }
        }
        for _ in 0..SETTLE_US / TICK_US {
            let held = turn(&mut cell);
            assert_eq!(
                verdict(&held),
                Some(Verdict::Wait(Reason::Unlisted)),
                "{unread:?}"
            );
            assert!(held.detaches.is_empty(), "{unread:?}");
            assert!(!flipped(&cell, &lost), "{unread:?}");
        }
        assert_eq!(cell.zone.fence_kept(shard(1)), None, "{unread:?} {at}");
        let world = &mut cell.fixture.world;
        world.faults.unlisted.clear();
        world.faults.listings.clear();
        let row = world
            .volumes
            .iter_mut()
            .find(|row| row.volume == lost.active);
        row.unwrap().attachments.clear();
        let clean = turn(&mut cell);
        assert_eq!(
            verdict(&clean),
            Some(Verdict::Wait(Reason::Settling)),
            "{unread:?}"
        );
        assert_eq!(cell.zone.fence_kept(shard(1)), Some(None), "{unread:?}");
        let dating = turn(&mut cell);
        let dated = Some(Some(dating.at));
        assert_eq!(cell.zone.fence_kept(shard(1)), dated, "{unread:?}");
        let mut turns = vec![dating];
        turns.extend(turns_to_flip(&mut cell, &lost));
        let (last, waits) = turns.split_last().unwrap();
        for waited in waits {
            let expected = match waited.at >= limit {
                true => Verdict::Alarm(Reason::Fence),
                false => Verdict::Wait(Reason::Settling),
            };
            assert_eq!(verdict(waited), Some(expected), "{unread:?} {}", waited.at);
        }
        assert_eq!(last.at, clean.at + TICK_US + SETTLE_US, "{unread:?}");
        let flip = last.step.and_then(|step| step.replaced);
        assert_eq!(flip, Some(Replaced::Flipped), "{unread:?}");
        generation_once(&cell, &lost);
    }
}

#[derive(Debug, Clone, Copy)]
enum Unanswered {
    Own,
    Survey,
    Relisted,
    Omitted,
    Elsewhere,
    Late,
}

/// An `Unlisted` fence listing invalidates the first clean listing even when the survey row is clean. A failed
/// survey listing with no sighting invalidates the first clean listing, even if both reads miss a relisting.
#[test]
fn an_unlisted_answer_between_the_two_clean_listings_restarts_the_flip_s_pair() {
    let unanswered = [
        Unanswered::Own,
        Unanswered::Survey,
        Unanswered::Relisted,
        Unanswered::Omitted,
        Unanswered::Elsewhere,
        Unanswered::Late,
    ];
    for unanswered in unanswered {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let at = kept(&mut cell);
        while cell.now_us < at + SETTLE_US / 3 {
            let waited = turn(&mut cell);
            let settling = Some(Verdict::Wait(Reason::Settling));
            assert_eq!(verdict(&waited), settling, "{unanswered:?}");
        }
        let owner = instance(lost.owner.get());
        let world = &mut cell.fixture.world;
        match unanswered {
            Unanswered::Own => {
                world.faults.unlisted.insert(lost.active);
            }
            Unanswered::Survey => world.faults.volumes = true,
            Unanswered::Relisted => {
                world.faults.unlisted.insert(lost.active);
                world.faults.volumes = true;
                world.attach(lost.active, owner);
            }
            Unanswered::Omitted => {
                let rows = world.omitting(lost.active);
                world.faults.surveys.push_back(rows);
            }
            Unanswered::Elsewhere => {
                let rows = world.elsewhere();
                world.faults.surveys.push_back(rows);
            }
            Unanswered::Late => world.faults.late.1 = true,
        }
        let unread = turn(&mut cell);
        assert!(!flipped(&cell, &lost), "{unanswered:?}");
        let world = &mut cell.fixture.world;
        world.faults.unlisted.clear();
        (world.faults.volumes, world.faults.late) = (false, (false, false));
        if matches!(unanswered, Unanswered::Relisted) {
            world.detach(lost.active, owner);
        }
        let turns = turns_to_flip(&mut cell, &lost);
        let flip_at = turns.last().unwrap().at;
        assert!(
            flip_at >= unread.at + 2 * TICK_US + SETTLE_US,
            "{unanswered:?}: flip {flip_at}, unread answer {}",
            unread.at
        );
        generation_once(&cell, &lost);
    }
}

/// The fence counts a whole listing as clean when the displaced volume's row has empty `attachments`.
#[test]
fn a_whole_listing_that_holds_the_volume_with_no_attachment_keeps_the_first_listing_and_flips() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let at = kept(&mut cell);
    while cell.now_us < at + SETTLE_US / 3 {
        turn(&mut cell);
    }
    let world = &mut cell.fixture.world;
    let rows = world.volumes.clone();
    let row = rows.iter().find(|row| row.volume == lost.active);
    assert!(row.is_some_and(|row| row.attachments.is_empty()), "{row:?}");
    world.faults.surveys.push_back(rows);
    let standing = turn(&mut cell);
    assert_eq!(cell.zone.fence_kept(shard(1)), Some(Some(at)));
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert_eq!(
        flip_at,
        at + SETTLE_US,
        "the standing listing at {}",
        standing.at
    );
    assert!(flip_at < standing.at + TICK_US + SETTLE_US);
    generation_once(&cell, &lost);
}

/// On the tick that would write the flip, the writing step's own listing of the displaced volume alone shows the
/// volume `in-use` with no attachment record, which the EC2 adapter lists as one entry whose instance cannot be
/// read, while the survey's row of that tick reads clean. The listing counts as no clean listing: the step waits
/// `Unlisted`, sends no detach, writes no flip and drops its first listing, so the flip follows two clean listings
/// a settle time apart behind it.
#[test]
fn an_in_use_listing_with_no_record_the_writing_step_alone_reads_drops_the_first_listing() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let at = kept(&mut cell);
    while cell.now_us < at + SETTLE_US {
        let waited = turn(&mut cell);
        assert!(!flipped(&cell, &lost), "{}", waited.at);
    }
    let unread = vec![String::new()];
    cell.fixture
        .world
        .faults
        .listings
        .insert(lost.active, [unread].into());
    let held = turn(&mut cell);
    assert_eq!(verdict(&held), Some(Verdict::Wait(Reason::Unlisted)));
    assert!(held.detaches.is_empty(), "{:?}", held.detaches);
    assert!(!flipped(&cell, &lost));
    assert!(listed(&cell, lost.active).is_empty());
    assert_eq!(cell.zone.fence_kept(shard(1)), None);
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(
        flip_at > held.at + TICK_US + SETTLE_US,
        "{flip_at} {}",
        held.at
    );
    generation_once(&cell, &lost);
}

/// A survey whose row lists the displaced volume `in-use` with no attachment record shows an attachment whose
/// instance cannot be read: it drops the fence's first listing, and the step sends no detach and writes no flip,
/// while the one-volume listing of the zone double reads the same row as one unreadable entry. Once the row reads
/// clean, the flip follows two clean listings a settle time apart behind it.
#[test]
fn a_survey_row_in_use_with_no_record_drops_the_first_listing() {
    use crate::failover::zone_loop::evidence::ListedVolumeState;
    let Fenced { mut cell, lost, .. } = fenced_zone();
    kept(&mut cell);
    let world = &mut cell.fixture.world;
    let found = world
        .volumes
        .iter_mut()
        .find(|row| row.volume == lost.active);
    let found = found.unwrap();
    assert!(found.attachments.is_empty());
    let state = found.condition.state;
    found.condition.state = ListedVolumeState::InUse;
    for _ in 0..3 {
        let held = turn(&mut cell);
        assert!(held.detaches.is_empty(), "{:?}", held.detaches);
        assert!(!flipped(&cell, &lost));
        assert_eq!(cell.zone.fence_kept(shard(1)), None);
    }
    let world = &mut cell.fixture.world;
    use crate::failover::attachments::ControlPlane;
    assert_eq!(world.attachments(&lost.active), Ok(vec![String::new()]));
    let found = world
        .volumes
        .iter_mut()
        .find(|row| row.volume == lost.active);
    found.unwrap().condition.state = state;
    let cleared = cell.now_us;
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(
        flip_at >= cleared + TICK_US + SETTLE_US,
        "{flip_at} {cleared}"
    );
    generation_once(&cell, &lost);
}

/// A volume listing that the source refuses still carries its sightings (`VolumeSource::sighted`): a sighting of
/// a bound instance on the displaced volume, from a row the source read ahead of the refusal, drops the fence's
/// first listing, as the same row of a whole listing does, and the flip follows two clean listings behind it. A
/// refused listing with zero sightings of the volume drops the first listing too.
#[test]
fn a_sighting_in_a_volume_listing_the_source_refuses_drops_the_first_listing() {
    for sighted in [true, false] {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let at = kept(&mut cell);
        let owner = instance(lost.owner.get()).as_str().to_owned();
        let world = &mut cell.fixture.world;
        world.faults.volumes = true;
        if sighted {
            world.faults.sightings = vec![(lost.active, vec![owner])];
        }
        let refused = turn(&mut cell);
        assert!(!flipped(&cell, &lost), "{sighted}");
        assert!(
            refused.detaches.is_empty(),
            "{sighted}: {:?}",
            refused.detaches
        );
        let kept_now = cell.zone.fence_kept(shard(1));
        assert_eq!(kept_now, None, "{sighted} {at}");
        cell.fixture.world.faults.volumes = false;
        let cleared = cell.now_us;
        let turns = turns_to_flip(&mut cell, &lost);
        let flip_at = turns.last().unwrap().at;
        assert!(
            flip_at >= cleared + TICK_US + SETTLE_US,
            "{sighted}: {flip_at} {cleared}"
        );
        generation_once(&cell, &lost);
    }
}

#[test]
fn an_instance_no_entry_binds_alarms_foreign_with_no_detach_and_no_flip() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let foreign = instance(9);
    cell.fixture.world.attach(lost.active, foreign);
    for _ in 0..4 * SETTLE_US / TICK_US {
        let alarmed = turn(&mut cell);
        assert_eq!(
            verdict(&alarmed),
            Some(Verdict::Alarm(Reason::Foreign)),
            "{}",
            alarmed.at
        );
        assert!(alarmed.detaches.is_empty(), "{}", alarmed.at);
        assert!(!flipped(&cell, &lost));
    }
    assert_eq!(cell.zone.fence_kept(shard(1)), None);
}

#[test]
fn an_unknown_detach_reply_waits_and_repeats_its_request_after_the_settle_time() {
    let Fenced {
        mut cell,
        lost,
        bound,
        ..
    } = fenced_zone();
    let unknown = DetachFault::Unknown { detached: false };
    cell.fixture.world.faults.detach.extend([unknown; 2]);
    let first = turn(&mut cell);
    assert_eq!(verdict(&first), Some(Verdict::Wait(Reason::Unknown)));
    let replaced = first.step.and_then(|step| step.replaced);
    assert_eq!(replaced, Some(Replaced::Fenced(DetachReply::Unknown)));
    assert_eq!(first.detaches.len(), bound.len());
    let mut repeat = None;
    while repeat.is_none() {
        let waited = turn(&mut cell);
        assert!(!flipped(&cell, &lost));
        if !waited.detaches.is_empty() {
            repeat = Some(waited);
        } else {
            assert_eq!(
                verdict(&waited),
                Some(Verdict::Wait(Reason::Settling)),
                "{}",
                waited.at
            );
        }
    }
    let repeat = repeat.unwrap();
    assert_eq!(repeat.at - first.at, SETTLE_US);
    assert_eq!(repeat.detaches.len(), bound.len());
    let turns = turns_to_flip(&mut cell, &lost);
    assert!(turns.last().unwrap().at >= repeat.at + 2 * TICK_US + 2 * SETTLE_US);
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn a_bound_instance_listed_again_drops_the_first_listing_and_is_detached_again() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let at = kept(&mut cell);
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let relisted = turn(&mut cell);
    assert_eq!(relisted.detaches, [(lost.active, owner)]);
    assert_eq!(verdict(&relisted), Some(Verdict::Wait(Reason::Settling)));
    assert_eq!(cell.zone.fence_kept(shard(1)), None);
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(
        flip_at >= relisted.at + 2 * TICK_US + 2 * SETTLE_US,
        "{flip_at} {at}"
    );
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn a_restarted_loop_takes_one_tick_after_its_first_survey_as_the_fence_s_last_return() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    let unrestarted = first.at + 2 * TICK_US + 2 * SETTLE_US;
    while cell.now_us < first.at + SETTLE_US {
        turn(&mut cell);
    }
    cell.restart();
    let started = cell.now_us;
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(
        flip_at >= started + 2 * TICK_US + 2 * SETTLE_US,
        "{flip_at} {started}"
    );
    assert!(flip_at > unrestarted, "the restart postpones the flip");
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn a_second_loop_sends_its_own_detaches_and_the_shard_flips_once() {
    use super::super::actuate::{After, Hook};
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let quiet = Faults::default();
    let (hook, after) = (Hook::default(), After::default());
    let mut second = Cell::open(&cell.fixture, &quiet, &hook, &after, &cell.bounds);
    let gate = StandbyGate::qualified();
    cell.fixture
        .world
        .faults
        .detach
        .extend([DetachFault::Lingers; 2]);
    let mut sent = [0, 0];
    for _ in 0..FLIP_TICKS {
        let from = cell.fixture.world.events().len();
        let directory = Ok(cell.fixture.directory());
        let theirs = second.survey(directory, &mut cell.fixture.world, cell.now_us);
        let world = &mut cell.fixture.world;
        second.actuate(&gate, &theirs, cell.now_us, world).unwrap();
        let detached = |event: &Event| matches!(event, Event::Detach(..));
        sent[1] += cell.fixture.world.events()[from..]
            .iter()
            .filter(|e| detached(e))
            .count();
        sent[0] += turn(&mut cell).detaches.len();
        if flipped(&cell, &lost) {
            break;
        }
    }
    assert!(sent[0] > 0 && sent[1] > 0, "{sent:?}");
    for _ in 0..2 {
        let directory = Ok(cell.fixture.directory());
        let theirs = second.survey(directory, &mut cell.fixture.world, cell.now_us);
        let world = &mut cell.fixture.world;
        second.actuate(&gate, &theirs, cell.now_us, world).unwrap();
        turn(&mut cell);
    }
    generation_once(&cell, &lost);
    assert_eq!(cell.zone.fence_kept(shard(1)), None);
    assert_eq!(second.fence_kept(shard(1)), None);
    cell.clean();
}

#[test]
fn a_hold_latched_behind_the_fence_writes_no_flip_until_its_release() {
    use crate::failover::reconcile::OperatorRelease;
    let Fenced { mut cell, lost, .. } = fenced_zone();
    kept(&mut cell);
    let request = receipt(&cell, 1).unwrap().request;
    let latched = peer(&cell).latch(&StandbyGate::qualified(), request);
    assert!(latched.unwrap().value().held);
    for _ in 0..2 * SETTLE_US / TICK_US {
        let held = turn(&mut cell);
        assert_eq!(
            verdict(&held),
            None,
            "the plan holds no step of a held receipt"
        );
        assert!(held.detaches.is_empty());
        assert!(!flipped(&cell, &lost));
    }
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
    assert!(released.unwrap().value().released);
    turns_to_flip(&mut cell, &lost);
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn an_abandon_behind_the_fence_drops_its_listings() {
    use super::super::observe::error;
    let Fenced {
        mut cell,
        lost,
        spare,
        ..
    } = fenced_zone();
    kept(&mut cell);
    cell.fixture.world.volume(spare, error());
    for _ in 0..FLIP_TICKS {
        turn(&mut cell);
        if receipt(&cell, 1).is_some_and(|held| held.attempt > 1) {
            break;
        }
    }
    let next = receipt(&cell, 1).unwrap();
    assert_eq!((next.attempt, next.phase.volume()), (2, None));
    turn(&mut cell);
    assert_eq!(cell.zone.fence_kept(shard(1)), None);
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_loss_that_stops_reading_confirmed_behind_the_fence_s_detach_flips_on_its_kept_loss_evidence() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    let at = kept(&mut cell);
    cell.fixture.world.volume(lost.active, in_use());
    let turns = turns_to_flip(&mut cell, &lost);
    for turn in &turns {
        assert_ne!(
            verdict(turn),
            Some(Verdict::Alarm(Reason::Fence)),
            "{}",
            turn.at
        );
        assert_ne!(
            verdict(turn),
            Some(Verdict::Wait(Reason::Unconfirmed)),
            "{}",
            turn.at
        );
        assert!(turn.detaches.is_empty(), "{}", turn.at);
    }
    let flip_at = turns.last().unwrap().at;
    assert!(flip_at >= at + SETTLE_US, "{flip_at} {at}");
    assert!(flip_at < first.at + TICK_US + 3 * SETTLE_US, "{flip_at}");
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn a_spare_that_reads_lost_on_an_incomplete_view_behind_the_fence_s_detach_alarms_fence_at_once() {
    use super::super::observe::error;
    use crate::failover::loss::Health;
    let Fenced {
        mut cell,
        lost,
        spare,
        ..
    } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    cell.fixture.world.volume(spare, error());
    let other = lost.other.active;
    cell.fixture.world.volumes.retain(|row| row.volume != other);
    let bound = first.at + TICK_US + 3 * SETTLE_US;
    let mut alarms = 0;
    while cell.now_us <= bound + TICK_US {
        let waited = turn(&mut cell);
        assert!(waited.detaches.is_empty(), "{}", waited.at);
        assert!(!flipped(&cell, &lost), "{}", waited.at);
        assert_eq!(receipt(&cell, 1).unwrap().attempt, 1);
        let health = cell.zone.volumes.health(spare, cell.zone.ticks);
        if health != Some(Health::Lost) {
            assert!(waited.at < bound, "{}", waited.at);
            continue;
        }
        let fence = Some(Verdict::Alarm(Reason::Fence));
        assert_eq!(verdict(&waited), fence, "{}", waited.at);
        alarms += usize::from(waited.at < bound);
    }
    assert!(alarms > 0);
}

#[test]
fn a_fence_past_its_bound_alarms_on_ticks_whose_write_and_call_budgets_are_spent() {
    use super::super::observe::error;
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    let at = kept(&mut cell);
    cell.fixture.world.faults.unlisted.insert(lost.active);
    let bound = stage_limit(&cell);
    assert!(bound < first.at + TICK_US + 3 * SETTLE_US);
    let bounds = cell.bounds.clone();
    let spent = bounds.clone().spent();
    (cell.bounds, cell.zone.bounds) = (spent.clone(), spent);
    let mut alarms = 0;
    while cell.now_us <= bound + TICK_US {
        let waited = turn(&mut cell);
        let expected = match waited.at >= bound {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Budget),
        };
        assert_eq!(verdict(&waited), Some(expected), "{}", waited.at);
        alarms += usize::from(expected == Verdict::Alarm(Reason::Fence));
        assert!(waited.detaches.is_empty(), "{}", waited.at);
        assert!(!flipped(&cell, &lost), "{}", waited.at);
        assert_eq!(receipt(&cell, 1).unwrap().attempt, 1);
        let kept_now = cell.zone.fence_kept(shard(1));
        assert_eq!(
            kept_now,
            (waited.at < bound).then_some(Some(at)),
            "{}",
            waited.at
        );
    }
    assert_eq!(alarms, 2);
    (cell.bounds, cell.zone.bounds) = (bounds.clone(), bounds);
    cell.fixture.world.faults.unlisted.remove(&lost.active);
    cell.fixture.world.volume(lost.active, error());
    let turns = turns_to_flip(&mut cell, &lost);
    assert!(turns.iter().all(|turn| turn.detaches.is_empty()));
    generation_once(&cell, &lost);
}

/// The step before the fence can return `Wait(Unhealthy)` or `Wait(Unlisted)` for the spare.
#[test]
fn a_wait_ahead_of_the_fence_alarms_fence_at_once_behind_its_detach_and_at_the_bound_behind_none() {
    for (sent, unread) in [(true, false), (true, true), (false, false), (false, true)] {
        let case = (sent, unread);
        let Fenced {
            mut cell,
            lost,
            spare,
            bound: instances,
        } = fenced_zone();
        let world = &mut cell.fixture.world;
        world.faults.detach.extend([DetachFault::Lingers; 8]);
        if !sent {
            let uncalled = cell.bounds.clone().uncalled();
            (cell.bounds, cell.zone.bounds) = (uncalled.clone(), uncalled);
        }
        let first = turn(&mut cell);
        let detached = if sent { instances.len() } else { 0 };
        assert_eq!(first.detaches.len(), detached, "{case:?}");
        assert_eq!(receipt(&cell, 1).unwrap().fence.is_some(), sent, "{case:?}");
        let staged = cell
            .zone
            .stage_from(shard(1))
            .expect("the loss stage's start");
        let bound = match sent {
            true => first.at + TICK_US + 3 * SETTLE_US,
            false => {
                let from = cell.zone.fence_from(shard(1)).expect("the fence's start");
                assert!(staged < from, "{case:?} {staged} {from}");
                staged + 3 * SETTLE_US
            }
        };
        let world = &mut cell.fixture.world;
        let waits = match unread {
            false => {
                world.volume(spare, super::warning());
                Verdict::Wait(Reason::Unhealthy)
            }
            true => {
                world.faults.unlisted.insert(spare);
                Verdict::Wait(Reason::Unlisted)
            }
        };
        let mut alarms = 0;
        while cell.now_us <= bound + TICK_US {
            let waited = turn(&mut cell);
            let expected = match sent || waited.at >= bound {
                true => Verdict::Alarm(Reason::Fence),
                false => waits,
            };
            assert_eq!(verdict(&waited), Some(expected), "{case:?} {}", waited.at);
            alarms += usize::from(expected == Verdict::Alarm(Reason::Fence));
            assert!(waited.detaches.is_empty(), "{case:?} {}", waited.at);
            assert!(!flipped(&cell, &lost), "{case:?} {}", waited.at);
            assert_eq!(
                sorted(listed(&cell, lost.active)),
                sorted(instances.clone())
            );
        }
        match sent {
            true => assert!(alarms > 2, "{case:?} {alarms}"),
            false => assert_eq!(alarms, 2, "{case:?}"),
        }
    }
}

#[test]
fn the_bound_alarms_fence_repeats_one_detach_a_period_and_a_force_detach_flips_behind_two_listings()
{
    let Fenced {
        mut cell,
        lost,
        bound,
        ..
    } = fenced_zone();
    cell.fixture
        .world
        .faults
        .detach
        .extend([DetachFault::Lingers; 64]);
    let first = turn(&mut cell);
    assert_eq!(first.detaches.len(), bound.len());
    let limit = stage_limit(&cell);
    assert!(limit < first.at + TICK_US + 3 * SETTLE_US);
    let mut requests = vec![first.at];
    let forced = limit + SETTLE_US + SETTLE_US / 2;
    while cell.now_us < forced {
        let waited = turn(&mut cell);
        let expected = match waited.at >= limit {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Settling),
        };
        assert_eq!(verdict(&waited), Some(expected), "{}", waited.at);
        assert!(!flipped(&cell, &lost), "{}", waited.at);
        if !waited.detaches.is_empty() {
            assert_eq!(waited.detaches.len(), bound.len(), "{}", waited.at);
            requests.push(waited.at);
        }
    }
    let spacing: Vec<u64> = requests.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert!(spacing.iter().all(|&gap| gap == SETTLE_US), "{spacing:?}");
    assert_eq!(requests.len(), 5, "{requests:?}");
    for &instance in &bound {
        cell.fixture.world.detach(lost.active, instance);
    }
    let force = cell.now_us;
    let last = *requests.last().unwrap();
    let turns = turns_to_flip(&mut cell, &lost);
    let (flip, waits) = turns.split_last().unwrap();
    for waited in waits {
        assert_eq!(
            verdict(waited),
            Some(Verdict::Alarm(Reason::Fence)),
            "{}",
            waited.at
        );
    }
    assert!(
        flip.at >= force + TICK_US + SETTLE_US,
        "{} {force}",
        flip.at
    );
    assert!(
        flip.at >= last + 2 * TICK_US + 2 * SETTLE_US,
        "{} {last}",
        flip.at
    );
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn a_listing_that_fails_from_the_fence_s_first_tick_alarms_fence_at_the_bound_with_no_request_sent()
{
    let Fenced {
        mut cell,
        lost,
        bound,
        ..
    } = fenced_zone();
    cell.fixture.world.faults.unlisted.insert(lost.active);
    let limit = stage_limit(&cell);
    let own = cell.now_us + 3 * SETTLE_US;
    assert!(limit < own);
    let mut alarms = 0;
    while cell.now_us < limit + 2 * TICK_US {
        let waited = turn(&mut cell);
        let expected = match waited.at >= limit {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Unlisted),
        };
        assert_eq!(verdict(&waited), Some(expected), "{}", waited.at);
        alarms += usize::from(expected == Verdict::Alarm(Reason::Fence));
        assert!(waited.detaches.is_empty(), "{}", waited.at);
        assert!(!flipped(&cell, &lost), "{}", waited.at);
    }
    assert_eq!(alarms, 2);
    cell.fixture.world.faults.unlisted.clear();
    let sent = turn(&mut cell);
    assert_eq!(sent.detaches.len(), bound.len());
    assert_eq!(
        verdict(&sent),
        Some(Verdict::Alarm(Reason::Fence)),
        "the first request keeps the bound's start"
    );
    let turns = turns_to_flip(&mut cell, &lost);
    let (flip, waits) = turns.split_last().unwrap();
    for waited in waits {
        let expected = match waited.at >= own {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Settling),
        };
        assert_eq!(verdict(waited), Some(expected), "{}", waited.at);
        assert!(waited.detaches.is_empty(), "{}", waited.at);
    }
    assert!(
        flip.at >= sent.at + 2 * TICK_US + 2 * SETTLE_US,
        "{}",
        flip.at
    );
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn one_call_a_tick_sends_one_fence_detach_a_tick_and_waits_budget_for_the_other() {
    let Fenced {
        mut cell,
        lost,
        bound,
        ..
    } = fenced_zone();
    assert_eq!(bound.len(), 2, "the owner and the standby: {bound:?}");
    let single = cell.bounds.clone().with_calls(1);
    (cell.bounds, cell.zone.bounds) = (single.clone(), single);
    let first = turn(&mut cell);
    assert_eq!(first.detaches.len(), 1, "{:?}", first.detaches);
    assert_eq!(verdict(&first), Some(Verdict::Wait(Reason::Budget)));
    let replaced = first.step.and_then(|step| step.replaced);
    assert_eq!(replaced, Some(Replaced::Fenced(DetachReply::Accepted)));
    let second = turn(&mut cell);
    assert_eq!(second.detaches.len(), 1, "{:?}", second.detaches);
    assert_eq!(verdict(&second), Some(Verdict::Wait(Reason::Settling)));
    let sent = [first.detaches[0].1, second.detaches[0].1];
    assert_eq!(sorted(sent.to_vec()), sorted(bound));
    let turns = turns_to_flip(&mut cell, &lost);
    let (flip, waits) = turns.split_last().unwrap();
    assert!(waits.iter().all(|waited| waited.detaches.is_empty()));
    assert!(
        flip.at >= second.at + 2 * TICK_US + 2 * SETTLE_US,
        "{} {}",
        flip.at,
        second.at
    );
    generation_once(&cell, &lost);
    cell.clean();
}

fn versions(cell: &Cell, keys: &[Key]) -> Vec<usize> {
    let store = cell.store().0.borrow();
    keys.iter().map(|key| store.versions(key).len()).collect()
}

#[test]
fn flip_to_refuses_a_fence_of_another_volume_attempt_or_timing_and_a_moved_record() {
    use crate::failover::reconcile::{DisplacedListing, Displacement, Listing};
    let Fenced {
        cell, lost, spare, ..
    } = fenced_zone();
    let record = cell.shard(1);
    let target = Target::of(&record);
    let named = record.spare.unwrap();
    assert_eq!(named.0, spare);
    let keys = [
        Key::Shard(shard(1)),
        Key::Volume(spare),
        Key::Volume(lost.active),
        Key::Replacement(shard(1)),
    ];
    let gate = StandbyGate::qualified();
    let witness = peer(&cell)
        .displacement(&gate, shard(1), target, named, &[], &[])
        .unwrap();
    let timing = Settle {
        requested: 0,
        settle: SETTLE_US,
    };
    let [first, second] = witness.emptied([SETTLE_US, 2 * SETTLE_US]);
    let other = VolumeId::new("vol-0f").unwrap();
    let held = [instance(lost.owner.get()).as_str().to_owned()];
    let early = Listing {
        at: SETTLE_US + SETTLE_US / 2,
        instances: &[],
    };
    let listed = Listing {
        at: SETTLE_US,
        instances: &held,
    };
    let short = Listing {
        at: 2 * SETTLE_US - 1,
        instances: &[],
    };
    let later = crate::net::ownership::ShardGeneration::new(first.request.generation.get() + 1);
    let later = crate::failover::loss::Request {
        generation: later.unwrap(),
        ..first.request
    };
    let relisted = Listing {
        at: 2 * SETTLE_US,
        instances: &held,
    };
    let cases: [(&str, [DisplacedListing<'_>; 2], Settle); 12] = [
        (
            "a later listing with an attachment",
            [
                first,
                DisplacedListing {
                    listing: relisted,
                    ..second
                },
            ],
            timing,
        ),
        (
            "a later listing of another volume",
            [
                first,
                DisplacedListing {
                    volume: other,
                    ..second
                },
            ],
            timing,
        ),
        (
            "a later listing of another attempt",
            [
                first,
                DisplacedListing {
                    attempt: 2,
                    ..second
                },
            ],
            timing,
        ),
        (
            "another request",
            [
                DisplacedListing {
                    request: later,
                    ..first
                },
                second,
            ],
            timing,
        ),
        (
            "another request's second listing",
            [
                first,
                DisplacedListing {
                    request: later,
                    ..second
                },
            ],
            timing,
        ),
        (
            "listings one microsecond short of the settle time",
            [
                first,
                DisplacedListing {
                    listing: short,
                    ..second
                },
            ],
            timing,
        ),
        (
            "another volume",
            [
                DisplacedListing {
                    volume: other,
                    ..first
                },
                second,
            ],
            timing,
        ),
        (
            "another attempt",
            [
                DisplacedListing {
                    attempt: 2,
                    ..first
                },
                second,
            ],
            timing,
        ),
        (
            "an attachment listed",
            [
                DisplacedListing {
                    listing: listed,
                    ..first
                },
                second,
            ],
            timing,
        ),
        (
            "listings too close",
            [
                first,
                DisplacedListing {
                    listing: early,
                    ..second
                },
            ],
            timing,
        ),
        (
            "a listing too early",
            [first, second],
            Settle {
                requested: 1,
                ..timing
            },
        ),
        (
            "no settle time",
            [first, second],
            Settle {
                requested: 0,
                settle: 0,
            },
        ),
    ];
    let before = versions(&cell, &keys);
    for (case, listings, timing) in cases {
        let fence = Fence {
            witness: &witness,
            listings: &listings,
            timing,
        };
        let refused = peer(&cell).flip_to(&gate, fence);
        assert_eq!(refused, Err(ReconcileError::Conflict), "{case}");
        assert_eq!(versions(&cell, &keys), before, "{case}");
    }
    let third = DisplacedListing {
        listing: Listing {
            at: 3 * SETTLE_US,
            instances: &[],
        },
        ..second
    };
    let counts: [(&str, &[DisplacedListing<'_>]); 2] = [
        ("one listing", &[second]),
        ("three listings", &[first, second, third]),
    ];
    for (case, listings) in counts {
        let fence = Fence {
            witness: &witness,
            listings,
            timing,
        };
        let refused = peer(&cell).flip_to(&gate, fence);
        assert_eq!(refused, Err(ReconcileError::Conflict), "{case}");
        assert_eq!(versions(&cell, &keys), before, "{case}");
    }
    let request = (witness.request(), witness.attempt());
    let entries = witness.entries().to_vec();
    let place = (lost.active, named);
    let moved = Target {
        attempts: target.attempts + 1,
        ..target
    };
    let stale = Displacement::forged((shard(1), moved), request, place, entries.clone());
    let spared = (lost.active, (other, named.1));
    let respared = Displacement::forged((shard(1), target), request, spared, entries.clone());
    let elsewhere = (other, named);
    let displaced = Displacement::forged((shard(1), target), request, elsewhere, entries);
    for (case, forged, refusal) in [
        ("another target", &stale, ReconcileError::Stale),
        ("another spare", &respared, ReconcileError::Conflict),
        (
            "another active volume",
            &displaced,
            ReconcileError::Conflict,
        ),
    ] {
        let listings = forged.emptied([SETTLE_US, 2 * SETTLE_US]);
        let fence = Fence {
            witness: forged,
            listings: &listings,
            timing,
        };
        assert_eq!(peer(&cell).flip_to(&gate, fence), Err(refusal), "{case}");
        assert_eq!(versions(&cell, &keys), before, "{case}");
    }
    let witness = peer(&cell)
        .displacement(&gate, shard(1), target, named, &[], &[])
        .unwrap();
    let listings = witness.emptied([SETTLE_US, 2 * SETTLE_US]);
    let fence = Fence {
        witness: &witness,
        listings: &listings,
        timing,
    };
    assert!(matches!(
        peer(&cell).flip_to(&gate, fence),
        Ok(Flip::Flipped(_))
    ));
    assert_eq!(cell.shard(1).active, spare);
}

#[test]
fn flip_to_refuses_a_witness_whose_displaced_entries_moved_with_no_spare_record_write() {
    let Fenced {
        cell, lost, spare, ..
    } = fenced_zone();
    let record = cell.shard(1);
    let target = Target::of(&record);
    let named = record.spare.unwrap();
    let keys = [
        Key::Shard(shard(1)),
        Key::Volume(spare),
        Key::Volume(lost.active),
        Key::Replacement(shard(1)),
    ];
    let gate = StandbyGate::qualified();
    let witness = peer(&cell)
        .displacement(&gate, shard(1), target, named, &[], &[])
        .unwrap();
    let listings = witness.emptied([SETTLE_US, 2 * SETTLE_US]);
    plant_record(&cell, lost.active, |held| {
        let event = held
            .events
            .iter_mut()
            .find(|e| e.kind == EventKind::Attach)
            .unwrap();
        event.instance = Some(instance(9));
    });
    let planted = versions(&cell, &keys);
    let spared = record_of(&cell, spare);
    let fence = Fence {
        witness: &witness,
        listings: &listings,
        timing: Settle {
            requested: 0,
            settle: SETTLE_US,
        },
    };
    let refused = peer(&cell).flip_to(&gate, fence);
    assert_eq!(refused, Err(ReconcileError::Conflict));
    assert_eq!(versions(&cell, &keys), planted);
    assert_eq!(record_of(&cell, spare), spared);
    assert_eq!(cell.shard(1), record);
}

#[test]
fn the_fence_sends_no_detach_over_a_displaced_or_spare_record_that_names_another_shard() {
    for foreign in [Foreign::Displaced, Foreign::Spare] {
        let Fenced {
            mut cell,
            lost,
            spare,
            ..
        } = fenced_zone();
        let volume = match foreign {
            Foreign::Displaced => lost.active,
            Foreign::Spare => spare,
        };
        plant_record(&cell, volume, |held| held.shard = Some(shard(2)));
        let keys = [
            Key::Shard(shard(1)),
            Key::Volume(lost.active),
            Key::Volume(spare),
        ];
        let before = versions(&cell, &keys);
        let refusal = Verdict::Alarm(Reason::Step(ReconcileError::ForeignVolume));
        for _ in 0..4 {
            let refused = turn(&mut cell);
            assert_eq!(verdict(&refused), Some(refusal), "{foreign:?}");
            assert!(refused.detaches.is_empty(), "{foreign:?}");
            assert!(!flipped(&cell, &lost), "{foreign:?}");
            assert_eq!(versions(&cell, &keys), before, "{foreign:?}");
        }
        assert_eq!(cell.zone.fence_kept(shard(1)), None, "{foreign:?}");
    }
}

#[derive(Debug, Clone, Copy)]
enum Foreign {
    Displaced,
    Spare,
}

fn rebound(store: Shared, volume: VolumeId) -> Box<dyn FnOnce()> {
    Box::new(move || {
        plant_stored(&store, volume, |held| {
            let event = held.events.iter_mut().find(|e| e.kind == EventKind::Attach);
            event.unwrap().instance = Some(instance(9));
        });
    })
}

fn flip_tick() -> (Cell, Lost) {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let at = kept(&mut cell);
    while cell.now_us < at + SETTLE_US {
        let waited = turn(&mut cell);
        assert_eq!(verdict(&waited), Some(Verdict::Wait(Reason::Settling)));
    }
    (cell, lost)
}

pub(in crate::failover::zone_loop::tests) fn before_read(
    faults: &Faults,
    key: Key,
    skip: usize,
    then: Box<dyn FnOnce()>,
) {
    let again = faults.clone();
    let armed: Box<dyn FnOnce()> = match skip {
        0 => then,
        _ => Box::new(move || before_read(&again, key, skip - 1, then)),
    };
    faults.borrow_mut().before = Some((key, armed));
}

pub(in crate::failover::zone_loop::tests) fn reads_of(
    faults: &Faults,
    store: Shared,
    key: Key,
    count: Rc<std::cell::Cell<usize>>,
) {
    let again = faults.clone();
    let counted = Box::new(move || {
        let unflipped = store.0.borrow().flips.is_empty();
        count.set(count.get() + usize::from(unflipped));
        reads_of(&again, store, key, count);
    });
    faults.borrow_mut().before = Some((key, counted));
}

/// A binding the displaced record gains behind the witness's read refuses `flip_to` over that witness and two
/// clean listings `Conflict` at its check of the record's entries, with no write to the shard record, either
/// volume's record or the receipt.
#[test]
fn a_binding_the_displaced_record_gains_ahead_of_the_flip_s_own_read_writes_no_flip() {
    let (cell, lost) = flip_tick();
    let record = cell.shard(1);
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let keys = [
        Key::Shard(shard(1)),
        Key::Volume(lost.active),
        Key::Volume(named.0),
        Key::Replacement(shard(1)),
    ];
    let gate = StandbyGate::qualified();
    let mut flipper = peer(&cell);
    let witness = flipper.displacement(&gate, shard(1), target, named, &[], &[]);
    let witness = witness.unwrap();
    let listings = witness.emptied([SETTLE_US, 2 * SETTLE_US]);
    let timing = Settle {
        requested: 0,
        settle: SETTLE_US,
    };
    rebound(cell.store().clone(), lost.active)();
    let before = versions(&cell, &keys);
    let fence = Fence {
        witness: &witness,
        listings: &listings,
        timing,
    };
    assert_eq!(flipper.flip_to(&gate, fence), Err(ReconcileError::Conflict));
    assert_eq!(versions(&cell, &keys), before);
    assert!(cell.store().0.borrow().flips.is_empty());
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_binding_the_displaced_record_gains_between_the_two_listings_restarts_the_pair() {
    let (mut cell, lost) = flip_tick();
    let gained = rebound(cell.store().clone(), lost.active);
    gained();
    let refused = turn(&mut cell);
    assert!(!flipped(&cell, &lost));
    assert_ne!(
        refused.step.and_then(|step| step.replaced),
        Some(Replaced::Flipped)
    );
    assert!(cell.store().0.borrow().flips.is_empty());
    assert_eq!(cell.zone.fence_kept(shard(1)), Some(None));
    turn(&mut cell);
    assert!(!flipped(&cell, &lost));
    let dated = Some(Some(refused.at + TICK_US));
    assert_eq!(cell.zone.fence_kept(shard(1)), dated);
}

#[test]
fn a_relisting_another_step_reads_drops_the_first_listing_and_postpones_the_flip() {
    for unread in [None, Some(""), Some("i-0BAD")] {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let at = kept(&mut cell);
        let owner = instance(lost.owner.get());
        let mut fresh = std::collections::BTreeMap::new();
        let relisted = [unread.unwrap_or(owner.as_str()).to_owned()];
        let beside = cell.shard(2).active;
        cell.zone.saw(&mut fresh, beside, &relisted);
        assert_eq!(cell.zone.fence_kept(shard(1)), Some(Some(at)), "{unread:?}");
        cell.zone.saw(&mut fresh, lost.active, &relisted);
        assert_eq!(cell.zone.fence_kept(shard(1)), None, "{unread:?}");
        let seen = cell.now_us;
        assert!(seen > at, "{seen} {at}");
        let turns = turns_to_flip(&mut cell, &lost);
        let flip_at = turns.last().unwrap().at;
        assert!(flip_at >= seen + TICK_US + SETTLE_US, "{flip_at} {seen}");
        generation_once(&cell, &lost);
    }
}

#[test]
fn a_survey_row_that_shows_an_unbound_instance_beside_an_unreadable_entry_alarms_foreign() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let owner = instance(lost.owner.get()).as_str().to_owned();
    let world = &mut cell.fixture.world;
    let row = world
        .volumes
        .iter_mut()
        .find(|row| row.volume == lost.active);
    let row = row.unwrap();
    row.attachments = vec![
        owner.clone(),
        instance(9).as_str().to_owned(),
        String::new(),
    ];
    let scripted = std::iter::repeat_n(vec![owner], 8).collect();
    world.faults.listings.insert(lost.active, scripted);
    for _ in 0..4 {
        let alarmed = turn(&mut cell);
        assert_eq!(verdict(&alarmed), Some(Verdict::Alarm(Reason::Foreign)));
        assert!(alarmed.detaches.is_empty(), "{:?}", alarmed.detaches);
        assert!(!flipped(&cell, &lost));
    }
}

#[test]
fn the_settle_origin_counts_a_detach_of_an_instance_the_directory_binds() {
    use crate::failover::attachments::Peer;
    use crate::failover::zone_loop::reclaim::Sent;
    let Fenced { cell, lost, .. } = fenced_zone();
    let owner = instance(lost.owner.get());
    plant_record(&cell, lost.active, |held| {
        let bound = held.events.iter_mut().filter(|e| e.instance == Some(owner));
        bound.for_each(|event| event.instance = None);
    });
    let record = cell.shard(1);
    let peers = cell.fixture.directory().peers();
    let gate = StandbyGate::qualified();
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let mut peer = peer(&cell);
    let witness = peer.displacement(&gate, shard(1), target, named, &peers, &[]);
    let witness = witness.unwrap();
    assert!(witness.bound(owner.as_str()).is_some());
    let other = instance(9);
    let mut doubled = peers.clone();
    let host = peers
        .iter()
        .find(|held| held.instance == owner)
        .unwrap()
        .host;
    doubled.push(Peer {
        host,
        instance: other,
    });
    let ambiguous = peer.displacement(&gate, shard(1), target, named, &doubled, &[]);
    let ambiguous = ambiguous.unwrap();
    assert!(
        ambiguous.bound(owner.as_str()).is_none(),
        "two instances of one host"
    );
    assert!(
        ambiguous.bound(other.as_str()).is_none(),
        "two instances of one host"
    );
    doubled.rotate_right(1);
    let reversed = peer.displacement(&gate, shard(1), target, named, &doubled, &[]);
    let reversed = reversed.unwrap();
    assert!(reversed.bound(owner.as_str()).is_none(), "the other order");
    assert!(reversed.bound(other.as_str()).is_none(), "the other order");
    let mut repeated = peers.clone();
    repeated.push(Peer {
        host,
        instance: owner,
    });
    let same = peer.displacement(&gate, shard(1), target, named, &repeated, &[]);
    assert!(
        same.unwrap().bound(owner.as_str()).is_some(),
        "one instance twice"
    );
    let mut zone = cell.zone;
    let returned = cell.now_us + 7 * S;
    let sent = Sent {
        at_us: cell.now_us,
        returned_us: Some(returned),
        undated: false,
    };
    zone.detached.insert((lost.active, owner), sent);
    let requested = zone.fence_requested(&witness, 0);
    assert!(requested.is_some_and(|at| at >= returned), "{requested:?}");
    let unreturned = Sent {
        returned_us: None,
        undated: false,
        ..sent
    };
    zone.detached.insert((lost.active, owner), unreturned);
    let requested = zone.fence_requested(&witness, 0);
    assert_eq!(requested, None, "a request that has not returned");
}

#[test]
fn a_fence_gives_an_unsent_instance_its_call_ahead_of_a_repeat() {
    use crate::failover::zone_loop::reclaim::Sent;
    let Fenced {
        mut cell,
        lost,
        bound,
        ..
    } = fenced_zone();
    let [first, second] = sorted(bound)[..] else {
        panic!("two bound instances");
    };
    let now = cell.now_us + 4 * SETTLE_US;
    let sent = Sent {
        at_us: cell.now_us,
        returned_us: Some(cell.now_us + TICK_US),
        undated: false,
    };
    cell.zone.detached.insert((lost.active, first), sent);
    let mut due = vec![first, second, first];
    cell.zone.fence_turns(shard(1), lost.active, &mut due, now);
    assert_eq!(due, [second, first]);
    cell.zone
        .detached
        .insert((lost.active, second), Sent { at_us: now, ..sent });
    let mut due = vec![second, first];
    cell.zone
        .fence_turns(shard(1), lost.active, &mut due, now + SETTLE_US);
    assert_eq!(due, [first, second]);
    cell.zone.detached.clear();
    let both = turn(&mut cell);
    assert_eq!(both.detaches.len(), 2);
    let record = cell.shard(1);
    let gate = StandbyGate::qualified();
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let witness = peer(&cell)
        .displacement(&gate, shard(1), target, named, &[], &[])
        .unwrap();
    let again = cell.now_us + SETTLE_US;
    let repeat = Sent {
        at_us: again,
        returned_us: None,
        undated: false,
    };
    cell.zone.fence_sent(&witness, first, repeat);
    cell.zone.detached.clear();
    let mut due = vec![first, second];
    cell.zone
        .fence_turns(shard(1), lost.active, &mut due, again + 4 * SETTLE_US);
    assert_eq!(due, [second, first], "the fence keeps its own turns");
}

#[test]
fn a_relisting_the_writing_step_alone_reads_sends_its_detach_and_writes_no_flip() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let at = kept(&mut cell);
    while cell.now_us < at + SETTLE_US {
        turn(&mut cell);
    }
    let owner = instance(lost.owner.get());
    let relisted = vec![owner.as_str().to_owned()];
    let world = &mut cell.fixture.world;
    world.faults.listings.insert(lost.active, [relisted].into());
    let refused = turn(&mut cell);
    assert_eq!(refused.detaches, [(lost.active, owner)]);
    assert_eq!(verdict(&refused), Some(Verdict::Wait(Reason::Settling)));
    assert!(!flipped(&cell, &lost));
    assert_eq!(cell.zone.fence_kept(shard(1)), None);
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(flip_at >= refused.at + TICK_US + 2 * SETTLE_US, "{flip_at}");
    generation_once(&cell, &lost);
}

#[test]
fn a_survey_that_shows_a_bound_instance_drops_the_first_listing() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let at = kept(&mut cell);
    let owner = instance(lost.owner.get()).as_str().to_owned();
    let world = &mut cell.fixture.world;
    let row = world
        .volumes
        .iter_mut()
        .find(|row| row.volume == lost.active);
    row.unwrap().attachments = vec![owner];
    world
        .faults
        .listings
        .insert(lost.active, [Vec::new()].into());
    let sighted = turn(&mut cell);
    assert!(sighted.detaches.is_empty(), "{:?}", sighted.detaches);
    assert_eq!(cell.zone.fence_kept(shard(1)), None);
    assert!(!flipped(&cell, &lost));
    let world = &mut cell.fixture.world;
    let row = world
        .volumes
        .iter_mut()
        .find(|row| row.volume == lost.active);
    row.unwrap().attachments.clear();
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(flip_at > at + SETTLE_US, "{flip_at} {at}");
    generation_once(&cell, &lost);
}

#[test]
fn a_fence_detach_drops_reclaim_s_kept_listing_of_its_instance() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let owner = instance(lost.owner.get());
    let record = cell.shard(1);
    let gate = StandbyGate::qualified();
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let witness = peer(&cell)
        .displacement(&gate, shard(1), target, named, &[], &[])
        .unwrap();
    let seq = (witness.entries().iter())
        .find(|entry| entry.2 == Some(owner))
        .map(|entry| entry.1)
        .unwrap();
    let other = instance(9);
    cell.zone.keep_clean((lost.active, seq), shard(1), owner);
    cell.zone
        .keep_clean((lost.active, seq + 100), shard(1), other);
    let request = crate::failover::zone_loop::reclaim::Sent {
        at_us: cell.now_us,
        returned_us: None,
        undated: false,
    };
    cell.zone.fence_sent(&witness, owner, request);
    assert!(!cell.zone.clean.contains_key(&(shard(1), lost.active, seq)));
    assert!(
        cell.zone
            .clean
            .contains_key(&(shard(1), lost.active, seq + 100))
    );
    let sent = cell.zone.detached.get(&(lost.active, owner)).copied();
    assert!(sent.is_some_and(|sent| sent.returned_us.is_none()));
}

#[test]
fn a_directory_that_omits_the_shard_drops_its_fence() {
    let Fenced { mut cell, .. } = fenced_zone();
    kept(&mut cell);
    super::list_shard_1(&mut cell, false);
    cell.survey();
    assert!(!cell.zone.fences.contains_key(&shard(1)), "a survey alone");
    super::list_shard_1(&mut cell, true);
    let Fenced { mut cell, lost, .. } = fenced_zone();
    kept(&mut cell);
    super::list_shard_1(&mut cell, false);
    turn(&mut cell);
    assert_eq!(cell.zone.fence_kept(shard(1)), None);
    assert!(!cell.zone.fences.contains_key(&shard(1)));
    super::list_shard_1(&mut cell, true);
    let returned = cell.now_us;
    let turns = turns_to_flip(&mut cell, &lost);
    assert!(turns.len() > 1, "the returning shard keeps a new pair");
    let flip_at = turns.last().unwrap().at;
    assert!(
        flip_at >= returned + TICK_US + SETTLE_US,
        "{flip_at} {returned}"
    );
    generation_once(&cell, &lost);
}

#[test]
fn a_fence_dropped_while_its_shard_was_omitted_queues_the_retirement_of_a_peer_s_flip_at_the_return()
 {
    let Fenced {
        mut cell,
        lost,
        spare,
        ..
    } = fenced_zone();
    kept(&mut cell);
    super::list_shard_1(&mut cell, false);
    turn(&mut cell);
    assert!(!cell.zone.fences.contains_key(&shard(1)));
    let record = cell.shard(1);
    let (_, host) = record.spare.unwrap();
    super::peer_flip(&cell, Target::of(&record), (spare, host)).unwrap();
    assert!(flipped(&cell, &lost));
    turn(&mut cell);
    let state = record_of(&cell, lost.active).state;
    assert_eq!(state, VolumeState::Active, "the omitted shard");
    super::list_shard_1(&mut cell, true);
    for _ in 0..4 {
        turn(&mut cell);
    }
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    assert!(cell.zone.displaced.is_empty(), "the retirement settles");
}

#[test]
fn the_displaced_volume_s_retirement_is_owed_from_the_flip_s_write_on() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    kept(&mut cell);
    assert!(!flipped(&cell, &lost));
    let owed = |cell: &Cell| -> Vec<_> { cell.zone.displaced.keys().copied().collect() };
    assert_eq!(owed(&cell), [], "a fence that waits owes no retirement");
    super::list_shard_1(&mut cell, false);
    for _ in 0..3 {
        turn(&mut cell);
        assert_eq!(owed(&cell), [], "an omitted shard with no flip written");
    }
    super::list_shard_1(&mut cell, true);
    turns_to_flip(&mut cell, &lost);
    generation_once(&cell, &lost);
    assert_eq!(owed(&cell), [], "the retirement settled");
}

#[test]
fn a_fence_designates_only_on_a_tick_whose_survey_lists_the_displaced_volume_clean() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let survey = cell.survey();
    assert!(!listed(&cell, lost.active).is_empty());
    assert!(!cell.zone.designates(&survey), "a listed bound instance");
    cell.actuate(&survey);
    cell.after_actuate();
    let world = &mut cell.fixture.world;
    let row = world
        .volumes
        .iter_mut()
        .find(|row| row.volume == lost.active);
    row.unwrap().attachments.push(String::new());
    let unreadable = cell.survey();
    assert!(!cell.zone.designates(&unreadable), "an unreadable entry");
    cell.actuate(&unreadable);
    cell.after_actuate();
    let world = &mut cell.fixture.world;
    let row = world
        .volumes
        .iter_mut()
        .find(|row| row.volume == lost.active);
    row.unwrap().attachments.clear();
    let mut designated = false;
    for _ in 0..FLIP_TICKS {
        let survey = cell.survey();
        let designates = cell.zone.designates(&survey);
        cell.actuate(&survey);
        cell.after_actuate();
        if flipped(&cell, &lost) {
            designated = designates;
            break;
        }
    }
    assert!(designated, "the flip's own tick designates");
    generation_once(&cell, &lost);
}

#[test]
fn a_flip_on_kept_loss_evidence_designates_on_its_own_tick() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    cell.fixture.world.volume(lost.active, in_use());
    let mut designated = None;
    for _ in 0..FLIP_TICKS {
        let survey = cell.survey();
        let view = survey.observation().zone.as_ref().unwrap();
        let read = crate::failover::zone_loop::actuate::records(view, shard(1)).unwrap();
        let fresh = crate::failover::zone_loop::plan::complete_loss(&read.judgement, 1);
        assert!(!fresh, "the survey reads the loss");
        let designates = cell.zone.designates(&survey);
        cell.actuate(&survey);
        let behind = cell.zone.designates(&survey);
        cell.after_actuate();
        if flipped(&cell, &lost) {
            designated = Some((designates, behind));
            break;
        }
    }
    assert_eq!(
        designated,
        Some((true, true)),
        "ahead of the flip, behind it"
    );
    generation_once(&cell, &lost);
}

#[test]
fn a_binding_that_lands_after_the_flip_s_own_read_refuses_its_displaced_write() {
    let (mut cell, lost) = flip_tick();
    let spare = cell.shard(1).spare.unwrap().0;
    let gained = rebound(cell.store().clone(), lost.active);
    *cell.hook.borrow_mut() = Some((Key::Volume(spare), gained));
    let refused = turn(&mut cell);
    assert!(cell.hook.borrow().is_none(), "the hook ran");
    assert!(!flipped(&cell, &lost));
    assert_ne!(
        refused.step.and_then(|step| step.replaced),
        Some(Replaced::Flipped)
    );
    assert!(cell.store().0.borrow().flips.is_empty());
}

fn peer_standby(
    cell: &Cell,
    volume: VolumeId,
    host: crate::failover::records::Host,
) -> Box<dyn FnOnce() -> Result<(), ReconcileError>> {
    use super::super::actuate::reconciler_client;
    use crate::failover::reconcile::{Binding, Reconciler};
    let (store, bounds) = (cell.store().clone(), cell.bounds.clone());
    Box::new(move || {
        let binding = Binding {
            listing: Some(&[]),
            ..crate::failover::sim::binding(host)
        };
        let era = crate::failover::records::MIN_ERA;
        let gate = StandbyGate::qualified();
        let mut peer = Reconciler::new(reconciler_client(&store));
        let recorded = peer.record_standby(
            &gate,
            shard(1),
            volume,
            host,
            era,
            bounds.bounds(),
            &binding,
        );
        recorded.map(drop)
    })
}

fn unrecorded_host(cell: &Cell, volume: VolumeId) -> crate::failover::records::Host {
    let held = record_of(cell, volume);
    let mut hosts = (1..=4).map(crate::failover::sim::host);
    let free = hosts.find(|host| held.events.iter().all(|event| event.host != *host));
    free.expect("one of the zone's four hosts is outside the record")
}

#[test]
fn a_named_spare_closes_the_displaced_volume_to_an_attach_record_inside_the_flip() {
    let (open, lost) = lost_zone();
    assert_eq!(open.shard(1).spare, None);
    let host = unrecorded_host(&open, lost.active);
    let recorded = peer_standby(&open, lost.active, host)();
    assert_eq!(recorded, Ok(()), "a shard record with an empty spare slot");
    let (mut cell, lost) = flip_tick();
    let host = unrecorded_host(&cell, lost.active);
    let before = record_of(&cell, lost.active);
    let entries = before.events.len();
    let answer = Rc::new(std::cell::RefCell::new(None));
    let (peer, seen) = (peer_standby(&cell, lost.active, host), answer.clone());
    let record = Box::new(move || *seen.borrow_mut() = Some(peer()));
    *cell.after.borrow_mut() = Some((Key::Volume(lost.active), record));
    let flip = turn(&mut cell);
    assert!(cell.after.borrow().is_none(), "the hook ran");
    assert_eq!(*answer.borrow(), Some(Err(ReconcileError::Conflict)));
    assert_eq!(
        flip.step.and_then(|step| step.replaced),
        Some(Replaced::Flipped)
    );
    let now = record_of(&cell, lost.active);
    let detaches = |held: &VolumeRecord| {
        let detached = held
            .events
            .iter()
            .filter(|event| event.kind == EventKind::Detach);
        detached.count()
    };
    let marked = detaches(&now) - detaches(&before);
    assert_eq!(
        now.events.len(),
        entries + marked,
        "the flip's mark alone: {:?}",
        now.events
    );
    assert!(
        now.events.iter().all(|event| event.host != host),
        "{:?}",
        now.events
    );
    generation_once(&cell, &lost);
}

/// The attach requests the world received from position `from` of its log on, as volume and instance.
fn attach_requests(cell: &Cell, from: usize) -> Vec<(VolumeId, InstanceId)> {
    let events = cell.fixture.world.events();
    let attaches = events[from..].iter().filter_map(|event| match *event {
        Event::Attach(volume, instance) => Some((volume, instance)),
        _ => None,
    });
    attaches.collect()
}

/// The host the `Attach` step of shard `number` among `outcomes` attaches.
fn attach_host(outcomes: &[Outcome], number: u32) -> Option<crate::failover::records::Host> {
    use crate::failover::zone_loop::plan::Step;
    outcomes.iter().find_map(|outcome| match outcome.step {
        Step::Attach {
            shard: at, host, ..
        } if at == shard(number) => Some(host),
        _ => None,
    })
}

/// The receipt that stands beside the spare the shard record names in the SPARE-CLOSES-ATTACH case: none, one
/// that records the spare as created at the generation after the shard record's, or one that records it at the
/// shard record's own generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    None,
    Next,
    Current,
    Unread,
}

/// SPARE-CLOSES-ATTACH: a spare the shard record names closes the active volume to an attach request only while
/// the receipt that records it as created names the generation after the shard record's. The world's log counts
/// the requests each `Attach` step sent, by volume and instance: shard 1's step sends none under such a receipt
/// and waits `Moved`, and sends its one request with no receipt and under a receipt at the shard's own
/// generation; shard 2, which names no spare, sends its one request in each arm.
#[test]
fn a_spare_the_receipt_records_as_created_holds_an_attach_request_of_the_active_volume() {
    use super::super::actuate::reconciler_client;
    use super::super::turns::{sent, two_attaches_requesting};
    use crate::failover::loss::{Decision, Health, Receipt, Request, decide};
    use crate::failover::zone_loop::plan::Step;
    for pending in [
        Pending::None,
        Pending::Next,
        Pending::Current,
        Pending::Unread,
    ] {
        let (mut cell, _, standby) = two_attaches_requesting();
        let survey = cell.survey();
        let spare = super::own_spare_of(&cell);
        let record = cell.shard(1);
        if pending != Pending::None {
            let Decision::Provision(request) = decide(&record, (record.active, Health::Lost), 0)
            else {
                panic!("the loss of the shard provisions");
            };
            let generation = match pending {
                Pending::Current => record.generation,
                _ => request.generation,
            };
            let receipt = Receipt {
                request: Request {
                    generation,
                    ..request
                },
                layout: crate::failover::sim::layout(),
                attempt: 1,
                phase: Phase::Created(spare),
                held: false,
                released: true,
                fence: None,
                cause: crate::failover::loss::Cause::Loss,
                judged: None,
            };
            let key = Key::Replacement(shard(1));
            let stored = reconciler_client(cell.store()).create(key, receipt);
            assert!(stored.is_ok(), "{pending:?}");
        }
        if pending == Pending::Unread {
            cell.faults.borrow_mut().unread = Some(Key::Replacement(shard(1)));
        }
        let from = cell.fixture.world.events().len();
        let outcomes = cell.actuate(&survey);
        let attach = outcomes.iter().find(
            |outcome| matches!(outcome.step, Step::Attach { shard: at, .. } if at == shard(1)),
        );
        let verdict = attach.map(|outcome| outcome.verdict);
        assert_eq!(attach_host(&outcomes, 1), Some(standby), "{pending:?}");
        let own = (record.active, instance(standby.get()));
        let other = attach_host(&outcomes, 2).expect("shard 2 attaches");
        let other = (cell.shard(2).active, instance(other.get()));
        let (requests, waits) = match pending {
            Pending::Next => (vec![other], Some(Verdict::Wait(Reason::Moved))),
            Pending::Unread => (vec![other], Some(Verdict::Wait(Reason::Store))),
            Pending::None | Pending::Current => (vec![own, other], Some(Verdict::Advance)),
        };
        let mut sent_now = attach_requests(&cell, from);
        sent_now.sort_by_key(|&(volume, instance)| (volume.as_str().to_owned(), instance));
        let mut requests = requests;
        requests.sort_by_key(|&(volume, instance)| (volume.as_str().to_owned(), instance));
        assert_eq!(sent_now, requests, "{pending:?}: {outcomes:?}");
        assert_eq!(verdict, waits, "{pending:?}");
        let own_sent = usize::from(matches!(pending, Pending::None | Pending::Current));
        assert_eq!(sent(&outcomes, 1), own_sent, "{pending:?}");
        assert_eq!(sent(&outcomes, 2), 1, "{pending:?}: shard 2 names no spare");
    }
}

#[test]
fn a_survey_that_shows_an_unbound_instance_alarms_foreign_over_a_failed_listing() {
    for unreadable in [false, true] {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let world = &mut cell.fixture.world;
        let row = world
            .volumes
            .iter_mut()
            .find(|row| row.volume == lost.active);
        let row = row.unwrap();
        row.attachments.push(instance(9).as_str().to_owned());
        if unreadable {
            row.attachments.push(String::new());
        }
        world.faults.unlisted.insert(lost.active);
        for _ in 0..4 {
            let alarmed = turn(&mut cell);
            let foreign = Some(Verdict::Alarm(Reason::Foreign));
            assert_eq!(verdict(&alarmed), foreign, "{unreadable}");
            assert!(alarmed.detaches.is_empty(), "{unreadable}");
            assert!(!flipped(&cell, &lost), "{unreadable}");
        }
    }
}

fn peer_fenced_flip(store: Shared, gate: StandbyGate) -> Box<dyn FnOnce()> {
    use super::super::actuate::reconciler_client;
    use crate::failover::reconcile::Reconciler;
    Box::new(move || {
        let mut peer = Reconciler::new(reconciler_client(&store));
        let record: crate::failover::records::ShardRecord =
            super::super::actuate::stored(&store, Key::Shard(shard(1)));
        let (target, named) = (Target::of(&record), record.spare.unwrap());
        let witness = peer.displacement(&gate, shard(1), target, named, &[], &[]);
        let witness = witness.unwrap();
        let listings = witness.emptied([SETTLE_US, 2 * SETTLE_US]);
        let timing = Settle {
            requested: 0,
            settle: SETTLE_US,
        };
        let fence = Fence {
            witness: &witness,
            listings: &listings,
            timing,
        };
        assert!(matches!(peer.flip_to(&gate, fence), Ok(Flip::Flipped(_))));
    })
}

#[test]
fn a_flip_another_loop_commits_inside_the_writing_step_waits_moved_and_drops_the_fence() {
    let (mut cell, lost) = flip_tick();
    let key = Key::Shard(shard(1));
    let count = Rc::new(std::cell::Cell::new(0));
    reads_of(&cell.faults, cell.store().clone(), key, count.clone());
    let flip = turn(&mut cell);
    cell.faults.borrow_mut().before = None;
    assert_eq!(
        flip.step.and_then(|step| step.replaced),
        Some(Replaced::Flipped)
    );
    let reads = count.get();
    assert!(
        reads >= 3,
        "the witness, flip_to and the displaced write read the shard: {reads}"
    );
    let (mut cell, lost_again) = flip_tick();
    assert_eq!(lost_again.generation, lost.generation);
    let peer = peer_fenced_flip(cell.store().clone(), StandbyGate::qualified());
    // The displaced write makes the step's last shard read, so flip_to's shard read comes second-last.
    before_read(&cell.faults, key, reads - 2, peer);
    let past = turn(&mut cell);
    assert!(cell.faults.borrow().before.is_none(), "the hook ran");
    assert_eq!(verdict(&past), Some(Verdict::Wait(Reason::Moved)));
    assert_eq!(past.step.and_then(|step| step.replaced), None);
    assert_eq!(cell.store().0.borrow().flips, [lost.generation.get()]);
    assert!(!cell.zone.fences.contains_key(&shard(1)));
    assert!(record_of(&cell, lost.active).state < VolumeState::Retired);
    let owed = (shard(1), lost.active);
    assert!(cell.zone.displaced.contains_key(&owed), "owed at once");
    turn(&mut cell);
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    assert!(!cell.zone.displaced.contains_key(&owed), "settled");
}

/// A peer's flip that lands behind `flip_to`'s shard read, ahead of the step's first write of the flip, refuses
/// that write's version condition, a refusal behind which the step cannot tell its own writes from none. The step
/// keeps the retirement it queued, writes no flip of its own, and the next tick retires the displaced volume.
#[test]
fn a_peer_flip_behind_flip_to_s_shard_read_keeps_the_queued_retirement() {
    let (mut cell, lost) = flip_tick();
    let spare = cell.shard(1).spare.unwrap().0;
    let peer = peer_fenced_flip(cell.store().clone(), StandbyGate::qualified());
    *cell.hook.borrow_mut() = Some((Key::Volume(spare), peer));
    let refused = turn(&mut cell);
    assert!(cell.hook.borrow().is_none(), "the hook ran");
    assert_ne!(
        refused.step.and_then(|step| step.replaced),
        Some(Replaced::Flipped)
    );
    assert_eq!(cell.store().0.borrow().flips, [lost.generation.get()]);
    let owed = (shard(1), lost.active);
    assert!(cell.zone.displaced.contains_key(&owed), "owed at once");
    assert!(record_of(&cell, lost.active).state < VolumeState::Retired);
    turn(&mut cell);
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    assert!(!cell.zone.displaced.contains_key(&owed), "settled");
}

/// The count of the shard record's reads in a flipping tick ahead of the flip: the witness's read, then
/// `flip_to`'s, which is the last.
fn shard_reads_to_flip() -> usize {
    let (mut cell, lost) = flip_tick();
    let key = Key::Shard(shard(1));
    let count = Rc::new(std::cell::Cell::new(0));
    reads_of(&cell.faults, cell.store().clone(), key, count.clone());
    let flip = turn(&mut cell);
    cell.faults.borrow_mut().before = None;
    assert_eq!(
        flip.step.and_then(|step| step.replaced),
        Some(Replaced::Flipped)
    );
    assert!(flipped(&cell, &lost));
    let reads = count.get();
    assert!(
        reads >= 2,
        "the witness and flip_to read the shard: {reads}"
    );
    reads
}

/// A peer's flip that commits ahead of the witness's shard read leaves the step `Stale`, and the step queues the
/// displaced volume's retirement from that read alone: every later read of the shard record in the tick fails,
/// and the retirement stands at once and settles on the next tick.
#[test]
fn a_peer_flip_ahead_of_the_witness_s_read_owes_the_retirement_from_that_read_alone() {
    let reads = shard_reads_to_flip();
    let (mut cell, lost) = flip_tick();
    let key = Key::Shard(shard(1));
    let (store, faults) = (cell.store().clone(), cell.faults.clone());
    let peer = peer_fenced_flip(store, StandbyGate::qualified());
    let unread: Box<dyn FnOnce()> = Box::new(move || {
        peer();
        faults.borrow_mut().unread = Some(key);
    });
    before_read(&cell.faults, key, reads - 2, unread);
    let stale = turn(&mut cell);
    cell.faults.borrow_mut().unread = None;
    assert!(cell.faults.borrow().before.is_none(), "the hook ran");
    assert_eq!(verdict(&stale), Some(Verdict::Wait(Reason::Moved)));
    assert_eq!(stale.step.and_then(|step| step.replaced), None);
    assert_eq!(cell.store().0.borrow().flips, [lost.generation.get()]);
    let owed = (shard(1), lost.active);
    assert!(cell.zone.displaced.contains_key(&owed), "owed at once");
    assert!(record_of(&cell, lost.active).state < VolumeState::Retired);
    turn(&mut cell);
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    assert!(!cell.zone.displaced.contains_key(&owed));
}

/// A peer commits the flip of a shard whose fence this loop holds waiting, and stops behind its shard write with
/// the displaced volume still active. Between this loop's ticks, the next survey reads the new active volume in
/// the fence's place, drops the fence and queues the displaced volume's retirement, which that tick settles.
/// Inside a tick, behind its survey, the witness's own shard read queues it at once, and the next tick settles
/// it.
#[test]
fn a_peer_flip_behind_a_waiting_fence_owes_the_displaced_volume_s_retirement_at_either_timing() {
    for inside in [false, true] {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let waited = turn(&mut cell);
        let settling = Some(Verdict::Wait(Reason::Settling));
        assert_eq!(verdict(&waited), settling, "{inside}");
        assert!(cell.zone.fences.contains_key(&shard(1)), "{inside}");
        assert!(cell.zone.displaced.is_empty(), "{inside}: a waiting fence");
        let peer = peer_fenced_flip(cell.store().clone(), StandbyGate::qualified());
        let owed = (shard(1), lost.active);
        if inside {
            let survey = cell.survey();
            peer();
            let outcomes = cell.actuate(&survey);
            cell.after_actuate();
            let step = replace_of(&outcomes, 1).map(|step| step.verdict);
            assert_eq!(step, Some(Verdict::Wait(Reason::Moved)), "{inside}");
            assert!(cell.zone.displaced.contains_key(&owed), "{inside}");
            let state = record_of(&cell, lost.active).state;
            assert!(state < VolumeState::Retired, "{inside}");
        } else {
            peer();
        }
        assert_eq!(cell.store().0.borrow().flips, [lost.generation.get()]);
        turn(&mut cell);
        assert!(!cell.zone.fences.contains_key(&shard(1)), "{inside}");
        let state = record_of(&cell, lost.active).state;
        assert_eq!(state, VolumeState::Retired, "{inside}");
        assert!(!cell.zone.displaced.contains_key(&owed), "{inside}");
    }
}

/// Writes the shard record with its `attempts` raised, a change of its tenure at the same generation.
fn bumped(store: Shared) -> Box<dyn FnOnce()> {
    use crate::failover::records::ShardRecord;
    use crate::storage::store::{Outcome as Written, Store, Tracked, Write};
    Box::new(move || {
        let key = Key::Shard(shard(1));
        let mut writer = store.clone();
        let item = store.0.borrow().current(&key).cloned().unwrap();
        let mut record: ShardRecord = super::super::actuate::stored(&store, key);
        record.attempts += 1;
        let write = Write::Exact {
            expect: item.version,
            value: record.encoded(&key).unwrap(),
        };
        let written = writer.write(&key, &write);
        assert!(matches!(written, Written::Committed(_)), "{written:?}");
    })
}

/// A refusal of the flip that the step meets ahead of every write of the flip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ahead {
    /// A same-generation change of the shard's tenure: `flip_to` refuses `Stale`.
    Stale,
    /// A peer's flip: `flip_to` reads `Past`.
    Past,
    /// A receipt of another attempt: `flip_to`'s first receipt read refuses `Conflict`.
    Receipt,
    /// A binding the displaced record gains: `flip_over`'s entries check refuses `Conflict`.
    Binding,
}

/// Each refusal that the step meets ahead of every write of the flip, planted behind the fence's own listing of
/// the displaced volume (after the witness's reads and ahead of `flip_to`'s), returns the step's write to the
/// tick's budget, so a queued retirement of another shard's volume runs on the same tick of one write. A refusal
/// takes back the retirement of the shard's own active volume that its step queued, while a `Past` keeps it, and
/// through the ticks of a directory that then omits the shard a refused flip owes none.
#[test]
fn a_flip_refused_ahead_of_every_write_returns_its_write_and_takes_back_its_retirement() {
    use super::super::rejection::spent_writes;
    use super::super::unnamed_spare::queued_retirement;
    use super::super::world::ListingHook;
    for ahead in [Ahead::Stale, Ahead::Past, Ahead::Receipt, Ahead::Binding] {
        let (mut cell, lost) = flip_tick();
        let queued = queued_retirement(&mut cell, "vol-0d2");
        spent_writes(&mut cell, 1);
        let store = cell.store().clone();
        let plant: Box<dyn FnOnce()> = match ahead {
            Ahead::Stale => bumped(store),
            Ahead::Past => peer_fenced_flip(store, StandbyGate::qualified()),
            Ahead::Receipt => moved_receipt(store, |planted| planted.attempt += 1),
            Ahead::Binding => rebound(store, lost.active),
        };
        cell.fixture.world.faults.listed = Some(ListingHook(lost.active, plant));
        let refused = turn(&mut cell);
        assert!(
            cell.fixture.world.faults.listed.is_none(),
            "{ahead:?}: the hook ran"
        );
        assert_eq!(
            verdict(&refused),
            Some(Verdict::Wait(Reason::Moved)),
            "{ahead:?}"
        );
        let flips = cell.store().0.borrow().flips.clone();
        let peer = usize::from(ahead == Ahead::Past);
        assert_eq!(flips.len(), peer, "{ahead:?}: the step writes no flip");
        let state = record_of(&cell, queued).state;
        assert_eq!(
            state,
            VolumeState::Retired,
            "{ahead:?}: the queued retirement runs"
        );
        let owed = cell.zone.displaced.contains_key(&(shard(1), lost.active));
        assert_eq!(owed, ahead == Ahead::Past, "{ahead:?}");
        if ahead == Ahead::Stale {
            super::list_shard_1(&mut cell, false);
            for _ in 0..3 {
                let omitted = turn(&mut cell);
                assert!(cell.zone.displaced.is_empty(), "{}", omitted.at);
            }
            assert!(record_of(&cell, lost.active).state < VolumeState::Retired);
            assert_eq!(cell.shard(1).active, lost.active);
        }
    }
}

#[test]
fn an_observation_alone_or_a_listing_the_survey_rejects_drops_the_first_listing() {
    for (unread, rejected) in [None, Some(""), Some("i-0BAD")]
        .into_iter()
        .flat_map(|unread| [(unread, false), (unread, true)])
    {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        kept(&mut cell);
        let owner = instance(lost.owner.get());
        let shown = vec![unread.unwrap_or(owner.as_str()).to_owned()];
        let rows = &mut cell.fixture.world.volumes;
        let at = rows.iter().position(|row| row.volume == lost.active);
        let at = at.unwrap();
        if rejected {
            let mut second = rows[at].clone();
            second.attachments = shown;
            rows.push(second);
            let survey = cell.survey();
            let view = survey.observation().zone.as_ref();
            assert!(
                view.is_ok_and(|view| view.volumes.is_err()),
                "two forms of one volume"
            );
        } else {
            rows[at].attachments = shown;
            let directory = Ok(cell.fixture.directory());
            let observed = (cell.zone).observe(directory, &mut cell.fixture.world, cell.now_us);
            assert!(observed.zone.is_ok_and(|view| view.volumes.is_ok()));
        }
        let held = cell.zone.fence_kept(shard(1));
        assert_eq!(held, None, "{unread:?} {rejected}");
        let dropped = cell.now_us;
        let rows = &mut cell.fixture.world.volumes;
        match rejected {
            true => drop(rows.pop()),
            false => rows[at].attachments.clear(),
        }
        let first = kept(&mut cell);
        assert!(first >= dropped, "{first} {dropped}");
        let turns = turns_to_flip(&mut cell, &lost);
        let flip_at = turns.last().unwrap().at;
        assert!(flip_at >= first + SETTLE_US, "{flip_at} {first}");
        generation_once(&cell, &lost);
    }
}

type Change = fn(&mut crate::failover::loss::Receipt);

fn moved_receipt(store: Shared, change: Change) -> Box<dyn FnOnce()> {
    use crate::storage::store::{Outcome as Written, Store, Tracked, Write};
    Box::new(move || {
        let key = Key::Replacement(shard(1));
        let mut store = store.clone();
        let item = store.0.borrow().current(&key).cloned().unwrap();
        let mut planted: crate::failover::loss::Receipt =
            super::super::actuate::stored(&store, key);
        let attempt = (planted.request, planted.attempt, planted.phase);
        change(&mut planted);
        if (planted.request, planted.attempt, planted.phase) != attempt {
            planted.fence = None;
        }
        let write = Write::Exact {
            expect: item.version,
            value: planted.encoded(&key).unwrap(),
        };
        let written = store.write(&key, &write);
        assert!(matches!(written, Written::Committed(_)), "{written:?}");
    })
}

/// A standing fence stands on its witness's receipt as `flip_to` reads it: a receipt whose phase or created
/// volume changes at the witness's request and attempt drops the fence and its first listing at the next survey.
#[test]
fn a_receipt_whose_phase_or_created_volume_changes_under_a_standing_fence_drops_the_fence() {
    let changes: [(&str, Change); 2] = [
        ("an issued phase", |planted| planted.phase = Phase::Issued),
        ("another created volume", |planted| {
            planted.phase = Phase::Created(VolumeId::new("vol-a2").unwrap())
        }),
    ];
    for (case, change) in changes {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        assert_eq!(cell.shard(2).active, VolumeId::new("vol-a2").unwrap());
        kept(&mut cell);
        assert!(cell.zone.fences.contains_key(&shard(1)), "{case}");
        let held = receipt(&cell, 1).unwrap();
        moved_receipt(cell.store().clone(), change)();
        let moved = receipt(&cell, 1).unwrap();
        assert_eq!((moved.request, moved.attempt), (held.request, held.attempt));
        let changed = turn(&mut cell);
        assert!(!cell.zone.fences.contains_key(&shard(1)), "{case}");
        assert_eq!(cell.zone.fence_kept(shard(1)), None, "{case}");
        assert!(changed.detaches.is_empty(), "{case}");
        assert!(!flipped(&cell, &lost), "{case}");
    }
}

#[test]
fn a_binding_the_displaced_record_gains_during_the_fence_keeps_the_bound_s_start() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let world = &mut cell.fixture.world;
    world.faults.detach.extend([DetachFault::Lingers; 64]);
    let first = turn(&mut cell);
    let limit = stage_limit(&cell);
    assert!(limit < first.at + TICK_US + 3 * SETTLE_US);
    let mut gained = false;
    while cell.now_us < limit + 2 * TICK_US {
        if !gained && cell.now_us >= first.at + SETTLE_US {
            plant_record(&cell, lost.active, |held| {
                let attach = held.events.iter().find(|e| e.kind == EventKind::Attach);
                let mut event = *attach.unwrap();
                event.seq = held.next;
                held.next += 1;
                event.host = crate::failover::sim::host(9);
                event.instance = Some(instance(9));
                held.events.push(event);
            });
            gained = true;
        }
        let waited = turn(&mut cell);
        let expected = match waited.at >= limit {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Settling),
        };
        assert_eq!(verdict(&waited), Some(expected), "{}", waited.at);
        assert!(!flipped(&cell, &lost), "{}", waited.at);
    }
    assert!(gained);
}

/// The receipt changes the flip's two receipt checks read: another attempt, another request, an open or issued
/// phase, and another created volume, each at the witness's request and attempt unless it changes them.
fn receipt_changes() -> [(&'static str, Change); 5] {
    [
        ("another attempt", |planted| planted.attempt += 1),
        ("another request", |planted| {
            let next = planted.request.generation.get() + 1;
            planted.request.generation = crate::net::ownership::ShardGeneration::new(next).unwrap();
        }),
        ("an open phase", |planted| planted.phase = Phase::Open),
        ("an issued phase", |planted| planted.phase = Phase::Issued),
        ("another created volume", |planted| {
            planted.phase = Phase::Created(VolumeId::new("vol-0f").unwrap())
        }),
    ]
}

/// `flip_to`'s first receipt check: over a witness and two clean listings it takes, a stored receipt changed after
/// the witness's read refuses the flip `Conflict` with no write to the shard record, either volume's record or the
/// receipt.
#[test]
fn flip_to_refuses_a_receipt_changed_behind_its_witness_with_no_write() {
    for (case, change) in receipt_changes() {
        let (cell, lost) = flip_tick();
        let record = cell.shard(1);
        let (target, named) = (Target::of(&record), record.spare.unwrap());
        let keys = [
            Key::Shard(shard(1)),
            Key::Volume(lost.active),
            Key::Volume(named.0),
            Key::Replacement(shard(1)),
        ];
        let gate = StandbyGate::qualified();
        let mut flipper = peer(&cell);
        let witness = flipper.displacement(&gate, shard(1), target, named, &[], &[]);
        let witness = witness.unwrap();
        let listings = witness.emptied([SETTLE_US, 2 * SETTLE_US]);
        let timing = Settle {
            requested: 0,
            settle: SETTLE_US,
        };
        moved_receipt(cell.store().clone(), change)();
        let before = versions(&cell, &keys);
        let fence = Fence {
            witness: &witness,
            listings: &listings,
            timing,
        };
        let refused = flipper.flip_to(&gate, fence);
        assert_eq!(refused, Err(ReconcileError::Conflict), "{case}");
        assert_eq!(versions(&cell, &keys), before, "{case}");
        assert!(cell.store().0.borrow().flips.is_empty(), "{case}");
    }
}

/// The flip's last receipt check: a receipt change that lands behind the displaced record's write, from that
/// write's own hook, refuses the flip after both volume records were rewritten and ahead of the shard write. The
/// step waits `Moved`, the shard record keeps its version and the shard does not flip.
#[test]
fn a_receipt_that_moves_to_another_attempt_inside_the_writing_step_writes_no_flip() {
    for (case, change) in receipt_changes() {
        let (mut cell, lost) = flip_tick();
        let spare = cell.shard(1).spare.unwrap().0;
        let volumes = [Key::Volume(lost.active), Key::Volume(spare)];
        let tenure = [Key::Shard(shard(1))];
        let (written, held) = (versions(&cell, &volumes), versions(&cell, &tenure));
        let planted = moved_receipt(cell.store().clone(), change);
        *cell.after.borrow_mut() = Some((Key::Volume(lost.active), planted));
        let refused = turn(&mut cell);
        assert!(cell.after.borrow().is_none(), "the hook ran: {case}");
        let rewritten: Vec<usize> = written.iter().map(|versions| versions + 1).collect();
        assert_eq!(
            versions(&cell, &volumes),
            rewritten,
            "both volume writes: {case}"
        );
        assert_eq!(versions(&cell, &tenure), held, "no shard write: {case}");
        assert!(!flipped(&cell, &lost), "{case}");
        assert!(cell.store().0.borrow().flips.is_empty(), "{case}");
        assert_eq!(
            verdict(&refused),
            Some(Verdict::Wait(Reason::Moved)),
            "{case}"
        );
    }
}

#[test]
fn a_named_spare_at_its_fence_keeps_a_call_beside_two_attach_steps_that_request_on_every_tick() {
    a_fence_s_two_detaches_each_find_a_call(false);
}

#[test]
fn a_named_spare_whose_fence_goes_on_over_kept_loss_evidence_keeps_a_call_beside_two_attach_steps()
{
    a_fence_s_two_detaches_each_find_a_call(true);
}

fn a_fence_s_two_detaches_each_find_a_call(recovers: bool) {
    use super::super::observe::error;
    use super::super::turns::two_attaches_requesting;
    let (mut cell, before, _) = two_attaches_requesting();
    let layout = crate::failover::sim::layout();
    super::open_with(&mut cell, &before, layout, true);
    cell.fixture.world.volume(before.active, error());
    let others = [1, 2].map(|number| cell.shard(number).active);
    let bound = listed(&cell, before.active);
    assert_eq!(bound.len(), 2, "the owner and the standby: {bound:?}");
    let owner = instance(before.owner.get());
    let mut fenced = Vec::new();
    for _ in 0..20 {
        let named = cell.shard(3).spare.is_some();
        let from = cell.fixture.world.events().len();
        let (_, outcomes) = cell.tick();
        let events = cell.fixture.world.events();
        let made = receipt(&cell, 3).and_then(|held| held.phase.volume());
        let requested = events[from..].iter().any(|event| match *event {
            Event::Attach(volume, to) => Some(volume) == made && to == owner,
            _ => false,
        });
        if let (true, Some(replacement)) = (requested, made) {
            cell.fixture.world.attach(replacement, owner);
        }
        let detached = |event: &Event| match *event {
            Event::Detach(volume, instance) if volume == before.active => Some(instance),
            _ => None,
        };
        let detaches: Vec<InstanceId> = events[from..].iter().filter_map(detached).collect();
        let step = replace_of(&outcomes, 3);
        let requests = attach_requests(&cell, from);
        let attaches = (requests.iter())
            .filter(|(volume, _)| others.contains(volume))
            .count();
        if named {
            fenced.push((step.map(|step| step.verdict), attaches, detaches));
        }
        if recovers && fenced.len() == 1 {
            cell.fixture.world.volume(before.active, in_use());
        }
        if fenced.len() == 2 {
            break;
        }
    }
    let [first, second] = &fenced[..] else {
        panic!("no two ticks at the fence within 20 ticks: {fenced:?}");
    };
    assert_eq!(first.0, Some(Verdict::Wait(Reason::Budget)), "{fenced:?}");
    assert_eq!(
        second.0,
        Some(Verdict::Wait(Reason::Settling)),
        "{fenced:?}"
    );
    assert_eq!(
        [first.1, second.1],
        [1, 1],
        "one attach step sends beside each fence detach: {fenced:?}"
    );
    assert_eq!(
        [first.2.len(), second.2.len()],
        [1, 1],
        "one fence detach on each tick: {fenced:?}"
    );
    let sent = [first.2[0], second.2[0]];
    assert_eq!(sorted(sent.to_vec()), sorted(bound));
    cell.clean();
}

/// A named spare whose record the survey reads naming no shard is refused by the flip's witness ahead of every
/// detach, call and write (FLIP-ENTRY), so its step keeps no call: both attach steps of the other shards send on
/// each of its ticks, as the world's log counts them, and the step raises `Step(ForeignVolume)` with no detach.
/// On ticks whose write and call budgets are spent, the step still runs and raises that alarm.
#[test]
fn a_named_spare_whose_record_names_no_shard_keeps_no_call_and_alarms_on_a_spent_tick() {
    use super::super::actuate::plant_record;
    use super::super::observe::error;
    use super::super::turns::two_attaches_requesting;
    let (mut cell, before, _) = two_attaches_requesting();
    let layout = crate::failover::sim::layout();
    super::open_with(&mut cell, &before, layout, true);
    cell.fixture.world.volume(before.active, error());
    let owner = instance(before.owner.get());
    for _ in 0..20 {
        if cell.shard(3).spare.is_some() {
            break;
        }
        let from = cell.fixture.world.events().len();
        cell.tick();
        let made = receipt(&cell, 3).and_then(|held| held.phase.volume());
        let events = cell.fixture.world.events();
        let requested = events[from..].iter().any(|event| match *event {
            Event::Attach(volume, to) => Some(volume) == made && to == owner,
            _ => false,
        });
        if let (true, Some(replacement)) = (requested, made) {
            cell.fixture.world.attach(replacement, owner);
        }
    }
    let (spare, _) = cell.shard(3).spare.expect("a spare named within 20 ticks");
    plant_record(&cell, spare, |held| held.shard = None);
    refuses_and_keeps_no_call(&mut cell);
}

#[test]
fn a_lost_volume_under_another_shard_s_name_keeps_no_call_and_alarms_on_a_spent_tick() {
    use super::super::observe::error;
    use super::super::turns::two_attaches_requesting;
    use crate::failover::zone_loop::plan::Step;
    for issued in [false, true] {
        let (mut cell, before, _) = two_attaches_requesting();
        cell.fixture.world.volume(before.active, error());
        plant_record(&cell, before.active, |held| held.shard = Some(shard(1)));
        if issued {
            let layout = crate::failover::sim::layout();
            super::issued_at(&mut cell, &before, layout, true);
        }
        cell.planned(|step| matches!(step, Step::Replace { .. }));
        refuses_and_keeps_no_call(&mut cell);
        let phase = receipt(&cell, 3).map(|held| held.phase);
        assert_eq!(phase, issued.then_some(Phase::Issued));
        assert_eq!(cell.fixture.world.provider.calls, 0);
    }
}

fn refuses_and_keeps_no_call(cell: &mut Cell) {
    let foreign = Some(Verdict::Alarm(Reason::Step(ReconcileError::ForeignVolume)));
    let others = [1, 2].map(|number| cell.shard(number).active);
    let bounds = cell.bounds.clone();
    for spent in [false, false, true, true] {
        if spent {
            let spent = bounds.clone().spent();
            (cell.bounds, cell.zone.bounds) = (spent.clone(), spent);
        }
        let from = cell.fixture.world.events().len();
        let (_, outcomes) = cell.tick();
        let step = replace_of(&outcomes, 3).map(|step| step.verdict);
        assert_eq!(step, foreign, "spent {spent}");
        let requests = attach_requests(cell, from);
        let to_others = requests
            .iter()
            .filter(|(volume, _)| others.contains(volume));
        let expected = match spent {
            true => 0,
            false => 2,
        };
        assert_eq!(to_others.count(), expected, "spent {spent}: {requests:?}");
        let events = cell.fixture.world.events();
        let detached = events[from..]
            .iter()
            .any(|event| matches!(event, Event::Detach(..)));
        assert!(!detached, "spent {spent}");
        assert!(cell.store().0.borrow().flips.is_empty(), "spent {spent}");
    }
}

#[test]
fn a_named_spare_whose_host_stands_under_a_move_leaves_both_calls_to_two_attach_steps() {
    use super::super::observe::error;
    use super::super::turns::two_attaches_requesting;
    use crate::failover::rollout::{Bounds, MoveId};
    let (mut cell, before, _) = two_attaches_requesting();
    let others = [1, 2].map(|number| cell.shard(number).active);
    let layout = crate::failover::sim::layout();
    super::open_with(&mut cell, &before, layout, true);
    cell.fixture.world.volume(before.active, error());
    let owner = instance(before.owner.get());
    for _ in 0..20 {
        if cell.shard(3).spare.is_some() {
            break;
        }
        let from = cell.fixture.world.events().len();
        cell.tick();
        let made = receipt(&cell, 3).and_then(|held| held.phase.volume());
        let events = cell.fixture.world.events();
        let requested = events[from..].iter().any(|event| match *event {
            Event::Attach(volume, to) => Some(volume) == made && to == owner,
            _ => false,
        });
        if let (true, Some(replacement)) = (requested, made) {
            cell.fixture.world.attach(replacement, owner);
        }
    }
    let (_, attacher) = cell.shard(3).spare.expect("a spare named within 20 ticks");
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let deadline = core::num::NonZeroU32::new(20_000_000).unwrap();
    assert_eq!(cell.zone.open_served(&gate, bounds, deadline, 100), Ok(()));
    let moved = vec![(attacher, MoveId::new([7; 16]))];
    let restored = cell
        .zone
        .rebuild_deploy(Vec::new(), moved, None, cell.now_us);
    assert_eq!(restored, Some(Ok(())));
    for tick in 0..3 {
        let from = cell.fixture.world.events().len();
        let (_, outcomes) = cell.tick();
        let step = replace_of(&outcomes, 3).map(|step| step.verdict);
        assert_eq!(step, Some(Verdict::Wait(Reason::Attacher)), "tick {tick}");
        let events = cell.fixture.world.events();
        let detached = events[from..]
            .iter()
            .any(|event| matches!(event, Event::Detach(..)));
        assert!(!detached, "tick {tick}: a detach request under the move");
        let requests = attach_requests(&cell, from);
        let to_others = (requests.iter()).filter(|(volume, _)| others.contains(volume));
        let volumes: BTreeSet<VolumeId> = to_others.clone().map(|(volume, _)| *volume).collect();
        assert_eq!(
            (to_others.count(), volumes.len()),
            (2, 2),
            "tick {tick}: each attach step sends beside the waiting step: {requests:?}"
        );
    }
}

#[test]
fn a_binding_behind_a_retried_flip_s_read_refuses_a_displaced_record_that_already_reads_active() {
    let (mut cell, lost) = flip_tick();
    let key = Key::Shard(shard(1));
    cell.faults.borrow_mut().unwritten.push(key);
    let failed = turn(&mut cell);
    cell.faults.borrow_mut().unwritten.clear();
    assert_eq!(verdict(&failed), Some(Verdict::Wait(Reason::Unknown)));
    assert!(!flipped(&cell, &lost));
    let held = record_of(&cell, lost.active);
    assert_eq!(
        (held.state, held.shard),
        (VolumeState::Active, Some(shard(1))),
        "the failed flip left the displaced record active and named"
    );
    let spare = cell.shard(1).spare.unwrap().0;
    let gained = rebound(cell.store().clone(), lost.active);
    *cell.hook.borrow_mut() = Some((Key::Volume(spare), gained));
    // The failed attempt's displaced write carried the flip's mark, so the retried flip's witness reads the marked
    // entries and its fence lists the volume again before the flip writes the spare's record.
    let mut refused = turn(&mut cell);
    for _ in 0..FLIP_TICKS {
        if cell.hook.borrow().is_none() {
            break;
        }
        assert!(!flipped(&cell, &lost));
        refused = turn(&mut cell);
    }
    assert!(cell.hook.borrow().is_none(), "the hook ran");
    assert!(!flipped(&cell, &lost));
    assert_ne!(
        refused.step.and_then(|step| step.replaced),
        Some(Replaced::Flipped)
    );
    assert!(cell.store().0.borrow().flips.is_empty());
}

fn stamping_turn(cell: &mut Cell, returned: impl Fn(&Cell) -> Option<u64>) {
    let at = cell.now_us;
    assert_eq!(returned(cell), None, "no return ahead of the survey");
    let survey = cell.survey();
    assert_eq!(
        returned(cell),
        Some(at),
        "the survey stamps its time as the return, ahead of the actuation"
    );
    cell.actuate(&survey);
    cell.after_actuate();
}

#[test]
fn the_first_listing_waits_a_settle_time_behind_an_attach_request_of_a_displaced_entry() {
    for behind in [TICK_US, 2 * TICK_US] {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let first = turn(&mut cell);
        assert!(!first.detaches.is_empty());
        while cell.now_us < first.at + SETTLE_US / 2 {
            turn(&mut cell);
        }
        // The case models a pending attach request by writing over a stored row, and no request is sent for it: it
        // sets the row's stored time, `last_us`, one tick before the clock, clears the row's return stamp and puts the
        // next survey `behind` that stored time, one tick in the first fixture and two in the second. That survey
        // stamps the return, and the settle counts from the return: a fence that counted a fixed number of ticks from
        // the stored time would settle early or late in one fixture.
        let requests = cell.zone.requests.iter_mut();
        let mut entries = requests.filter(|((volume, _), _)| *volume == lost.active);
        let (&entry, requested) = entries
            .next()
            .expect("the loop keeps an attach request of a displaced entry");
        let sent = cell.now_us - TICK_US;
        (requested.last_us, requested.returned_us) = (sent, None);
        cell.now_us = sent + behind;
        let returned = cell.now_us;
        stamping_turn(&mut cell, |cell| cell.zone.requests[&entry].returned_us);
        // The settle time starts at this turn's survey, so the fence keeps no first listing behind the turn. A
        // listing that the fence keeps with no time is a kept listing, so the look compares the whole answer.
        assert_eq!(cell.zone.fence_kept(shard(1)), None, "the stamp: {behind}");
        let at = keeping(&mut cell);
        assert!(at >= returned + SETTLE_US, "{at} {returned} {behind}");
        assert!(
            at < returned + SETTLE_US + TICK_US,
            "{at} {returned} {behind}"
        );
        let turns = turns_to_flip(&mut cell, &lost);
        let flip_at = turns.last().unwrap().at;
        assert!(
            flip_at >= returned + TICK_US + 2 * SETTLE_US,
            "{flip_at} {returned} {behind}"
        );
        generation_once(&cell, &lost);
        cell.clean();
    }
}

#[test]
fn the_first_listing_waits_a_settle_time_behind_a_detach_whose_gone_entry_a_full_record_shed() {
    use crate::failover::records::{ERA, MAX_EVENTS};
    use crate::failover::sim::host;
    for behind in [TICK_US, 2 * TICK_US] {
        let (mut cell, lost) = lost_zone();
        let shed = 40;
        plant_record(&cell, lost.active, |held| {
            let fillers = MAX_EVENTS - held.events.len() - 1;
            for n in shed..=shed + fillers as u64 {
                let seq = held.push(EventKind::Attach, host(n), ERA).unwrap();
                let event = held.events.iter_mut().find(|event| event.seq == seq);
                let event = event.unwrap();
                (event.kind, event.instance) = (EventKind::Gone, Some(instance(n)));
            }
        });
        assert_eq!(record_of(&cell, lost.active).events.len(), MAX_EVENTS);
        let relisted = instance(shed);
        cell.fixture.world.attach(lost.active, relisted);
        let mut requested = None;
        while requested.is_none() {
            let sent = turn(&mut cell);
            assert_eq!(cell.shard(1).spare, None, "{}", sent.at);
            if sent.detaches == [(lost.active, relisted)] {
                requested = Some(sent.at);
            }
        }
        // The first survey behind the observed detach runs two ticks behind the request, and the loop stamps that
        // survey's time as the request's return.
        let first_return = requested.unwrap() + 2 * TICK_US;
        cell.now_us = first_return;
        for attached in listed(&cell, lost.active) {
            cell.fixture.world.detach(lost.active, attached);
        }
        let other = unrecorded_host(&cell, lost.active);
        assert_eq!(peer_standby(&cell, lost.active, other)(), Ok(()));
        let held = record_of(&cell, lost.active);
        assert!(held.latest(host(shed)).is_none(), "{:?}", held.events);
        assert_eq!(held.events.len(), MAX_EVENTS);
        let stamp = |cell: &Cell| cell.zone.detached[&(lost.active, relisted)].returned_us;
        stamping_turn(&mut cell, stamp);
        // From this stamp on the case looks at the fence behind each turn it takes: until `keeping` finds the first
        // listing, the fence keeps none. A listing that the fence keeps with no time is a kept listing, so each look
        // compares the whole answer. No spare is named ahead of this turn, and a fence takes a named spare, so behind
        // this turn and behind the naming turn the look stands for a loop that makes a fence early and keeps a
        // listing in it. `named` takes a turn ahead of its look for the spare, so the case drives it only where the
        // stamping turn named none, and `made` is the clock behind the naming turn in either order.
        assert_eq!(cell.zone.fence_kept(shard(1)), None, "the first stamp");
        if cell.shard(1).spare.is_none() {
            named(&mut cell);
            assert_eq!(cell.zone.fence_kept(shard(1)), None, "the naming turn");
        }
        let made = cell.now_us;
        let from = cell.fixture.world.events().len();
        // Two turns establish the fence's floor: the first makes the fence, and the second's survey raises the fence's
        // origin to one tick behind itself.
        turn(&mut cell);
        assert_eq!(cell.zone.fence_kept(shard(1)), None, "the fence's making");
        turn(&mut cell);
        assert_eq!(cell.zone.fence_kept(shard(1)), None, "the origin's raise");
        let floor = cell.zone.fence_origin(shard(1)).expect("the fence stands");
        assert_eq!(floor, made + 2 * TICK_US, "the fence's floor");
        // Further turns run through the last survey under a settle time behind the detach's return, one microsecond
        // short of it: the return stands ahead of the fence's floor, and the floor ahead of that survey. The loop
        // drops a detach by its age since its return, so it still holds this one, and the fence's origin rests at the
        // floor, behind the last turn of the loop and behind the turn one microsecond short.
        let mut past = floor;
        while cell.now_us < first_return + SETTLE_US {
            past = turn(&mut cell).at;
            assert_eq!(cell.zone.fence_kept(shard(1)), None, "the turn at {past}");
        }
        assert!(past > floor, "{past} {floor}");
        assert_eq!(cell.zone.fence_origin(shard(1)), Some(floor), "past {past}");
        cell.now_us = first_return + SETTLE_US - 1;
        turn(&mut cell);
        assert_eq!(cell.zone.fence_kept(shard(1)), None, "a microsecond short");
        assert_eq!(cell.zone.fence_origin(shard(1)), Some(floor));
        // The record no longer binds the detached instance, and the loop still holds its detach, under the return that
        // the first survey behind it stamped. The case then writes over that stored row, and no request is sent for
        // it: the row's stored time, `at_us`, moves past the floor, to one tick before the clock, its return stamp is
        // cleared, and the next survey stands `behind` that stored time, one tick in the first fixture and two in the
        // second. That survey stamps the return, so that return alone decides the origin and the first listing waits a
        // settle time behind it: a fence that counted a fixed number of ticks from the stored time would settle early
        // or late in one fixture.
        let stored = cell.zone.detached.get_mut(&(lost.active, relisted));
        let stored = stored.expect("the loop holds the detach of the shed entry");
        assert_eq!(
            stored.returned_us,
            Some(first_return),
            "the detach's return"
        );
        let sent = cell.now_us - TICK_US;
        assert!(sent > floor, "{sent} {floor}");
        (stored.at_us, stored.returned_us) = (sent, None);
        cell.now_us = sent + behind;
        let returned = cell.now_us;
        assert!(returned > floor, "{returned} {floor}");
        stamping_turn(&mut cell, stamp);
        assert_eq!(cell.zone.fence_kept(shard(1)), None, "the stamp: {behind}");
        let at = keeping(&mut cell);
        assert!(at >= returned + SETTLE_US, "{at} {returned} {behind}");
        assert!(
            at < returned + SETTLE_US + TICK_US,
            "{at} {returned} {behind}"
        );
        assert_eq!(cell.zone.fence_origin(shard(1)), Some(returned), "{behind}");
        let turns = turns_to_flip(&mut cell, &lost);
        let flip_at = turns.last().unwrap().at;
        assert!(
            flip_at >= returned + TICK_US + 2 * SETTLE_US,
            "{flip_at} {returned} {behind}"
        );
        let events = cell.fixture.world.events();
        let detached = |event: &Event| matches!(event, Event::Detach(..));
        assert!(
            !events[from..].iter().any(detached),
            "the fence sent a detach"
        );
        assert!(flipped(&cell, &lost));
    }
}

#[test]
fn displacement_refuses_another_target_or_spare_an_unmade_or_held_receipt_and_a_retired_volume() {
    use crate::failover::records::{Host, Reach, ShardRecord};
    use crate::host::duties::tests::rewrite;
    type Planted = fn(&Cell, &Lost);
    let later = |planted: &mut crate::failover::loss::Receipt| {
        let next = planted.request.generation.get() + 1;
        planted.request.generation = crate::net::ownership::ShardGeneration::new(next).unwrap();
    };
    let receipts: [(&str, Change, ReconcileError); 5] = [
        (
            "a held receipt",
            |planted| planted.held = true,
            ReconcileError::Held,
        ),
        (
            "an open receipt",
            |planted| planted.phase = Phase::Open,
            ReconcileError::Conflict,
        ),
        (
            "an issued receipt",
            |planted| planted.phase = Phase::Issued,
            ReconcileError::Conflict,
        ),
        (
            "another created volume",
            |planted| planted.phase = Phase::Created(VolumeId::new("vol-0f").unwrap()),
            ReconcileError::Conflict,
        ),
        ("a later generation", later, ReconcileError::Conflict),
    ];
    let records: [(&str, Planted, ReconcileError); 2] = [
        (
            "a retired displaced volume",
            |cell, lost| plant_record(cell, lost.active, |held| held.state = VolumeState::Retired),
            ReconcileError::Conflict,
        ),
        (
            "a spare that held a tenure",
            |cell, _| {
                let spare = cell.shard(1).spare.unwrap().0;
                plant_record(cell, spare, |held| held.state = VolumeState::Active);
            },
            ReconcileError::Conflict,
        ),
    ];
    let gate = StandbyGate::qualified();
    let asked = |cell: &Cell, target: Target, spare: (VolumeId, Host)| {
        let keys = [
            Key::Shard(shard(1)),
            Key::Volume(cell.shard(1).active),
            Key::Volume(cell.shard(1).spare.unwrap().0),
            Key::Replacement(shard(1)),
        ];
        let before = versions(cell, &keys);
        let witness = peer(cell).displacement(&gate, shard(1), target, spare, &[], &[]);
        assert_eq!(
            versions(cell, &keys),
            before,
            "the witness read writes nothing"
        );
        witness
    };
    for (case, change, refusal) in receipts {
        let Fenced { cell, .. } = fenced_zone();
        let record = cell.shard(1);
        moved_receipt(cell.store().clone(), change)();
        let refused = asked(&cell, Target::of(&record), record.spare.unwrap());
        assert_eq!(refused, Err(refusal), "{case}");
    }
    for (case, plant, refusal) in records {
        let Fenced { cell, lost, .. } = fenced_zone();
        let record = cell.shard(1);
        plant(&cell, &lost);
        let refused = asked(&cell, Target::of(&record), record.spare.unwrap());
        assert_eq!(refused, Err(refusal), "{case}");
    }
    for reach in [Reach::Instance, Reach::Attached] {
        let Fenced { cell, .. } = fenced_zone();
        let record = cell.shard(1);
        let single = |record| ShardRecord {
            reach,
            standby: None,
            spare: None,
            ..record
        };
        rewrite::<ShardRecord>(cell.store(), Key::Shard(shard(1)), single);
        let gate = StandbyGate::qualified();
        let (target, named) = (Target::of(&record), record.spare.unwrap());
        let refused = peer(&cell).displacement(&gate, shard(1), target, named, &[], &[]);
        assert_eq!(refused, Err(ReconcileError::SingleReach), "{reach:?}");
    }
    let Fenced { cell, .. } = fenced_zone();
    let record = cell.shard(1);
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let respare = |record| ShardRecord {
        spare: Some((VolumeId::new("vol-0f").unwrap(), named.1)),
        ..record
    };
    rewrite::<ShardRecord>(cell.store(), Key::Shard(shard(1)), respare);
    let gate = StandbyGate::qualified();
    let renamed = peer(&cell).displacement(&gate, shard(1), target, named, &[], &[]);
    assert_eq!(
        renamed,
        Err(ReconcileError::Conflict),
        "a shard record that names another spare"
    );
    let Fenced {
        cell, lost, spare, ..
    } = fenced_zone();
    let record = cell.shard(1);
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let moved = Target {
        attempts: target.attempts + 1,
        ..target
    };
    assert_eq!(asked(&cell, moved, named), Err(ReconcileError::Stale));
    let other = VolumeId::new("vol-0f").unwrap();
    let respared = asked(&cell, target, (other, named.1));
    assert_eq!(respared, Err(ReconcileError::Conflict), "another spare");
    let elsewhere = asked(&cell, target, (named.0, lost.standby.unwrap()));
    assert_eq!(elsewhere, Err(ReconcileError::Conflict), "another host");
    let witness = asked(&cell, target, named).unwrap();
    let held = receipt(&cell, 1).unwrap();
    assert_eq!((witness.shard(), witness.target()), (shard(1), target));
    assert_eq!(
        (witness.request(), witness.attempt()),
        (held.request, held.attempt)
    );
    assert_eq!(
        (witness.volume(), witness.spare()),
        (lost.active, (spare, named.1))
    );
    let events = record_of(&cell, lost.active).events;
    let entries: Vec<_> = (events.iter())
        .map(|event| (event.host, event.seq, event.instance))
        .collect();
    assert_eq!(witness.entries(), entries);
    assert!(entries.len() >= 2, "the owner's and the standby's entries");
}

#[test]
fn an_unbound_attach_or_ended_entry_binds_the_instance_the_directory_lists_for_its_host() {
    let Fenced { cell, lost, .. } = fenced_zone();
    let (owner, standby) = (lost.owner, lost.standby.unwrap());
    let hosts = (1..=4).map(crate::failover::sim::host);
    let mut others = hosts.filter(|host| *host != owner && *host != standby);
    let gone = others.next().unwrap();
    plant_record(&cell, lost.active, |held| {
        for event in &mut held.events {
            event.instance = None;
            if event.host == standby {
                event.kind = EventKind::Ended;
            }
        }
        let mut left = held.events[0];
        (left.seq, left.host, left.kind) = (held.next, gone, EventKind::Gone);
        held.next += 1;
        held.events.push(left);
    });
    let peers = cell.fixture.directory().peers();
    assert!(peers.iter().any(|peer| peer.host == gone), "{peers:?}");
    let record = cell.shard(1);
    let gate = StandbyGate::qualified();
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let witness = peer(&cell).displacement(&gate, shard(1), target, named, &peers, &[]);
    let witness = witness.unwrap();
    for (host, kind) in [(owner, "attach"), (standby, "ended")] {
        let listed = instance(host.get());
        let bound = witness.bound(listed.as_str());
        assert!(bound.is_some(), "the {kind} entry's host");
        let bound = bound.unwrap();
        assert_eq!((bound.volume(), bound.instance()), (lost.active, listed));
    }
    let unbound = witness.bound(instance(gone.get()).as_str());
    assert!(unbound.is_none(), "a gone entry that binds no instance");
    let unlisted = peer(&cell).displacement(&gate, shard(1), target, named, &[], &[]);
    let unlisted = unlisted.unwrap();
    for host in [owner, standby] {
        let listed = instance(host.get());
        assert!(unlisted.bound(listed.as_str()).is_none(), "{host:?}");
    }
}

#[test]
fn the_zone_double_names_a_fence_detach_of_an_unbound_instance_or_outside_a_fence() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let owner = instance(lost.owner.get());
    let world = &mut cell.fixture.world;
    world.check_fenced(lost.active, owner);
    assert!(world.breaks.is_empty(), "{:?}", world.breaks);
    world.check_fenced(lost.active, instance(9));
    assert_eq!(world.breaks.len(), 1, "an instance no entry binds");
    let other = instance(lost.other.owner.get());
    world.check_fenced(lost.other.active, other);
    assert_eq!(world.breaks.len(), 2, "a volume no receipt displaces");
    let request = receipt(&cell, 1).unwrap().request;
    let latched = peer(&cell).latch(&StandbyGate::qualified(), request);
    assert!(latched.unwrap().value().held);
    let world = &mut cell.fixture.world;
    world.check_fenced(lost.active, owner);
    assert_eq!(world.breaks.len(), 3, "a held receipt");
    let named = "fence detach of";
    assert!(world.breaks.iter().all(|found| found.starts_with(named)));
}

/// A hold that latches behind the step's own receipt read and ahead of the witness's, planted before the
/// actuation's first read of the shard record, which is the witness's, stops the step at the witness with
/// `Wait(Held)`: no detach, no flip and no fence.
#[test]
fn a_hold_latched_ahead_of_the_witness_s_receipt_read_sends_no_detach() {
    use super::super::actuate::reconciler_client;
    use crate::failover::reconcile::Reconciler;
    use crate::failover::zone_loop::plan::Step;
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let request = receipt(&cell, 1).unwrap().request;
    let store = cell.store().clone();
    let latch: Box<dyn FnOnce()> = Box::new(move || {
        let mut peer = Reconciler::new(reconciler_client(&store));
        let latched = peer.latch(&StandbyGate::qualified(), request);
        assert!(latched.unwrap().value().held);
    });
    let survey = cell.survey();
    let steps = survey
        .plan()
        .steps
        .iter()
        .filter(|step| step.shard() == shard(1));
    assert!(
        steps
            .clone()
            .all(|step| matches!(step, Step::Replace { .. })),
        "{:?}",
        steps.collect::<Vec<_>>()
    );
    let from = cell.fixture.world.events().len();
    before_read(&cell.faults, Key::Shard(shard(1)), 0, latch);
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    assert!(cell.faults.borrow().before.is_none(), "the hook ran");
    let step = replace_of(&outcomes, 1).map(|step| step.verdict);
    assert_eq!(step, Some(Verdict::Wait(Reason::Held)));
    let events = cell.fixture.world.events();
    let detached = events[from..]
        .iter()
        .any(|event| matches!(event, Event::Detach(..)));
    assert!(!detached);
    assert!(!flipped(&cell, &lost));
    assert!(!cell.zone.fences.contains_key(&shard(1)));
    cell.clean();
}

/// One round of a survey at `at` and its actuation `late` after it: whether the actuation sent a detach.
fn late_round(cell: &mut Cell, at: u64, late: u64) -> bool {
    cell.now_us = at;
    let survey = cell.survey();
    cell.now_us += late;
    let from = cell.fixture.world.events().len();
    cell.actuate(&survey);
    let events = cell.fixture.world.events();
    let detached = events[from..]
        .iter()
        .any(|event| matches!(event, Event::Detach(..)));
    cell.after_actuate();
    detached
}

/// Each fence listing takes a survey's clock reading, whatever the time of the actuation behind it: the second
/// listing its own survey's, and the first the reading of the survey that follows it. A survey one microsecond
/// short of the first listing's boundary, whose actuation runs past it, keeps no listing, and the next survey's
/// step keeps it with no time; the survey behind that one gives it its own reading. A survey one microsecond short
/// of the settle time behind that reading, whose actuation runs past it, writes no flip, and the next survey flips.
#[test]
fn a_fence_listing_takes_its_survey_s_clock_reading_under_a_later_actuation() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let late = TICK_US / 2;
    let mut at = cell.now_us;
    assert!(late_round(&mut cell, at, late), "the fence's detaches");
    let origin = at + 2 * TICK_US;
    at += TICK_US;
    while at + TICK_US < origin + SETTLE_US {
        assert!(!late_round(&mut cell, at, late), "{at}");
        assert_eq!(cell.zone.fence_kept(shard(1)), None, "{at}");
        at += TICK_US;
    }
    let short = origin + SETTLE_US - 1;
    assert!(
        short >= at && short + late > origin + SETTLE_US,
        "{short} {at}"
    );
    late_round(&mut cell, short, late);
    assert_eq!(
        cell.zone.fence_kept(shard(1)),
        None,
        "one microsecond short"
    );
    at = short + TICK_US;
    late_round(&mut cell, at, late);
    let kept = cell.zone.fence_kept(shard(1));
    assert_eq!(kept, Some(None), "the first listing, with no time");
    at += TICK_US;
    late_round(&mut cell, at, late);
    let first = cell.zone.fence_kept(shard(1));
    assert_eq!(first, Some(Some(at)), "the survey behind the first listing");
    at += TICK_US;
    let boundary = first.flatten().unwrap() + SETTLE_US;
    while at + TICK_US < boundary {
        late_round(&mut cell, at, late);
        assert!(!flipped(&cell, &lost), "{at}");
        at += TICK_US;
    }
    let short = boundary - 1;
    assert!(short >= at && short + late > boundary, "{short} {at}");
    late_round(&mut cell, short, late);
    assert!(!flipped(&cell, &lost), "a survey one microsecond short");
    assert_eq!(cell.zone.fence_kept(shard(1)), first);
    late_round(&mut cell, short + TICK_US, late);
    assert!(flipped(&cell, &lost), "the next survey flips");
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn a_fence_whose_detach_the_call_budget_refuses_from_its_first_tick_alarms_fence_at_the_bound() {
    let Fenced {
        mut cell,
        lost,
        bound,
        ..
    } = fenced_zone();
    let bounds = cell.bounds.clone();
    let writes = bounds.config().writes_per_tick;
    let uncalled = bounds.clone().spent().with_writes(writes);
    (cell.bounds, cell.zone.bounds) = (uncalled.clone(), uncalled);
    let limit = stage_limit(&cell);
    let own = cell.now_us + 3 * SETTLE_US;
    assert!(limit < own);
    let mut alarms = 0;
    while cell.now_us < limit + 2 * TICK_US {
        let waited = turn(&mut cell);
        let expected = match waited.at >= limit {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Budget),
        };
        assert_eq!(verdict(&waited), Some(expected), "{}", waited.at);
        alarms += usize::from(expected == Verdict::Alarm(Reason::Fence));
        assert!(waited.detaches.is_empty(), "{}", waited.at);
        assert!(!flipped(&cell, &lost), "{}", waited.at);
    }
    assert_eq!(alarms, 2);
    (cell.bounds, cell.zone.bounds) = (bounds.clone(), bounds);
    let sent = turn(&mut cell);
    assert_eq!(sent.detaches.len(), bound.len());
    assert_eq!(verdict(&sent), Some(Verdict::Alarm(Reason::Fence)));
    let turns = turns_to_flip(&mut cell, &lost);
    let (flip, waits) = turns.split_last().unwrap();
    for waited in waits {
        let expected = match waited.at >= own {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Settling),
        };
        assert_eq!(verdict(waited), Some(expected), "{}", waited.at);
    }
    assert!(
        flip.at >= sent.at + 2 * TICK_US + 2 * SETTLE_US,
        "{}",
        flip.at
    );
    generation_once(&cell, &lost);
    cell.clean();
}

fn peer_barrier(cell: &Cell) {
    let record = cell.shard(1);
    let gate = StandbyGate::qualified();
    let mut other = peer(cell);
    let (target, spare) = (Target::of(&record), record.spare.unwrap());
    let witness = other.displacement(&gate, record.shard, target, spare, &[], &[]);
    other.bar(&gate, &witness.unwrap()).unwrap();
}

#[test]
fn a_fence_made_again_for_its_attempt_keeps_the_clock_it_started_with_and_ends_in_fence() {
    type Again = fn(&mut Cell, &Lost);
    let moved: Again = |cell, _| {
        let mut other = super::super::actuate::reconciler_client(cell.store());
        let key = Key::Shard(shard(1));
        let read = other.read::<crate::failover::records::ShardRecord>(key);
        let read = read.unwrap();
        other.replace(&read, *read.value()).unwrap();
    };
    let barred: Again = |cell, _| peer_barrier(cell);
    let relisted: Again = |cell, lost| {
        let owner = instance(lost.owner.get());
        cell.fixture.world.attach(lost.active, owner);
    };
    for (case, again) in [
        ("a moved version", moved),
        ("a peer's barrier", barred),
        ("a relisting", relisted),
    ] {
        for requests in [true, false] {
            let Fenced {
                mut cell,
                lost,
                bound,
                ..
            } = fenced_zone();
            if !requests {
                for &instance in &bound {
                    cell.fixture.world.detach(lost.active, instance);
                }
            }
            let first = turn(&mut cell);
            assert_eq!(first.detaches.is_empty(), !requests, "{case}");
            turn(&mut cell);
            let from = cell.zone.fence_from(shard(1)).expect("the fence's start");
            let start = if requests {
                first.at + TICK_US
            } else {
                first.at
            };
            assert_eq!(from, start, "{case} {requests}");
            let (staged, own) = (stage_limit(&cell), from + 3 * SETTLE_US);
            assert!(staged < own, "{case} {requests}");
            let (mut renewals, mut alarms) = (0, 0);
            while cell.now_us < own + SETTLE_US {
                if cell.zone.fence_kept(shard(1)).is_some() {
                    again(&mut cell, &lost);
                    renewals += 1;
                }
                let waited = turn(&mut cell);
                let quiet = verdict(&waited) == Some(Verdict::Wait(Reason::Settling));
                let fence = verdict(&waited) == Some(Verdict::Alarm(Reason::Fence));
                assert!(
                    quiet || fence,
                    "{case} {requests} {}: {:?}",
                    waited.at,
                    verdict(&waited)
                );
                assert!(!quiet || waited.at < own, "{case} {requests} {}", waited.at);
                assert!(
                    !fence || waited.at >= staged,
                    "{case} {requests} {}",
                    waited.at
                );
                assert_eq!(
                    cell.zone.fence_from(shard(1)),
                    Some(from),
                    "{case} {requests}"
                );
                assert!(!flipped(&cell, &lost), "{case} {requests} {}", waited.at);
                alarms += usize::from(waited.at >= own);
            }
            assert!(
                renewals >= 3 && alarms > 0,
                "{case} {requests}: {renewals} {alarms}"
            );
        }
    }
}

#[test]
fn a_fence_that_stands_across_a_hold_keeps_its_own_bound_ahead_of_the_stage_the_release_starts() {
    use crate::failover::reconcile::OperatorRelease;
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let world = &mut cell.fixture.world;
    world.faults.detach.extend([DetachFault::Lingers; 64]);
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    let limit = first.at + TICK_US + 3 * SETTLE_US;
    let request = receipt(&cell, 1).unwrap().request;
    let latched = peer(&cell).latch(&StandbyGate::qualified(), request);
    assert!(latched.unwrap().value().held);
    while cell.now_us < first.at + 2 * SETTLE_US {
        assert_eq!(verdict(&turn(&mut cell)), None);
    }
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
    assert!(released.unwrap().value().released);
    let mut alarms = 0;
    while cell.now_us < limit + 2 * TICK_US {
        let waited = turn(&mut cell);
        assert!(stage_limit(&cell) > limit + 2 * TICK_US);
        let expected = match waited.at >= limit {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Settling),
        };
        assert_eq!(verdict(&waited), Some(expected), "{} {limit}", waited.at);
        alarms += usize::from(waited.at >= limit);
        assert!(!flipped(&cell, &lost), "{}", waited.at);
    }
    assert_eq!(alarms, 2);
}

#[test]
fn a_foreign_sighting_ahead_of_any_request_starts_the_bound() {
    for unlisted in [false, true] {
        let Fenced {
            mut cell,
            lost,
            bound,
            ..
        } = fenced_zone();
        let foreign = instance(9);
        let world = &mut cell.fixture.world;
        world.attach(lost.active, foreign);
        world.faults.detach.extend([DetachFault::Lingers; 64]);
        if unlisted {
            world.faults.unlisted.insert(lost.active);
        }
        let reached = cell.now_us;
        let limit = stage_limit(&cell);
        assert!(limit < reached + 3 * SETTLE_US);
        while cell.now_us < reached + 2 * SETTLE_US {
            let alarmed = turn(&mut cell);
            let foreign = Some(Verdict::Alarm(Reason::Foreign));
            assert_eq!(verdict(&alarmed), foreign, "{unlisted}");
            assert!(alarmed.detaches.is_empty(), "{unlisted}");
        }
        let world = &mut cell.fixture.world;
        world.detach(lost.active, foreign);
        world.faults.unlisted.clear();
        let sent = turn(&mut cell);
        assert_eq!(sent.detaches.len(), bound.len(), "{unlisted}");
        assert_eq!(verdict(&sent), Some(Verdict::Wait(Reason::Settling)));
        let mut alarms = 0;
        while cell.now_us < limit + 2 * TICK_US {
            let waited = turn(&mut cell);
            let expected = match waited.at >= limit {
                true => Verdict::Alarm(Reason::Fence),
                false => Verdict::Wait(Reason::Settling),
            };
            assert_eq!(verdict(&waited), Some(expected), "{unlisted} {}", waited.at);
            alarms += usize::from(expected == Verdict::Alarm(Reason::Fence));
            assert!(!flipped(&cell, &lost), "{unlisted} {}", waited.at);
        }
        assert_eq!(alarms, 2, "{unlisted}");
    }
}

#[test]
fn a_sighting_another_step_of_the_tick_read_holds_the_fence_at_listed() {
    use crate::failover::zone_loop::actuate::Tick;
    use crate::failover::zone_loop::reclaim::Fenced as Read;
    use std::collections::{BTreeMap, BTreeSet};
    let Fenced { mut cell, lost, .. } = fenced_zone();
    kept(&mut cell);
    let survey = cell.survey();
    let view = survey.observation().zone.as_ref().unwrap();
    let peers = cell.fixture.directory().peers();
    let record = cell.shard(1);
    let gate = StandbyGate::qualified();
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let witness = peer(&cell).displacement(&gate, shard(1), target, named, &peers, &[]);
    let witness = witness.unwrap();
    let owner = instance(lost.owner.get()).as_str().to_owned();
    let (waiting, timed, picks) = (BTreeSet::new(), BTreeSet::new(), BTreeMap::new());
    let tick = |fresh: BTreeMap<VolumeId, Vec<Vec<String>>>| Tick {
        view,
        ordered: view.shards.iter().collect(),
        now_us: cell.now_us,
        surveyed_us: cell.now_us,
        started_us: 0,
        ended: BTreeSet::new(),
        fresh,
        named: BTreeSet::new(),
        settling: BTreeSet::new(),
        fenced: BTreeSet::new(),
        marks: BTreeSet::new(),
        silent: &waiting,
        taking: &waiting,
        failed: &timed,
        picks: &picks,
    };
    let mut clean = tick(BTreeMap::new());
    let waited = cell
        .zone
        .fence(&mut clean, &witness, false, &mut cell.fixture.world);
    let settling = Verdict::Wait(Reason::Settling);
    assert!(
        matches!(waited, Read::Stop(verdict) if verdict == settling),
        "{waited:?}"
    );
    let mut sighted = tick(BTreeMap::from([(lost.active, vec![vec![owner]])]));
    let listed = cell
        .zone
        .fence(&mut sighted, &witness, false, &mut cell.fixture.world);
    assert!(
        matches!(&listed, Read::Listed { due, overdue: false, idle: Reason::Settling } if due.is_empty()),
        "{listed:?}"
    );
}

#[test]
fn a_restarted_loop_alarms_fence_three_periods_and_a_tick_behind_its_own_first_survey() {
    let Fenced {
        mut cell,
        lost,
        bound,
        ..
    } = fenced_zone();
    let world = &mut cell.fixture.world;
    world.faults.detach.extend([DetachFault::Lingers; 64]);
    let first = turn(&mut cell);
    assert_eq!(first.detaches.len(), bound.len());
    let earlier = first.at + TICK_US + 3 * SETTLE_US;
    while cell.now_us < first.at + SETTLE_US / 2 {
        turn(&mut cell);
    }
    cell.restart();
    let restarted = cell.now_us;
    let mut again = turn(&mut cell);
    while again.detaches.is_empty() && cell.now_us < earlier {
        again = turn(&mut cell);
    }
    assert_eq!(
        again.detaches.len(),
        bound.len(),
        "the restarted loop's requests"
    );
    let limit = stage_limit(&cell);
    assert_eq!(limit, restarted + TICK_US + 3 * SETTLE_US);
    assert!(earlier < limit, "{earlier} {limit}");
    let mut alarms = 0;
    while cell.now_us < limit + 2 * TICK_US {
        let waited = turn(&mut cell);
        let expected = match waited.at >= limit {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Settling),
        };
        assert_eq!(verdict(&waited), Some(expected), "{}", waited.at);
        alarms += usize::from(expected == Verdict::Alarm(Reason::Fence));
        assert!(!flipped(&cell, &lost), "{}", waited.at);
    }
    assert_eq!(alarms, 2);
}

fn attaches_since(cell: &Cell, from: usize, volume: VolumeId) -> usize {
    let events = cell.fixture.world.events();
    let attaches = events[from..].iter().filter(|event| match **event {
        Event::Attach(sent, _) => sent == volume,
        _ => false,
    });
    attaches.count()
}

#[test]
fn a_hold_the_loop_latches_one_survey_behind_its_own_detach_alarms_fence_and_keeps_the_displaced_volume_unattached_until_its_release()
 {
    use super::warning;
    use crate::failover::reconcile::OperatorRelease;
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    assert!(listed(&cell, lost.active).is_empty());
    let other = lost.other.active;
    cell.fixture.world.volume(other, warning());
    let latched = turn(&mut cell);
    assert_eq!(verdict(&latched), Some(Verdict::Alarm(Reason::Fence)));
    assert!(latched.detaches.is_empty());
    cell.fixture.world.volume(other, in_use());
    let held = receipt(&cell, 1).unwrap();
    assert!(held.held && !held.released);
    assert_eq!(held.fence.map(|mark| mark.volume), Some(lost.active));
    let from = cell.fixture.world.events().len();
    let bound = TICK_US + 3 * SETTLE_US;
    while cell.now_us <= first.at + 3 * bound {
        let waited = turn(&mut cell);
        assert_eq!(verdict(&waited), None, "{}", waited.at);
        assert!(waited.detaches.is_empty(), "{}", waited.at);
        assert!(!flipped(&cell, &lost), "{}", waited.at);
        assert!(listed(&cell, lost.active).is_empty(), "{}", waited.at);
    }
    assert_eq!(attaches_since(&cell, from, lost.active), 0);
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), held.request);
    assert!(released.unwrap().value().released);
    turns_to_flip(&mut cell, &lost);
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn a_spare_that_lists_warning_behind_the_fence_s_detach_alarms_fence_on_every_survey() {
    use super::warning;
    let Fenced {
        mut cell,
        lost,
        spare,
        ..
    } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    assert!(listed(&cell, lost.active).is_empty());
    cell.fixture.world.volume(spare, warning());
    let from = cell.fixture.world.events().len();
    let bound = TICK_US + 3 * SETTLE_US;
    while cell.now_us <= first.at + 3 * bound {
        let waited = turn(&mut cell);
        assert_eq!(
            verdict(&waited),
            Some(Verdict::Alarm(Reason::Fence)),
            "{}",
            waited.at
        );
        assert!(waited.detaches.is_empty(), "{}", waited.at);
        assert!(!flipped(&cell, &lost), "{}", waited.at);
        assert!(listed(&cell, lost.active).is_empty(), "{}", waited.at);
    }
    assert_eq!(attaches_since(&cell, from, lost.active), 0);
    cell.fixture.world.volume(spare, in_use());
    turns_to_flip(&mut cell, &lost);
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn a_displaced_volume_whose_status_lists_insufficient_data_behind_its_detach_flips_on_its_kept_loss_evidence()
 {
    use super::super::observe::condition;
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    assert!(listed(&cell, lost.active).is_empty());
    let unread = condition(ListedVolumeState::Available, VolumeStatus::InsufficientData);
    cell.fixture.world.volume(lost.active, unread);
    let from = cell.fixture.world.events().len();
    let turns = turns_to_flip(&mut cell, &lost);
    for turn in &turns {
        assert_ne!(
            verdict(turn),
            Some(Verdict::Alarm(Reason::Fence)),
            "{}",
            turn.at
        );
        assert_ne!(
            verdict(turn),
            Some(Verdict::Wait(Reason::Unconfirmed)),
            "{}",
            turn.at
        );
        assert!(turn.detaches.is_empty(), "{}", turn.at);
    }
    let flip_at = turns.last().unwrap().at;
    assert!(
        flip_at >= first.at + 2 * TICK_US + 2 * SETTLE_US,
        "{flip_at}"
    );
    assert!(flip_at < first.at + TICK_US + 3 * SETTLE_US, "{flip_at}");
    assert_eq!(attaches_since(&cell, from, lost.active), 0);
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn a_lost_spare_behind_the_loop_s_own_detach_waits_under_fence_with_no_loss_read_fresh() {
    use super::super::observe::{condition, error};
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    let unread = condition(ListedVolumeState::Available, VolumeStatus::InsufficientData);
    cell.fixture.world.volume(lost.active, unread);
    let spare = cell.shard(1).spare.expect("a named spare").0;
    cell.fixture.world.volume(spare, error());
    let attempt = receipt(&cell, 1).expect("a pending receipt").attempt;
    let mut alarms = 0;
    for _ in 0..FLIP_TICKS / 4 {
        let waited = turn(&mut cell);
        let held = receipt(&cell, 1).expect("a pending receipt");
        assert_eq!(
            held.attempt, attempt,
            "{}: the lost spare's abandon ran with no loss read fresh behind the loop's own detach",
            waited.at
        );
        if verdict(&waited) == Some(Verdict::Alarm(Reason::Fence)) {
            alarms += 1;
        }
        assert!(!flipped(&cell, &lost), "{}", waited.at);
    }
    assert!(alarms > 2, "{alarms}");
}

#[test]
fn kept_loss_evidence_beside_an_impaired_volume_latches_the_hold_until_its_release() {
    use crate::failover::reconcile::OperatorRelease;
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    kept(&mut cell);
    cell.fixture.world.volume(lost.active, in_use());
    cell.fixture
        .world
        .volume(lost.other.active, super::warning());
    for _ in 0..FLIP_TICKS {
        turn(&mut cell);
        if flipped(&cell, &lost) || receipt(&cell, 1).is_some_and(|held| held.held) {
            break;
        }
    }
    assert!(
        !flipped(&cell, &lost),
        "the flip commits beside an impaired volume"
    );
    let held = receipt(&cell, 1).unwrap();
    assert!(
        held.held,
        "the kept evidence beside an impaired volume latches the hold"
    );
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), held.request);
    assert!(released.unwrap().value().released);
    turns_to_flip(&mut cell, &lost);
    generation_once(&cell, &lost);
}

#[test]
fn kept_loss_evidence_beside_an_impaired_volume_latches_under_an_operator_hold_and_on_a_spent_tick()
{
    for case in ["an operator hold", "a spent tick"] {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let first = turn(&mut cell);
        assert!(!first.detaches.is_empty(), "{case}");
        cell.fixture.world.volume(lost.active, in_use());
        let waited = turn(&mut cell);
        assert_eq!(
            verdict(&waited),
            Some(Verdict::Wait(Reason::Settling)),
            "{case}: the kept evidence stands in place of the loss"
        );
        match case {
            "a spent tick" => {
                let spent = cell.bounds.clone().spent();
                (cell.bounds, cell.zone.bounds) = (spent.clone(), spent);
            }
            _ => {
                let mut held = cell.fixture.listing.clone().unwrap();
                held.version += 1;
                held.zone_hold = true;
                cell.fixture.listing = Some(held);
            }
        }
        let other = lost.other.active;
        cell.fixture.world.volume(other, super::warning());
        let latched = turn(&mut cell);
        let replaced = latched.step.and_then(|step| step.replaced);
        assert_eq!(replaced, Some(Replaced::Latched), "{case}");
        assert!(receipt(&cell, 1).unwrap().held, "{case}");
        assert!(!flipped(&cell, &lost), "{case}");
    }
}

#[test]
fn kept_loss_evidence_ends_with_its_owner_and_stands_across_a_write_back_of_the_version_alone() {
    use super::super::observe::error;
    use crate::failover::records::ShardRecord;
    for change in ["a write-back", "a takeover", "a restart of the owner"] {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let first = turn(&mut cell);
        assert!(!first.detaches.is_empty(), "{change}");
        cell.fixture.world.volume(lost.active, unvalued());
        let mut other = super::super::actuate::owner(cell.store());
        let read = other.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        match change {
            "a takeover" => {
                let successor = read.value().standby.expect("a named standby");
                let target = Target::of(read.value());
                other.take_over(&read, target, successor).unwrap();
            }
            "a restart of the owner" => {
                other.bump(&read).unwrap();
                assert_eq!(cell.shard(1).owner, lost.owner);
            }
            _ => drop(other.replace(&read, *read.value()).unwrap()),
        }
        if change == "a write-back" {
            turns_to_flip(&mut cell, &lost);
            generation_once(&cell, &lost);
            continue;
        }
        let through = cell.now_us + 3 * SETTLE_US;
        while cell.now_us < through {
            let waited = turn(&mut cell);
            let fence = Some(Verdict::Alarm(Reason::Fence));
            assert_eq!(verdict(&waited), fence, "{change} {}", waited.at);
            assert_eq!(waited.detaches, [], "{change} {}", waited.at);
            assert!(!flipped(&cell, &lost), "{change} {}", waited.at);
        }
        cell.fixture.world.volume(lost.active, error());
        turns_to_flip(&mut cell, &lost);
        generation_once(&cell, &lost);
    }
}

#[test]
fn a_survey_listing_that_omits_the_fenced_volume_drops_the_fence_s_first_listing() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    kept(&mut cell);
    let rows: Vec<_> = (cell.fixture.world.volumes.iter())
        .filter(|row| row.volume != lost.active)
        .cloned()
        .collect();
    cell.zone.forget_sighted(&rows);
    assert_eq!(cell.zone.fence_kept(shard(1)), None);
}

#[test]
fn a_peer_s_shard_write_behind_the_detach_raises_the_origin_at_the_write_back_after_its_return() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    let before = cell.zone.fence_origin(shard(1)).unwrap();
    let mut other = super::super::actuate::reconciler_client(cell.store());
    let read = other
        .read::<crate::failover::records::ShardRecord>(Key::Shard(shard(1)))
        .unwrap();
    other.replace(&read, *read.value()).unwrap();
    let at = cell.now_us;
    turn(&mut cell);
    let after = cell.zone.fence_origin(shard(1)).unwrap();
    assert!(
        after >= at + TICK_US,
        "origin {before} then {after}, survey at {at}"
    );
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_peer_s_shard_write_behind_a_later_detach_raises_the_origin_a_tick_past_the_survey_of_its_return()
 {
    for moved in [false, true] {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let first = turn(&mut cell);
        assert!(!first.detaches.is_empty(), "{moved}");
        let returned = turn(&mut cell);
        assert!(returned.detaches.is_empty(), "{moved}");
        let owner = instance(lost.owner.get());
        cell.fixture.world.attach(lost.active, owner);
        let mut again = turn(&mut cell);
        for _ in 0..SETTLE_US / TICK_US {
            if !again.detaches.is_empty() {
                break;
            }
            again = turn(&mut cell);
        }
        assert_eq!(again.detaches, [(lost.active, owner)], "{moved}");
        if moved {
            let mut other = super::super::actuate::reconciler_client(cell.store());
            let read = other
                .read::<crate::failover::records::ShardRecord>(Key::Shard(shard(1)))
                .unwrap();
            other.replace(&read, *read.value()).unwrap();
        }
        let at = cell.now_us;
        turn(&mut cell);
        let origin = cell.zone.fence_origin(shard(1)).unwrap();
        match moved {
            true => assert!(origin >= at + TICK_US, "origin {origin}, survey at {at}"),
            false => assert_eq!(origin, at, "the origin stands at the survey of the return"),
        }
        assert!(!flipped(&cell, &lost), "{moved}");
    }
}

#[test]
fn a_mark_whose_streak_is_short_of_the_loss_run_is_no_kept_loss_evidence() {
    use crate::failover::loss::FenceMark;
    use crate::failover::zone_loop::evidence::loss_run;
    for short in [false, true] {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let needed = loss_run(cell.bounds.config().loss_ticks);
        let record = cell.shard(1);
        let gate = StandbyGate::qualified();
        let mut other = peer(&cell);
        let (target, named) = (Target::of(&record), record.spare.unwrap());
        let witness = (other.displacement(&gate, shard(1), target, named, &[], &[])).unwrap();
        let mark = FenceMark {
            volume: lost.active,
            streak: needed - u32::from(short),
            origin_us: cell.now_us,
        };
        (other.bar_marked(&gate, &witness, Some(mark))).unwrap();
        let first = turn(&mut cell);
        assert!(!first.detaches.is_empty(), "{short}");
        let held = receipt(&cell, 1).unwrap();
        assert_eq!(held.fence, Some(mark), "{short}: the first mark stands");
        cell.fixture.world.volume(lost.active, unvalued());
        if !short {
            turns_to_flip(&mut cell, &lost);
            generation_once(&cell, &lost);
            continue;
        }
        let through = cell.now_us + 3 * SETTLE_US;
        while cell.now_us < through {
            let waited = turn(&mut cell);
            let fence = Some(Verdict::Alarm(Reason::Fence));
            assert_eq!(verdict(&waited), fence, "{}", waited.at);
            assert_eq!(waited.detaches, [], "{}", waited.at);
            assert!(!flipped(&cell, &lost), "{}", waited.at);
        }
    }
}

#[test]
fn kept_loss_evidence_on_an_incomplete_view_holds_the_flip_under_fence_until_the_view_is_whole() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    cell.fixture.world.volume(lost.active, in_use());
    let other = lost.other.active;
    let rows = &mut cell.fixture.world.volumes;
    let at = rows.iter().position(|row| row.volume == other).unwrap();
    let row = rows.remove(at);
    let through = cell.now_us + 3 * SETTLE_US;
    while cell.now_us < through {
        let waited = turn(&mut cell);
        let fence = Some(Verdict::Alarm(Reason::Fence));
        assert_eq!(verdict(&waited), fence, "{}", waited.at);
        assert_eq!(waited.detaches, [], "{}", waited.at);
        assert!(!flipped(&cell, &lost), "{}", waited.at);
    }
    cell.fixture.world.volumes.insert(at, row);
    turns_to_flip(&mut cell, &lost);
    generation_once(&cell, &lost);
}

#[test]
fn a_fence_that_outlived_a_hold_alarms_at_its_own_bound_on_a_wait_ahead_of_it_while_the_new_stage_runs()
 {
    use crate::failover::reconcile::OperatorRelease;
    let Fenced {
        mut cell,
        lost,
        spare,
        ..
    } = fenced_zone();
    cell.fixture.world.faults.unlisted.insert(lost.active);
    let first = turn(&mut cell);
    assert_eq!(verdict(&first), Some(Verdict::Wait(Reason::Unlisted)));
    assert_eq!(first.detaches, []);
    let from = cell.zone.fence_from(shard(1)).expect("the fence's start");
    let request = receipt(&cell, 1).unwrap().request;
    let latched = peer(&cell).latch(&StandbyGate::qualified(), request);
    assert!(latched.unwrap().value().held);
    for _ in 0..SETTLE_US / TICK_US {
        turn(&mut cell);
    }
    assert_eq!(
        cell.zone.stage_from(shard(1)),
        None,
        "the hold ends the stage"
    );
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
    assert!(released.unwrap().value().released);
    cell.fixture.world.volume(spare, super::warning());
    let bound = from + 3 * SETTLE_US;
    let mut alarms = 0;
    for _ in 0..FLIP_TICKS {
        let waited = turn(&mut cell);
        let stage = cell
            .zone
            .stage_from(shard(1))
            .expect("the stage runs again");
        assert!(bound + SETTLE_US <= stage + 3 * SETTLE_US, "{from} {stage}");
        if waited.at >= stage + 3 * SETTLE_US {
            break;
        }
        let read = match waited.at >= bound {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Unhealthy),
        };
        assert_eq!(verdict(&waited), Some(read), "{}", waited.at);
        assert_eq!(waited.detaches, [], "{}", waited.at);
        assert!(!flipped(&cell, &lost), "{}", waited.at);
        alarms += usize::from(waited.at >= bound);
    }
    assert!(alarms >= 2, "{alarms}");
}

#[test]
fn a_survey_that_lists_the_displaced_volume_in_use_with_no_attachment_record_is_no_settled_listing()
{
    use super::super::observe::error;
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    let before = kept(&mut cell);
    let list = |cell: &mut Cell, condition| {
        let rows = cell.fixture.world.volumes.iter_mut();
        let row = rows.into_iter().find(|row| row.volume == lost.active);
        row.unwrap().condition = condition;
    };
    list(&mut cell, in_use());
    let at = cell.now_us;
    let survey = cell.survey();
    list(&mut cell, error());
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    let read = replace_of(&outcomes, 1).map(|step| step.verdict);
    assert_eq!(read, Some(Verdict::Wait(Reason::Unlisted)));
    assert_eq!(
        cell.zone.fence_kept(shard(1)),
        None,
        "the survey at {at} is kept as a listing behind the one at {before}"
    );
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(flip_at >= at + 2 * TICK_US + SETTLE_US, "{flip_at} {at}");
    generation_once(&cell, &lost);
}

#[test]
fn a_spare_host_lost_behind_the_detach_on_kept_evidence_never_waits_unconfirmed_with_no_alarm() {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let Fenced {
        mut cell,
        lost,
        spare,
        ..
    } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    let host = cell
        .shard(1)
        .spare
        .filter(|named| named.0 == spare)
        .unwrap()
        .1;
    let unread =
        super::super::observe::condition(ListedVolumeState::InUse, VolumeStatus::InsufficientData);
    cell.fixture.world.volume(lost.active, unread);
    cell.lose(host.get());
    let mut verdicts = Vec::new();
    for _ in 0..FLIP_TICKS / 4 {
        let turned = turn(&mut cell);
        verdicts.extend(verdict(&turned));
    }
    assert!(!verdicts.is_empty());
    assert!(
        !verdicts.contains(&Verdict::Wait(Reason::Unconfirmed)),
        "{verdicts:?}"
    );
}

#[test]
fn a_hold_latched_inside_the_fence_s_detach_batch_stops_the_rest_of_the_batch() {
    held_inside_the_batch(true);
}

#[test]
fn a_hold_whose_receipt_write_alone_landed_inside_the_batch_stops_the_rest_of_it() {
    held_inside_the_batch(false);
}

fn held_inside_the_batch(barred: bool) {
    use super::super::world::ListingHook;
    use crate::failover::reconcile::Reconciler;
    let (mut cell, lost) = lost_zone();
    let third = crate::failover::sim::host(3);
    super::super::actuate::plant_record(&cell, lost.active, |held| {
        let era = crate::failover::records::ERA;
        let seq = held.push(EventKind::Attach, third, era).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = Some(instance(third.get()));
    });
    cell.fixture
        .world
        .attach(lost.active, instance(third.get()));
    named(&mut cell);
    let request = receipt(&cell, 1).unwrap().request;
    let store = cell.store().clone();
    let latch: Box<dyn FnOnce()> = Box::new(move || {
        let mut client = super::super::actuate::reconciler_client(&store);
        if barred {
            let held = Reconciler::new(client).latch(&StandbyGate::qualified(), request);
            assert!(held.unwrap().value().held);
            return;
        }
        let key = Key::Replacement(request.shard);
        let read = client.read::<crate::failover::loss::Receipt>(key).unwrap();
        let held = crate::failover::loss::Receipt {
            held: true,
            ..read.value().clone()
        };
        client.replace(&read, held).unwrap();
    });
    cell.fixture.world.faults.detached = Some(ListingHook(lost.active, latch));
    let fenced = turn(&mut cell);
    assert!(cell.fixture.world.faults.detached.is_none(), "the hook ran");
    assert_eq!(fenced.detaches.len(), 1, "{:?}", fenced.detaches);
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_version_moved_ahead_of_the_step_s_read_takes_its_origin_from_the_next_survey() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    kept(&mut cell);
    let survey = cell.survey();
    let mut other = super::super::actuate::reconciler_client(cell.store());
    let read = other
        .read::<crate::failover::records::ShardRecord>(Key::Shard(shard(1)))
        .unwrap();
    other.replace(&read, *read.value()).unwrap();
    cell.actuate(&survey);
    cell.after_actuate();
    assert_eq!(cell.zone.fence_kept(shard(1)), None);
    let next = cell.now_us;
    let survey = cell.survey();
    assert!(
        cell.zone.fence_origin(shard(1)).unwrap() >= next + TICK_US,
        "the origin stands behind the survey after the step that read the move"
    );
    cell.actuate(&survey);
    cell.after_actuate();
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(
        flip_at >= next + 2 * TICK_US + 2 * SETTLE_US,
        "{flip_at} {next}"
    );
}

#[test]
fn with_the_mark_s_writer_held_the_fence_stores_a_receipt_of_format_one() {
    let writer_held = crate::failover::loss::WriterHeld::set();
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    let held = receipt(&cell, 1).unwrap();
    let key = Key::Replacement(shard(1));
    let stored = cell.store().0.borrow().current(&key).cloned().unwrap();
    drop(writer_held);
    assert!(!first.detaches.is_empty());
    assert_eq!(held.fence, None, "the held writer stores no mark");
    assert_eq!(stored.value.len(), crate::failover::loss::RECEIPT_LEN);
    assert!(!flipped(&cell, &lost));
}

/// The flip's fence over a call in which another step of the shard reads the displaced volume first, with that
/// read answered `answer`: the scene of `fenced_zone` up to the survey that keeps the fence's first listing in
/// `fenced_zone`'s own run, where shard 1's record gains an ended entry of a host with no role, whose instance no
/// listing shows, so the call's `ReleaseAttach` of that host reads the volume ahead of the `Replace` step. Returns
/// the survey time of that call, the verdicts of that call's release and of its `Replace` step, what the fence
/// keeps behind that call and ahead of the next survey, and the time of the flip.
fn fenced_behind_release(
    answer: Result<Vec<String>, crate::failover::attachments::Unlisted>,
) -> (u64, [Option<Verdict>; 2], Option<Option<u64>>, u64) {
    let first = {
        let Fenced { mut cell, .. } = fenced_zone();
        keeping(&mut cell)
    };
    let Fenced { mut cell, lost, .. } = fenced_zone();
    while cell.now_us < first {
        turn(&mut cell);
    }
    assert_eq!(cell.zone.fence_kept(shard(1)), None);
    let held = cell.shard(1);
    let spare_host = held.spare.map(|(_, host)| host);
    let free = (1..=cell.fixture.hosts).map(crate::failover::sim::host);
    let mut free = free.filter(|&host| {
        host != held.owner && Some(host) != held.standby && Some(host) != spare_host
    });
    let released = free.next().unwrap();
    plant_record(&cell, lost.active, |record| {
        let era = crate::failover::records::ERA;
        let seq = record.push(EventKind::Attach, released, era).unwrap();
        let entry = record.events.iter_mut().find(|entry| entry.seq == seq);
        let entry = entry.unwrap();
        entry.instance = Some(instance(released.get()));
        entry.kind = EventKind::Ended;
    });
    let answers = std::collections::VecDeque::from([answer]);
    cell.fixture
        .world
        .faults
        .answers
        .insert(lost.active, answers);
    let at = cell.now_us;
    let (_, outcomes) = cell.tick();
    assert!(cell.fixture.world.faults.answers[&lost.active].is_empty());
    let release = outcomes.iter().find(|outcome| {
        matches!(outcome.step, crate::failover::zone_loop::plan::Step::ReleaseAttach { host, .. } if host == released)
    });
    let verdicts = [
        release.map(|outcome| outcome.verdict),
        replace_of(&outcomes, 1).map(|outcome| outcome.verdict),
    ];
    let kept = cell.zone.fence_kept(shard(1));
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    generation_once(&cell, &lost);
    (at, verdicts, kept, flip_at)
}

/// FLIP-FENCE: a fence step behind an unread answer for the displaced volume earlier in the same call waits
/// `Unlisted` and keeps no first listing, though its own listing and the survey's row read clean, so the flip follows
/// two clean listings a settle time apart behind that answer. In the control the earlier step's answer reads clean,
/// the fence's step waits `Settling` and keeps its first listing at that call, with no time; the next survey dates
/// it and the flip follows a settle time behind that survey.
#[test]
fn a_fence_step_behind_an_unread_answer_earlier_in_the_call_keeps_no_first_listing() {
    let unlisted = Err(crate::failover::attachments::Unlisted);
    let (at, verdicts, kept, flip_at) = fenced_behind_release(unlisted);
    let unread = Some(Verdict::Wait(Reason::Unlisted));
    assert_eq!(verdicts, [unread, unread], "the release and the fence");
    assert_eq!(
        kept, None,
        "the fence keeps no listing behind the unread answer"
    );
    assert!(
        flip_at >= at + 2 * TICK_US + SETTLE_US,
        "flip {flip_at}, the unread answer at {at}"
    );
    let (at, verdicts, kept, flip_at) = fenced_behind_release(Ok(Vec::new()));
    assert!(verdicts[0].is_some());
    let settling = Some(Verdict::Wait(Reason::Settling));
    assert_eq!(verdicts[1], settling, "control: the fence's step");
    assert_eq!(kept, Some(None), "control: a first listing with no time");
    assert!(
        flip_at < at + 2 * TICK_US + SETTLE_US,
        "control: flip {flip_at}, the clean answer at {at}"
    );
}

/// Runs turns through the one whose step keeps the fence's first clean listing, and returns that turn's survey time.
fn keeping(cell: &mut Cell) -> u64 {
    for _ in 0..FLIP_TICKS {
        let step = turn(cell);
        if cell.zone.fence_kept(shard(1)).is_some() {
            return step.at;
        }
    }
    panic!("no first listing within {FLIP_TICKS} ticks");
}

/// A fence's first clean listing takes the time of the survey that follows it, and the fence settles a settle time
/// behind that time. The case stands for a first survey whose volume listing comes late behind its clock sample:
/// the listing's read then lies nearer the next survey's time than its own survey's, so a fence that counted from
/// the listing's own survey would settle on two reads less than the settle time apart. The step whose survey stands
/// the settle time behind the listing's own survey still waits, as does the step one microsecond short of the
/// settle time behind the survey that followed the listing, and the step at that settle time writes the flip.
#[test]
fn a_fence_s_first_listing_takes_the_next_survey_s_time_and_the_fence_settles_a_settle_time_behind_it()
 {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let own = keeping(&mut cell);
    let dated = cell.now_us;
    assert_eq!(dated, own + TICK_US);
    let settling = Some(Verdict::Wait(Reason::Settling));
    while cell.now_us <= own + SETTLE_US {
        let waited = turn(&mut cell);
        let behind = waited.at - own;
        assert_eq!(
            verdict(&waited),
            settling,
            "{behind} behind the listing's own survey"
        );
        assert!(!flipped(&cell, &lost), "{behind}");
    }
    cell.now_us = dated + SETTLE_US - 1;
    let short = turn(&mut cell);
    assert_eq!(verdict(&short), settling, "one microsecond short");
    assert!(!flipped(&cell, &lost), "one microsecond short");
    cell.now_us = dated + SETTLE_US;
    let settled = turn(&mut cell);
    let flip = settled.step.and_then(|step| step.replaced);
    assert_eq!(flip, Some(Replaced::Flipped));
    generation_once(&cell, &lost);
    cell.clean();
}

/// The survey that dates a fence's first listing settles nothing, however late it comes. The loop stands still for a
/// whole settle time behind the step that kept the listing, so its next survey stands the settle time behind the
/// listing's own survey and gives the listing its own time. That survey's step waits, and the flip follows a settle
/// time behind it and not one microsecond sooner.
#[test]
fn the_survey_that_dates_a_fence_s_first_listing_settles_nothing_however_late_it_comes() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let own = keeping(&mut cell);
    let dated = own + SETTLE_US;
    cell.now_us = dated;
    let dating = turn(&mut cell);
    assert_eq!(verdict(&dating), Some(Verdict::Wait(Reason::Settling)));
    assert!(!flipped(&cell, &lost), "the dating survey");
    while cell.now_us < dated + SETTLE_US {
        let waited = turn(&mut cell);
        assert!(!flipped(&cell, &lost), "{}", waited.at - dated);
    }
    cell.now_us = dated + SETTLE_US - 1;
    turn(&mut cell);
    assert!(!flipped(&cell, &lost), "one microsecond short");
    cell.now_us = dated + SETTLE_US;
    let settled = turn(&mut cell);
    let flip = settled.step.and_then(|step| step.replaced);
    assert_eq!(flip, Some(Replaced::Flipped));
    generation_once(&cell, &lost);
}

/// A survey with no actuation behind it dates a fence's first listing: the listing takes its time at the start of
/// the survey that follows it, and not at the next step that reaches the fence. The flip follows a settle time
/// behind that survey and not one microsecond sooner.
#[test]
fn a_survey_with_no_fence_step_behind_it_dates_a_fence_s_first_listing() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    keeping(&mut cell);
    let dated = cell.now_us;
    drop(cell.survey());
    cell.now_us += TICK_US;
    let settling = Some(Verdict::Wait(Reason::Settling));
    while cell.now_us < dated + SETTLE_US {
        let waited = turn(&mut cell);
        let behind = waited.at - dated;
        assert_eq!(verdict(&waited), settling, "{behind} behind the survey");
        assert!(!flipped(&cell, &lost), "{behind}");
    }
    cell.now_us = dated + SETTLE_US - 1;
    let short = turn(&mut cell);
    assert_eq!(verdict(&short), settling, "one microsecond short");
    assert!(!flipped(&cell, &lost), "one microsecond short");
    cell.now_us = dated + SETTLE_US;
    let settled = turn(&mut cell);
    let flip = settled.step.and_then(|step| step.replaced);
    assert_eq!(flip, Some(Replaced::Flipped));
    generation_once(&cell, &lost);
    cell.clean();
}

/// What drops a fence's first listing in a row of
/// `each_drop_of_a_fence_s_first_listing_drops_one_that_has_no_time`.
#[derive(Debug, Clone, Copy)]
enum Dropped {
    /// Another step of the keeping call lists the volume with this entry, the owner's instance for `None`
    /// (`ZoneLoop::saw`).
    Seen(Option<&'static str>),
    /// Another step of the keeping call reads the volume unlisted (`ZoneLoop::unread`).
    Unread,
    /// A whole survey listing shows the owner's instance on the volume (`ZoneLoop::forget_sighted`).
    Row,
    /// A whole survey listing omits the volume (`ZoneLoop::forget_sighted`, LISTED-VOLUME).
    Omitted,
    /// The rows that a refused listing read show the owner's instance (`ZoneLoop::forget_seen`).
    Refused,
    /// A survey reads no whole listing (`ZoneLoop::none_listed`).
    Unlisted,
    /// A detach request of the fence (`ZoneLoop::fence_sent`).
    Sent,
    /// The fence's renewal behind a barrier (`ZoneLoop::fence_barred`).
    Barred,
    /// A second fence step of the keeping call, whose attaching host a report disowns.
    Contradicted,
    /// A second fence step of the keeping call, whose fresh read fails over a sighting of the owner's instance.
    Failed,
    /// The next survey's listing shows the owner's instance.
    Sighting,
    /// The next survey's listing fails.
    Survey,
}

/// Runs rounds through the one whose step keeps the fence's first clean listing, and returns that round's survey.
fn keeping_survey(cell: &mut Cell) -> Survey {
    for _ in 0..FLIP_TICKS {
        let (survey, _) = cell.tick();
        if cell.zone.fence_kept(shard(1)).is_some() {
            return survey;
        }
    }
    panic!("no first listing within {FLIP_TICKS} ticks");
}

/// A second fence step of the call that `survey` planned, at the survey's time, over a tick that holds `sighted`
/// as an earlier step's listing of the displaced volume. The loop's own plan holds one fence step a call, so
/// this is how an arm of `ZoneLoop::fence` meets a first listing that has no time yet.
fn second_step(cell: &mut Cell, survey: &Survey, disowned: bool, sighted: Option<&str>) -> Stepped {
    let view = survey.observation().zone.as_ref().expect("a whole view");
    let mut ordered: Vec<&ShardView> = view.shards.iter().collect();
    ordered.sort_by_key(|held| held.shard);
    let (_, started_us, surveyed_us) = cell.zone.survey.times().expect("a survey");
    let witness = cell.zone.fence_witness(shard(1), None);
    let witness = witness.expect("the fence's witness");
    let mut fresh = BTreeMap::new();
    if let Some(id) = sighted {
        fresh.insert(witness.volume(), vec![vec![id.to_owned()]]);
    }
    let mut tick = Tick {
        view,
        ordered,
        now_us: surveyed_us,
        surveyed_us,
        started_us,
        ended: BTreeSet::new(),
        fresh,
        named: BTreeSet::new(),
        settling: BTreeSet::new(),
        fenced: BTreeSet::new(),
        marks: Marks::new(),
        silent: survey.silent(),
        taking: survey.taking(),
        failed: survey.failed(),
        picks: &survey.plan().picks,
    };
    (cell.zone).fence(&mut tick, &witness, disowned, &mut cell.fixture.world)
}

/// A fence's first listing has no time from the step that keeps it to the start of the next survey, which gives it
/// that survey's time. Whatever drops a first listing drops one that has no time yet: a sighting or an unread answer
/// of another step of the keeping call, each rule of a survey's listing, a detach request, the fence's renewal
/// behind a barrier, and a fence step that reads a contradicted witness or a failed fresh read. The survey's rules
/// and the fence's arms are called behind the keeping step, since in the loop's own order the next survey's start
/// dates the listing ahead of them. Behind each drop the fence holds no listing, and the flip follows a first
/// listing kept behind the drop, so no sooner than a tick and a settle time behind the next survey. The last two
/// rows run the next survey itself: its start dates the listing, and its listing then drops it.
#[test]
fn each_drop_of_a_fence_s_first_listing_drops_one_that_has_no_time() {
    let Fenced { mut cell, .. } = fenced_zone();
    let own = keeping(&mut cell);
    assert_eq!(cell.zone.fence_kept(shard(1)), Some(None), "no time yet");
    drop(cell.survey());
    let dated = Some(Some(own + TICK_US));
    assert_eq!(cell.zone.fence_kept(shard(1)), dated, "the next survey");
    let drops = [
        Dropped::Seen(None),
        Dropped::Seen(Some("")),
        Dropped::Seen(Some("i-0BAD")),
        Dropped::Unread,
        Dropped::Row,
        Dropped::Omitted,
        Dropped::Refused,
        Dropped::Unlisted,
        Dropped::Sent,
        Dropped::Barred,
        Dropped::Contradicted,
        Dropped::Failed,
        Dropped::Sighting,
        Dropped::Survey,
    ];
    for dropped in drops {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let survey = keeping_survey(&mut cell);
        let kept = cell.zone.fence_kept(shard(1));
        assert_eq!(kept, Some(None), "{dropped:?}: no time yet");
        let owner = instance(lost.owner.get());
        let shown = [owner.as_str().to_owned()];
        let witness = cell.zone.fence_witness(shard(1), None);
        let witness = witness.expect("the fence's witness");
        match dropped {
            Dropped::Seen(entry) => {
                let seen = [entry.unwrap_or(owner.as_str()).to_owned()];
                cell.zone.saw(&mut BTreeMap::new(), lost.active, &seen);
            }
            Dropped::Unread => cell.zone.unread(lost.active),
            Dropped::Row => {
                let mut rows = cell.fixture.world.volumes.clone();
                let row = rows.iter_mut().find(|row| row.volume == lost.active);
                row.unwrap().attachments = shown.to_vec();
                cell.zone.forget_sighted(&rows);
            }
            Dropped::Omitted => {
                let rows = cell.fixture.world.omitting(lost.active);
                cell.zone.forget_sighted(&rows);
            }
            Dropped::Refused => {
                let rows = [(lost.active, &shown[..])];
                cell.zone.forget_seen(rows.into_iter());
            }
            Dropped::Unlisted => cell.zone.none_listed(),
            Dropped::Sent => {
                let sent = crate::failover::zone_loop::reclaim::Sent {
                    at_us: cell.now_us,
                    returned_us: None,
                    undated: false,
                };
                cell.zone.fence_sent(&witness, owner, sent);
            }
            Dropped::Barred => cell.zone.fence_barred(&witness),
            Dropped::Contradicted => {
                let stepped = second_step(&mut cell, &survey, true, None);
                assert!(
                    matches!(stepped, Stepped::Contradicted { sighted: false }),
                    "{stepped:?}"
                );
            }
            Dropped::Failed => {
                cell.fixture.world.faults.unlisted.insert(lost.active);
                let stepped = second_step(&mut cell, &survey, false, Some(owner.as_str()));
                assert!(matches!(stepped, Stepped::Listed { .. }), "{stepped:?}");
                cell.fixture.world.faults.unlisted.clear();
            }
            Dropped::Sighting => {
                cell.fixture.world.attach(lost.active, owner);
                turn(&mut cell);
            }
            Dropped::Survey => {
                cell.fixture.world.faults.volumes = true;
                turn(&mut cell);
                cell.fixture.world.faults.volumes = false;
            }
        }
        assert_eq!(cell.zone.fence_kept(shard(1)), None, "{dropped:?}");
        let resumed = cell.now_us;
        let turns = turns_to_flip(&mut cell, &lost);
        let flip_at = turns.last().unwrap().at;
        assert!(
            flip_at >= resumed + TICK_US + SETTLE_US,
            "{dropped:?}: flip {flip_at}, the next survey {resumed}"
        );
        generation_once(&cell, &lost);
    }
}

/// A kept first listing with no time settles nothing. A second fence step of the keeping call reads both listings
/// clean, at a survey time more than a settle time above zero, so a step that read the missing time as a time
/// would settle. It stops settling instead and leaves the listing kept with no time, and no flip is written. The
/// loop's own plan holds one fence step a call and the next survey's start dates the listing ahead of the next
/// step, so the step is called directly, as the rows of the drops' case call it.
#[test]
fn a_clean_fence_step_over_a_first_listing_that_has_no_time_settles_nothing() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let survey = keeping_survey(&mut cell);
    let (_, _, surveyed_us) = cell.zone.survey.times().expect("a survey");
    assert!(
        surveyed_us > SETTLE_US,
        "the keeping survey at {surveyed_us}"
    );
    assert_eq!(cell.zone.fence_kept(shard(1)), Some(None), "no time yet");
    let stepped = second_step(&mut cell, &survey, false, None);
    let settling = Verdict::Wait(Reason::Settling);
    assert!(
        matches!(stepped, Stepped::Stop(verdict) if verdict == settling),
        "{stepped:?}"
    );
    let kept = cell.zone.fence_kept(shard(1));
    assert_eq!(kept, Some(None), "still kept, still with no time");
    assert!(!flipped(&cell, &lost));
}
