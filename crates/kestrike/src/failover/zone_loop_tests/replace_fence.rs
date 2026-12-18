use crate::failover::attachments::InstanceId;
use crate::failover::loss::Phase;
use crate::failover::reconcile::{Fence, Flip, ReconcileError, Settle, StandbyGate};
use crate::failover::records::{EventKind, Host, VolumeId, VolumeState};
use crate::failover::sim::host;
use crate::failover::retire::Target;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::replace::Replaced;
use crate::failover::zone_loop::sources::DetachReply;
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::store::{Key, Outcome as Written, Refusal};
use std::rc::Rc;

use super::super::actuate::{Cell, Faults, plant_record, plant_stored, shard};
use super::super::directory::instance;
use super::super::observe::{S, in_use};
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
        if let Some(at) = cell.zone.fence_kept(shard(1)) {
            return at;
        }
        turn(cell);
    }
    panic!("no first listing within {FLIP_TICKS} ticks");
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
    let returned = first.at + TICK_US;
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
        last.at >= returned + 2 * SETTLE_US,
        "{} {returned}",
        last.at
    );
    assert!(
        last.at < returned + 2 * SETTLE_US + TICK_US,
        "{} {returned}",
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
}

#[test]
fn an_unreadable_entry_or_a_failed_listing_holds_the_flip_and_keeps_the_first_listing() {
    for unread in [Unread::Empty, Unread::Malformed, Unread::Failed] {
        let Fenced { mut cell, lost, .. } = fenced_zone();
        let at = kept(&mut cell);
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
        assert_eq!(cell.zone.fence_kept(shard(1)), Some(at), "{unread:?}");
        let world = &mut cell.fixture.world;
        world.faults.unlisted.clear();
        let row = world
            .volumes
            .iter_mut()
            .find(|row| row.volume == lost.active);
        row.unwrap().attachments.clear();
        let flip = turn(&mut cell);
        assert_eq!(
            flip.step.and_then(|step| step.replaced),
            Some(Replaced::Flipped),
            "{unread:?}"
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
    assert!(turns.last().unwrap().at >= repeat.at + TICK_US + 2 * SETTLE_US);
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
        flip_at >= relisted.at + TICK_US + 2 * SETTLE_US,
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
    let unrestarted = first.at + TICK_US + 2 * SETTLE_US;
    while cell.now_us < first.at + SETTLE_US {
        turn(&mut cell);
    }
    cell.restart();
    let started = cell.now_us;
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(
        flip_at >= started + TICK_US + 2 * SETTLE_US,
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
fn a_loss_that_stops_reading_confirmed_waits_with_its_fence_kept_and_alarms_at_the_bound() {
    use super::super::observe::error;
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    let at = kept(&mut cell);
    cell.fixture.world.volume(lost.active, in_use());
    let bound = first.at + TICK_US + 3 * SETTLE_US;
    let unconfirmed = cell.now_us + 2 * TICK_US;
    let mut alarms = 0;
    while cell.now_us <= bound + TICK_US {
        let waited = turn(&mut cell);
        let expected = match waited.at >= bound {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Unconfirmed),
        };
        if waited.at > unconfirmed {
            assert_eq!(verdict(&waited), Some(expected), "{}", waited.at);
        }
        alarms += usize::from(verdict(&waited) == Some(Verdict::Alarm(Reason::Fence)));
        assert!(waited.detaches.is_empty());
        assert!(!flipped(&cell, &lost));
        assert_eq!(receipt(&cell, 1).unwrap().attempt, 1);
        assert_eq!(cell.zone.fence_kept(shard(1)), Some(at));
    }
    assert_eq!(alarms, 2);
    cell.fixture.world.volume(lost.active, error());
    let turns = turns_to_flip(&mut cell, &lost);
    assert!(turns.iter().all(|turn| turn.detaches.is_empty()));
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn a_spare_that_reads_lost_on_an_incomplete_view_alarms_fence_at_the_bound() {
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
    let (mut waits, mut alarms) = (0, 0);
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
        let expected = match waited.at >= bound {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Unconfirmed),
        };
        assert_eq!(verdict(&waited), Some(expected), "{}", waited.at);
        waits += usize::from(expected == Verdict::Wait(Reason::Unconfirmed));
        alarms += usize::from(expected == Verdict::Alarm(Reason::Fence));
    }
    assert!(waits > 0);
    assert_eq!(alarms, 2);
}

#[test]
fn a_fence_past_its_bound_alarms_on_ticks_whose_write_and_call_budgets_are_spent() {
    use super::super::observe::error;
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let first = turn(&mut cell);
    assert!(!first.detaches.is_empty());
    let at = kept(&mut cell);
    cell.fixture.world.volume(lost.active, in_use());
    let bound = first.at + TICK_US + 3 * SETTLE_US;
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
        assert_eq!(cell.zone.fence_kept(shard(1)), Some(at));
    }
    assert_eq!(alarms, 2);
    (cell.bounds, cell.zone.bounds) = (bounds.clone(), bounds);
    cell.fixture.world.volume(lost.active, error());
    let turns = turns_to_flip(&mut cell, &lost);
    assert!(turns.iter().all(|turn| turn.detaches.is_empty()));
    generation_once(&cell, &lost);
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
    let limit = first.at + TICK_US + 3 * SETTLE_US;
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
            Some(Verdict::Wait(Reason::Settling)),
            "{}",
            waited.at
        );
    }
    assert!(flip.at >= force + SETTLE_US, "{} {force}", flip.at);
    assert!(
        flip.at >= last + TICK_US + 2 * SETTLE_US,
        "{} {last}",
        flip.at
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
        .displacement(&gate, shard(1), target, named, &[])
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
    let cases: [(&str, [DisplacedListing<'_>; 2], Settle); 6] = [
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
    let request = (witness.request(), witness.attempt());
    let entries = witness.entries().to_vec();
    let place = (lost.active, named);
    let moved = Target {
        attempts: target.attempts + 1,
        ..target
    };
    let stale = Displacement::forged((shard(1), moved), request, place, entries.clone());
    let spared = (lost.active, (other, named.1));
    let respared = Displacement::forged((shard(1), target), request, spared, entries);
    for (case, forged, refusal) in [
        ("another target", &stale, ReconcileError::Stale),
        ("another spare", &respared, ReconcileError::Conflict),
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
        .displacement(&gate, shard(1), target, named, &[])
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
        .displacement(&gate, shard(1), target, named, &[])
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

fn before_read(faults: &Faults, key: Key, skip: usize, then: Box<dyn FnOnce()>) {
    let again = faults.clone();
    let armed: Box<dyn FnOnce()> = match skip {
        0 => then,
        _ => Box::new(move || before_read(&again, key, skip - 1, then)),
    };
    faults.borrow_mut().before = Some((key, armed));
}

fn reads_of(faults: &Faults, store: Shared, key: Key, count: Rc<std::cell::Cell<usize>>) {
    let again = faults.clone();
    let counted = Box::new(move || {
        let unflipped = store.0.borrow().flips.is_empty();
        count.set(count.get() + usize::from(unflipped));
        reads_of(&again, store, key, count);
    });
    faults.borrow_mut().before = Some((key, counted));
}

#[test]
fn a_binding_the_displaced_record_gains_ahead_of_the_flip_s_own_read_writes_no_flip() {
    let (mut cell, lost) = flip_tick();
    let key = Key::Volume(lost.active);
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
        reads >= 2,
        "the witness and the flip read the record: {reads}"
    );
    let (mut cell, lost) = flip_tick();
    let gained = rebound(cell.store().clone(), lost.active);
    before_read(&cell.faults, key, reads - 1, gained);
    let refused = turn(&mut cell);
    assert!(cell.faults.borrow().before.is_none(), "the hook ran");
    assert!(!flipped(&cell, &lost));
    assert_ne!(
        refused.step.and_then(|step| step.replaced),
        Some(Replaced::Flipped)
    );
    assert!(cell.store().0.borrow().flips.is_empty());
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
    assert_eq!(cell.zone.fence_kept(shard(1)), Some(refused.at));
}

#[test]
fn a_relisting_another_step_reads_drops_the_first_listing_and_postpones_the_flip() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let at = kept(&mut cell);
    let owner = instance(lost.owner.get());
    let mut fresh = std::collections::BTreeMap::new();
    let relisted = [owner.as_str().to_owned()];
    cell.zone.saw(&mut fresh, lost.active, &relisted);
    assert_eq!(cell.zone.fence_kept(shard(1)), None);
    let seen = cell.now_us;
    assert!(seen > at, "{seen} {at}");
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(flip_at >= seen + SETTLE_US, "{flip_at} {seen}");
    generation_once(&cell, &lost);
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
    let peers: Vec<Peer> = (cell.fixture.directory().zone_hosts())
        .map(|entry| Peer {
            host: entry.host,
            instance: entry.instance,
        })
        .collect();
    let gate = StandbyGate::qualified();
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let mut peer = peer(&cell);
    let witness = peer.displacement(&gate, shard(1), target, named, &peers);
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
    let ambiguous = peer.displacement(&gate, shard(1), target, named, &doubled);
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
    let reversed = peer.displacement(&gate, shard(1), target, named, &doubled);
    let reversed = reversed.unwrap();
    assert!(reversed.bound(owner.as_str()).is_none(), "the other order");
    assert!(reversed.bound(other.as_str()).is_none(), "the other order");
    let mut repeated = peers.clone();
    repeated.push(Peer {
        host,
        instance: owner,
    });
    let same = peer.displacement(&gate, shard(1), target, named, &repeated);
    assert!(
        same.unwrap().bound(owner.as_str()).is_some(),
        "one instance twice"
    );
    let mut zone = cell.zone;
    let returned = cell.now_us + 7 * S;
    let sent = Sent {
        at_us: cell.now_us,
        returned_us: Some(returned),
    };
    zone.detached.insert((lost.active, owner), sent);
    let requested = zone.fence_requested(&witness, 0);
    assert!(requested.is_some_and(|at| at >= returned), "{requested:?}");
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
        .displacement(&gate, shard(1), target, named, &[])
        .unwrap();
    let again = cell.now_us + SETTLE_US;
    cell.zone.fence_sent(&witness, first, again);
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
    assert!(flip_at >= refused.at + 2 * SETTLE_US, "{flip_at}");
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
        .displacement(&gate, shard(1), target, named, &[])
        .unwrap();
    let seq = (witness.entries().iter())
        .find(|entry| entry.2 == Some(owner))
        .map(|entry| entry.1)
        .unwrap();
    let other = instance(9);
    cell.zone.keep_clean((lost.active, seq), shard(1), owner);
    cell.zone
        .keep_clean((lost.active, seq + 100), shard(1), other);
    cell.zone.fence_sent(&witness, owner, cell.now_us);
    assert!(!cell.zone.clean.contains_key(&(lost.active, seq)));
    assert!(cell.zone.clean.contains_key(&(lost.active, seq + 100)));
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
    let turns = turns_to_flip(&mut cell, &lost);
    assert!(turns.len() > 1, "the returning shard keeps a new pair");
    generation_once(&cell, &lost);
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

#[test]
fn a_survey_that_shows_an_unbound_instance_alarms_foreign_over_a_failed_listing() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let world = &mut cell.fixture.world;
    let row = world
        .volumes
        .iter_mut()
        .find(|row| row.volume == lost.active);
    row.unwrap()
        .attachments
        .push(instance(9).as_str().to_owned());
    world.faults.unlisted.insert(lost.active);
    for _ in 0..4 {
        let alarmed = turn(&mut cell);
        assert_eq!(verdict(&alarmed), Some(Verdict::Alarm(Reason::Foreign)));
        assert!(alarmed.detaches.is_empty());
        assert!(!flipped(&cell, &lost));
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
        let witness = peer.displacement(&gate, shard(1), target, named, &[]);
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
        reads >= 2,
        "the witness and flip_to read the shard: {reads}"
    );
    let (mut cell, lost_again) = flip_tick();
    assert_eq!(lost_again.generation, lost.generation);
    let peer = peer_fenced_flip(cell.store().clone(), StandbyGate::qualified());
    before_read(&cell.faults, key, reads - 1, peer);
    let past = turn(&mut cell);
    assert!(cell.faults.borrow().before.is_none(), "the hook ran");
    assert_eq!(verdict(&past), Some(Verdict::Wait(Reason::Moved)));
    assert_eq!(past.step.and_then(|step| step.replaced), None);
    assert_eq!(cell.store().0.borrow().flips, [lost.generation.get()]);
    assert!(!cell.zone.fences.contains_key(&shard(1)));
    assert!(record_of(&cell, lost.active).state < VolumeState::Retired);
}

#[test]
fn an_observation_alone_or_a_listing_the_survey_rejects_drops_the_first_listing() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    kept(&mut cell);
    let owner = instance(lost.owner.get()).as_str().to_owned();
    let world = &mut cell.fixture.world;
    let row = world
        .volumes
        .iter_mut()
        .find(|row| row.volume == lost.active);
    row.unwrap().attachments = vec![owner.clone()];
    let directory = Ok(cell.fixture.directory());
    let observed = (cell.zone).observe(directory, &mut cell.fixture.world, cell.now_us);
    assert!(observed.zone.is_ok_and(|view| view.volumes.is_ok()));
    assert_eq!(cell.zone.fence_kept(shard(1)), None, "an observation alone");
    let dropped = cell.now_us;
    let world = &mut cell.fixture.world;
    let row = world
        .volumes
        .iter_mut()
        .find(|row| row.volume == lost.active);
    row.unwrap().attachments.clear();
    let first = kept(&mut cell);
    assert!(first >= dropped, "{first} {dropped}");
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(flip_at >= first + SETTLE_US, "{flip_at} {first}");
    generation_once(&cell, &lost);
    let Fenced { mut cell, lost, .. } = fenced_zone();
    kept(&mut cell);
    let world = &mut cell.fixture.world;
    let row = world.volumes.iter().find(|row| row.volume == lost.active);
    let mut shown = row.unwrap().clone();
    shown.attachments = vec![owner];
    world.volumes.push(shown);
    let survey = cell.survey();
    let view = survey.observation().zone.as_ref();
    assert!(
        view.is_ok_and(|view| view.volumes.is_err()),
        "two forms of one volume"
    );
    assert_eq!(cell.zone.fence_kept(shard(1)), None, "a rejected listing");
    let dropped = cell.now_us;
    cell.fixture.world.volumes.pop();
    let first = kept(&mut cell);
    assert!(first >= dropped, "{first} {dropped}");
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(flip_at >= first + SETTLE_US, "{flip_at} {first}");
    generation_once(&cell, &lost);
}

fn moved_attempt(store: Shared) -> Box<dyn FnOnce()> {
    moved_receipt(store, |planted| planted.attempt += 1)
}

fn moved_receipt(
    store: Shared,
    change: fn(&mut crate::failover::loss::Receipt),
) -> Box<dyn FnOnce()> {
    use crate::storage::store::{Outcome as Written, Store, Tracked, Write};
    Box::new(move || {
        let key = Key::Replacement(shard(1));
        let mut store = store.clone();
        let item = store.0.borrow().current(&key).cloned().unwrap();
        let mut planted: crate::failover::loss::Receipt =
            super::super::actuate::stored(&store, key);
        change(&mut planted);
        let write = Write::Exact {
            expect: item.version,
            value: planted.encoded(&key).unwrap(),
        };
        let written = store.write(&key, &write);
        assert!(matches!(written, Written::Committed(_)), "{written:?}");
    })
}

#[test]
fn a_binding_the_displaced_record_gains_during_the_fence_keeps_the_bound_s_start() {
    let Fenced { mut cell, lost, .. } = fenced_zone();
    let world = &mut cell.fixture.world;
    world.faults.detach.extend([DetachFault::Lingers; 64]);
    let first = turn(&mut cell);
    let limit = first.at + TICK_US + 3 * SETTLE_US;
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

#[test]
fn a_receipt_that_moves_to_another_attempt_inside_the_writing_step_writes_no_flip() {
    let (mut cell, _) = flip_tick();
    let key = Key::Replacement(shard(1));
    let count = Rc::new(std::cell::Cell::new(0));
    reads_of(&cell.faults, cell.store().clone(), key, count.clone());
    let flip = turn(&mut cell);
    cell.faults.borrow_mut().before = None;
    assert_eq!(
        flip.step.and_then(|step| step.replaced),
        Some(Replaced::Flipped)
    );
    let reads = count.get();
    assert!(reads >= 2, "flip_to and the flip read the receipt: {reads}");
    let (mut cell, lost) = flip_tick();
    before_read(
        &cell.faults,
        key,
        reads - 1,
        moved_attempt(cell.store().clone()),
    );
    let refused = turn(&mut cell);
    assert!(cell.faults.borrow().before.is_none(), "the hook ran");
    assert!(!flipped(&cell, &lost));
    assert!(cell.store().0.borrow().flips.is_empty());
    let conflict = Some(Verdict::Wait(Reason::Moved));
    assert_eq!(verdict(&refused), conflict, "another attempt");
    let (mut cell, lost) = flip_tick();
    let issued = moved_receipt(cell.store().clone(), |planted| {
        planted.phase = Phase::Issued
    });
    before_read(&cell.faults, key, reads - 1, issued);
    let refused = turn(&mut cell);
    assert!(cell.faults.borrow().before.is_none(), "the hook ran");
    assert!(!flipped(&cell, &lost));
    assert_eq!(verdict(&refused), conflict, "another phase of the attempt");
    let (mut cell, lost) = flip_tick();
    let spare = cell.shard(1).spare.unwrap().0;
    let keys = [Key::Volume(lost.active), Key::Volume(spare)];
    let before = versions(&cell, &keys);
    before_read(
        &cell.faults,
        key,
        reads - 2,
        moved_attempt(cell.store().clone()),
    );
    turn(&mut cell);
    assert!(cell.faults.borrow().before.is_none(), "the hook ran");
    assert!(!flipped(&cell, &lost));
    assert_eq!(versions(&cell, &keys), before, "flip_to's own read refuses");
    let entry: [(&str, fn(&mut crate::failover::loss::Receipt)); 3] = [
        ("an open phase", |planted| planted.phase = Phase::Open),
        ("an issued phase", |planted| planted.phase = Phase::Issued),
        ("another created volume", |planted| {
            planted.phase = Phase::Created(VolumeId::new("vol-0f").unwrap())
        }),
    ];
    for (case, change) in entry {
        let (mut cell, lost) = flip_tick();
        let spare = cell.shard(1).spare.unwrap().0;
        let keys = [
            Key::Shard(shard(1)),
            Key::Volume(lost.active),
            Key::Volume(spare),
        ];
        let before = versions(&cell, &keys);
        let planted = moved_receipt(cell.store().clone(), change);
        before_read(&cell.faults, key, reads - 2, planted);
        let refused = turn(&mut cell);
        assert!(
            cell.faults.borrow().before.is_none(),
            "the hook ran: {case}"
        );
        assert!(!flipped(&cell, &lost), "{case}");
        assert_eq!(verdict(&refused), conflict, "{case}");
        assert_eq!(versions(&cell, &keys), before, "no volume write: {case}");
    }
}

type Bound = Rc<std::cell::RefCell<Option<Result<(), ReconcileError>>>>;

fn peer_binder(cell: &Cell, volume: VolumeId, third: Host, bound: Bound) -> Box<dyn FnOnce()> {
    use super::super::actuate::reconciler_client;
    use crate::failover::attachments::Peer;
    use crate::failover::reconcile::{Binding, Reconciler};
    let (store, hosts, bounds) = (cell.store().clone(), cell.fixture.hosts, *cell.bounds.bounds());
    Box::new(move || {
        let gate = StandbyGate::qualified();
        let mut peer = Reconciler::new(reconciler_client(&store));
        let peers: Vec<Peer> = (1..=hosts)
            .map(|n| Peer {
                host: host(n),
                instance: instance(n),
            })
            .collect();
        let binding = Binding {
            instance: instance(third.get()),
            unbound: &peers,
            listing: None,
        };
        let era = crate::failover::records::ERA;
        let recorded = peer.record_standby(&gate, shard(1), volume, third, era, &bounds, &binding);
        *bound.borrow_mut() = Some(recorded.map(drop));
    })
}

fn unrecorded(cell: &Cell, volume: VolumeId) -> Host {
    let held = record_of(cell, volume);
    let mut hosts = (1..=cell.fixture.hosts).map(host);
    hosts.find(|&other| held.latest(other).is_none()).unwrap()
}

#[test]
fn a_peer_binder_inside_the_flip_s_step_and_the_flip_never_both_commit() {
    for (site, ahead) in [("the shard commit", true), ("the displaced write", false)] {
        let (mut cell, lost) = flip_tick();
        let third = unrecorded(&cell, lost.active);
        let bound = Bound::default();
        let key = match ahead {
            true => Key::Shard(shard(1)),
            false => Key::Volume(lost.active),
        };
        let binder = peer_binder(&cell, lost.active, third, bound.clone());
        *cell.hook.borrow_mut() = Some((key, binder));
        turn(&mut cell);
        assert!(cell.hook.borrow().is_none(), "{site}: the hook ran");
        let recorded = bound.borrow_mut().take().expect("the binder ran");
        let flips = cell.store().0.borrow().flips.len();
        assert!(
            recorded.is_err() || flips == 0,
            "{site}: the binder's record_standby returned {recorded:?} beside {flips} flip"
        );
        assert!(recorded.is_ok() || flips == 1, "{site}: {recorded:?}");
        turns_to_flip(&mut cell, &lost);
        generation_once(&cell, &lost);
        let held = record_of(&cell, lost.active);
        let entry = held.latest_entry(third).map(|(_, entry)| entry.kind);
        let ended = entry.is_none_or(|kind| kind != EventKind::Attach);
        assert!(ended, "{site}: the flip left the binder's entry {entry:?}");
    }
}

fn park(cell: &Cell, key: Key) {
    let store = cell.store().clone();
    let parked: Box<dyn FnOnce()> = Box::new(move || store.schedule(Arm::Hold));
    *cell.hook.borrow_mut() = Some((key, parked));
}

fn shard_commits(cell: &Cell) -> usize {
    cell.store().0.borrow().commit_count(&Key::Shard(shard(1)))
}

#[test]
fn a_parked_flip_commit_meets_the_relisting_s_barrier_and_the_shard_flips_behind_two_new_listings() {
    let (mut cell, lost) = flip_tick();
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    assert_eq!(cell.store().0.borrow().parked().len(), 1);
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let relisted = cell.now_us;
    let barred = turn(&mut cell);
    assert_eq!(barred.detaches, [(lost.active, owner)]);
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "the parked flip commits behind the relisting"
    );
    assert!(!flipped(&cell, &lost));
    let turns = turns_to_flip(&mut cell, &lost);
    let flip = turns.last().unwrap();
    assert!(flip.at >= relisted + 2 * SETTLE_US, "{}", flip.at - relisted);
    generation_once(&cell, &lost);
    cell.clean();
}

#[test]
fn a_parked_flip_commit_meets_a_second_loop_s_barrier_over_the_relisting() {
    use super::super::actuate::{After, Hook};
    let (mut cell, lost) = flip_tick();
    let quiet = Faults::default();
    let (hook, after) = (Hook::default(), After::default());
    let mut second = Cell::open(&cell.fixture, &quiet, &hook, &after, &cell.bounds);
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let from = cell.fixture.world.events().len();
    let directory = Ok(cell.fixture.directory());
    let theirs = second.survey(directory, &mut cell.fixture.world, cell.now_us);
    let gate = StandbyGate::qualified();
    second
        .actuate(&gate, &theirs, cell.now_us, &mut cell.fixture.world)
        .unwrap();
    let events = &cell.fixture.world.events()[from..];
    let detached = events.contains(&Event::Detach(lost.active, owner));
    assert!(detached, "the second loop detaches the relisted owner");
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "the parked flip commits behind the second loop's barrier"
    );
    assert!(!flipped(&cell, &lost));
    turns_to_flip(&mut cell, &lost);
    generation_once(&cell, &lost);
}

#[test]
fn a_parked_flip_commit_released_ahead_of_any_listing_commits_and_the_retirement_detaches_the_relisted_owner()
{
    let (mut cell, lost) = flip_tick();
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    let before = shard_commits(&cell);
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    assert_eq!(shard_commits(&cell), before, "no shard write moved the version the parked write expects");
    let released = cell.store().release();
    assert!(matches!(released[..], [Written::Committed(_)]), "{released:?}");
    assert!(flipped(&cell, &lost));
    let mut ticks = 0;
    while ticks < FLIP_TICKS && listed(&cell, lost.active).contains(&owner) {
        turn(&mut cell);
        ticks += 1;
    }
    assert!(!listed(&cell, lost.active).contains(&owner), "the relisted owner stays attached");
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    assert_eq!(cell.store().0.borrow().flips, [lost.generation.get()]);
}
