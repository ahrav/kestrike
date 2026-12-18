use crate::failover::attachments::InstanceId;
use crate::failover::loss::Phase;
use crate::failover::reconcile::{Fence, Flip, ReconcileError, Settle, StandbyGate};
use crate::failover::records::{EventKind, VolumeId, VolumeState};
use crate::failover::retire::Target;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::replace::Replaced;
use crate::failover::zone_loop::sources::DetachReply;
use crate::storage::store::Key;

use super::super::actuate::{Cell, plant_record, shard};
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
    use super::super::actuate::{After, Faults, Hook};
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
        .displacement(shard(1), target, named, &[])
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
    plant_record(&cell, lost.active, |held| {
        let event = held
            .events
            .iter_mut()
            .find(|e| e.kind == EventKind::Attach)
            .unwrap();
        event.instance = Some(instance(9));
    });
    let planted = versions(&cell, &keys);
    let listings = [first, second];
    let fence = Fence {
        witness: &witness,
        listings: &listings,
        timing,
    };
    let refused = peer(&cell).flip_to(&gate, fence);
    assert_eq!(refused, Err(ReconcileError::Conflict), "an entry moved");
    assert_eq!(versions(&cell, &keys), planted, "an entry moved");
    let witness = peer(&cell)
        .displacement(shard(1), target, named, &[])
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
    let _ = (Phase::Open, TICK_US);
}
