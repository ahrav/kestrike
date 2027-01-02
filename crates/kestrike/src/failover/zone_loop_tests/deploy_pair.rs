//! In the production zone loop, host 2 owns canary shard 1 and is the standby of shard 2, whose owner, host 3,
//! has `Color(0)` and therefore stays on `OLD` during the `Color(2)` wave.

use super::*;
use crate::failover::report::{Ended, Metadata};
use crate::failover::rollout::tests::{Plant, changed, with_plant};
use crate::failover::rollout::{Authorization, Release};

const CANARY: u32 = 1;
const PAIRED: u32 = 2;
const NEXT: u32 = 3;
const WAVE: Color = Color(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Whole,
    PairedOwnerWithdrawn,
    CanaryOwnerWithdrawn,
    PairedOwnerForeign,
    PairedOwnerFlips,
    PairedOwnerStarting,
    CanaryStandbyAway,
    /// The listing of shard 2's volume omits the canary's host from the canary's landing on, and each attach request
    /// of it ends with no attachment. The host still reports its wait.
    CanaryStandbyUnlisted,
    /// The same, and each listing of the volumes fails from the landing to the second tick behind the canary's
    /// checkpoint.
    CanaryListingUnread,
}

impl Shape {
    fn edits(self, owned: &mut VolumeEntry) {
        let withdrawn = matches!(
            (self, owned.shard.get()),
            (Self::PairedOwnerWithdrawn, PAIRED) | (Self::CanaryOwnerWithdrawn, CANARY)
        );
        if withdrawn {
            owned.withdrawal = Some(Withdrawal::Conflict);
            owned.serving = Some(Serving::Withdrawn);
        }
        if owned.shard.get() != PAIRED {
            return;
        }
        match self {
            Self::PairedOwnerForeign => {
                owned.metadata = Some(Metadata::ForeignFormat);
                owned.serving = Some(Serving::Recovering);
            }
            Self::PairedOwnerFlips => {
                owned.withdrawal = Some(Withdrawal::ForceDetach);
                owned.serving = Some(Serving::Withdrawn);
                owned.flip = true;
            }
            Self::PairedOwnerStarting => {
                *owned = VolumeEntry {
                    volume: owned.volume,
                    shard: owned.shard,
                    role: None,
                    phase: Some(Phase::Starting),
                    ended: Some(Ended::Rerun),
                    ..bare("vol-0a", RecordedRole::Owner)
                };
            }
            _ => {}
        }
    }
}

fn zone() -> Actuated {
    let mut cell = Actuated::new(6, 4);
    cell.fixture.waiting = true;
    for entry in &mut cell.fixture.listing.as_mut().unwrap().hosts {
        entry.placement.color = Color([1, 2, 0, 2, 1, 0][entry.host.get() as usize - 1]);
    }
    for (number, standby) in [(CANARY, 1), (PAIRED, 2), (NEXT, 6), (4, 6)] {
        super::super::survey::designate_attached(&mut cell.fixture, number, host(standby));
    }
    for number in 1..=6 {
        cell.fixture.digests.insert(number, OLD);
    }
    let owners = [CANARY, PAIRED, NEXT].map(|number| cell.shard(number).owner.get());
    assert_eq!(owners, [2, 3, 4]);
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(2, 2, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let opened = cell.zone.open_served(&gate, bounds, deadline(), 100);
    assert_eq!(opened, Ok(()));
    let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    for _ in 0..6 {
        turn_over(&mut cell, None);
    }
    cell
}

#[derive(Debug, Default)]
struct Seen {
    admitted: Vec<(u64, u32)>,
    last: Option<(State, Option<Reason>)>,
    ticks: usize,
    held: Option<(usize, Reason)>,
    alarm: Option<usize>,
    paired: Option<ShardState>,
    held_ticks: usize,
    /// Whether the gate still held the canary unreleased behind the last tick.
    unreleased: bool,
    /// The last tick on which shard 2's record named the canary's host as standby.
    stood: usize,
    /// The first tick that read `Done`, with the standby named in shard 2's record on that tick.
    done: Option<(usize, Option<crate::failover::records::Host>)>,
}

fn tick(cell: &mut Actuated, shape: Shape, seen: &mut Seen) {
    let away = shape == Shape::CanaryStandbyAway;
    if away {
        cell.fixture.stopped.insert((2, PAIRED));
    }
    let keep = |owned: &mut VolumeEntry| {
        shape.edits(owned);
        true
    };
    cell.fixture.world.faults.volumes =
        shape == Shape::CanaryListingUnread && seen.ticks < LISTED_FROM;
    if matches!(
        shape,
        Shape::CanaryStandbyUnlisted | Shape::CanaryListingUnread
    ) {
        let active = cell.shard(PAIRED).active;
        cell.fixture.world.detach(active, instance(2));
        let attach = &mut cell.fixture.world.faults.attach;
        attach.clear();
        attach.extend([super::super::world::AttachFault::Unlanded; 4]);
    }
    let waits = |number: u64, shard: u32| !(away && (number, shard) == (2, PAIRED));
    let survey = surveyed_waiting(cell, keep, waits);
    let survey = acted(cell, survey);
    let outcome = cell.zone.deployed().unwrap().clone();
    let admitted =
        (outcome.admitted.iter()).map(|action| (action.host.get(), action.shard.0.get()));
    seen.admitted.extend(admitted);
    seen.last = Some((outcome.state, outcome.reason));
    let canary = |action: &crate::failover::rollout::Action| action.shard.0.get() == CANARY;
    seen.unreleased = cell.zone.unreleased().unwrap().iter().any(canary);
    seen.ticks += 1;
    if let (State::Held, Some(reason)) = (outcome.state, outcome.reason) {
        seen.held.get_or_insert((seen.ticks, reason));
        seen.held_ticks += 1;
    }
    let standby = cell.shard(PAIRED).standby;
    if standby == Some(host(2)) {
        seen.stood = seen.ticks;
    }
    if seen.done.is_none() && outcome.state == State::Done {
        seen.done = Some((seen.ticks, standby));
    }
    if outcome.hold_alarm {
        seen.alarm.get_or_insert(seen.ticks);
    }
    let paired = (survey.plan().shards.iter()).find(|row| row.shard.get() == PAIRED);
    seen.paired = paired.map(|row| row.state);
}

fn rolled(shape: Shape) -> Seen {
    rolled_from(shape, 0)
}

const LANDING: usize = 3;
/// The ticks ahead of the first listing under [`Shape::CanaryListingUnread`]: two at the admission, three at the
/// landing and two behind the checkpoint.
const LISTED_FROM: usize = 7;

fn rolled_from(shape: Shape, behind: usize) -> Seen {
    rolled_in(&mut zone(), shape, behind)
}

fn rolled_in(cell: &mut Actuated, shape: Shape, behind: usize) -> Seen {
    cell.zone.phased(start_of(WAVE)).unwrap();
    let mut seen = Seen::default();
    tick(cell, Shape::Whole, &mut seen);
    tick(cell, Shape::Whole, &mut seen);
    assert_eq!(seen.admitted, [(2, CANARY)]);
    restart_in_place(cell, CANARY);
    let from = |at: usize| match at >= behind {
        true => shape,
        false => Shape::Whole,
    };
    for at in 0..3 {
        tick(cell, from(at), &mut seen);
    }
    name_checkpoint(cell, CANARY);
    let mut next_at = None;
    for at in 0..40 {
        tick(cell, from(at + 3), &mut seen);
        if next_at.is_none() && seen.admitted.contains(&(4, NEXT)) {
            next_at = Some(at);
        }
        if next_at.is_some_and(|next| at == next + 1) {
            restart_in_place(cell, NEXT);
        }
        if next_at.is_some_and(|next| at == next + 4) {
            name_checkpoint(cell, NEXT);
        }
    }
    seen
}

const HALTED: Option<(State, Option<Reason>)> = Some((State::Halted, Some(Reason::Withdrawal)));
const OWNERLESS: Option<(State, Option<Reason>)> =
    Some((State::Held, Some(Reason::OwnerNotServing)));
const ALARM_TICKS: usize = 30;
const UNHELD: usize = 2;
const PROGRESS_TICKS: usize = 60;

#[test]
fn the_loop_s_wave_admits_no_restart_beside_an_owner_whose_volume_another_build_formatted() {
    for shape in [Shape::PairedOwnerForeign, Shape::PairedOwnerFlips] {
        for behind in [0, 1] {
            let read = rolled_from(shape, behind);
            assert_eq!(
                read.admitted,
                [(2, CANARY)],
                "{shape:?} from {behind} ticks behind the landing: the loop's gate ended {:?} beside shard 2, \
                 whose row read {:?} and which no host serves",
                read.last,
                read.paired
            );
            assert_eq!(read.paired, Some(ShardState::RetirementRequested));
            assert_eq!(read.last, OWNERLESS, "{shape:?} {behind}");
            let fault = LANDING + behind;
            let held = Some((fault + UNHELD, Reason::OwnerNotServing));
            assert_eq!(read.held, held, "{shape:?} {behind}");
            assert_eq!(
                read.alarm,
                Some(fault + UNHELD + ALARM_TICKS),
                "{shape:?} {behind}"
            );
        }
    }
}

#[test]
fn the_loop_s_wave_holds_with_the_alarm_beside_an_owner_that_starts_again_one_tick_behind_the_canary_s_landing()
 {
    let read = rolled_from(Shape::PairedOwnerStarting, 1);
    assert_eq!(read.admitted, [(2, CANARY)]);
    assert_eq!(read.last, OWNERLESS);
    let from = LANDING + 1 + UNHELD;
    assert_eq!(read.held, Some((from, Reason::OwnerNotServing)));
    assert_eq!(read.alarm, Some(LANDING + ALARM_TICKS));
}

#[test]
fn a_wave_of_the_loop_admits_no_restart_beside_an_unplanned_withdrawal_of_the_owner_its_restarted_host_stands_by_for()
 {
    let whole = rolled(Shape::Whole);
    assert_eq!(whole.admitted, [(2, CANARY), (4, NEXT)]);
    let unread = Some(Reason::HitsUnread);
    assert_eq!(whole.last, Some((State::Done, unread)));
    let own = rolled(Shape::CanaryOwnerWithdrawn);
    assert_eq!((own.last, &own.admitted[..]), (HALTED, &[(2, CANARY)][..]));
    let paired = rolled(Shape::PairedOwnerWithdrawn);
    assert_eq!(
        (paired.last, &paired.admitted[..]),
        (HALTED, &[(2, CANARY)][..]),
        "shard 2, which no host serves"
    );
}

#[test]
fn control_the_pairs_unread_admit_the_loop_s_next_host_beside_the_withdrawn_owner() {
    let unread = with_plant(Plant::PairsUnread, || rolled(Shape::PairedOwnerWithdrawn));
    assert!(changed());
    assert_eq!(unread.admitted, [(2, CANARY), (4, NEXT)]);
}

#[test]
fn the_loop_s_wave_holds_beside_a_canary_whose_standby_stops_waiting_until_another_host_waits_for_the_shard()
 {
    for behind in [1, 5] {
        let read = rolled_from(Shape::CanaryStandbyAway, behind);
        let from = LANDING + behind + UNHELD;
        assert_eq!(
            read.held,
            Some((from, Reason::Enrolling)),
            "{behind} ticks behind the landing: the loop's gate read `Done` at {:?} beside shard 2, whose \
             standby does not wait",
            read.done
        );
        let (done, standby) = read.done.unwrap();
        assert_eq!(standby, Some(host(1)), "{behind}: the first `Done`");
        assert!(done > read.stood + 1, "{behind}");
        assert_eq!(read.held_ticks, read.stood + 2 - from, "{behind}");
        assert_eq!(read.admitted, [(2, CANARY), (4, NEXT)], "{behind}");
        assert_eq!(read.paired, Some(ShardState::Protected), "{behind}");
    }
}

/// Rejects a reading of the two reports alone: the restarted host says that it waits for shard 2, and the volume it
/// waits on is not attached to it.
#[test]
fn a_canary_whose_host_is_gone_from_its_pair_s_volume_listing_is_not_released() {
    let read = rolled(Shape::CanaryStandbyUnlisted);
    assert!(
        matches!(read.paired, Some(ShardState::Enrolling { .. })),
        "premise: the survey asks the attachment again: {read:?}"
    );
    assert_eq!(read.admitted, [(2, CANARY)], "{read:?}");
    assert!(read.unreleased, "{read:?}");
}

/// Rejects a release on a tick without a listing: the reports are whole, the next listing shows that the restarted
/// host is not attached, and the release would stand.
#[test]
fn a_canary_is_not_released_on_a_tick_that_could_not_list_the_volumes() {
    let read = rolled(Shape::CanaryListingUnread);
    assert!(
        matches!(read.paired, Some(ShardState::Enrolling { .. })),
        "premise: the survey asks the attachment again: {read:?}"
    );
    assert_eq!(read.admitted, [(2, CANARY)], "{read:?}");
    assert!(read.unreleased, "{read:?}");
}

fn returned(shape: Shape) -> (Seen, Vec<(usize, u32)>, Seen) {
    let mut cell = zone();
    let forward = rolled_in(&mut cell, shape, 5);
    let Command::Start {
        order,
        authorization,
        release,
    } = start_of(WAVE)
    else {
        unreachable!("`start_of` builds a `Start`");
    };
    let rollback = Command::Rollback {
        order,
        authorization: Authorization {
            target: OLD,
            ..authorization
        },
        release: Release {
            id: 2,
            target: OLD,
            ..release
        },
    };
    cell.zone.phased(rollback).unwrap();
    let mut back = Seen::default();
    let mut landing: Vec<(usize, u32)> = Vec::new();
    for _ in 0..90 {
        let known = back.admitted.len();
        tick(&mut cell, shape, &mut back);
        for &(at, number) in &landing {
            if back.ticks == at + 1 {
                restart_in_place(&mut cell, number);
                let owner = cell.shard(number).owner.get();
                cell.fixture.digests.insert(owner, OLD);
            }
            if back.ticks == at + 4 {
                name_checkpoint(&mut cell, number);
            }
        }
        landing.extend(
            back.admitted[known..]
                .iter()
                .map(|&(_, number)| (back.ticks, number)),
        );
    }
    (forward, landing, back)
}

#[test]
fn the_loop_s_rollback_takes_the_host_of_the_build_back_beside_an_owner_that_serves_nothing_and_goes_on()
 {
    let done = Some((State::Done, None));
    let (_, landing, whole) = returned(Shape::Whole);
    assert_eq!((landing[0], landing.len()), ((1, CANARY), 2));
    assert_eq!(whole.last, done);
    for shape in [Shape::PairedOwnerStarting, Shape::PairedOwnerForeign] {
        let (forward, landing, back) = returned(shape);
        assert_eq!(
            forward.admitted,
            [(2, CANARY), (4, NEXT)],
            "{shape:?}: both run the build"
        );
        let bound = LANDING + 5 + PROGRESS_TICKS;
        assert_eq!(
            landing,
            [(1, NEXT), (bound - forward.ticks, CANARY)],
            "{shape:?}: the rollback ended {:?} beside shard 2, which no host serves",
            back.last
        );
        assert_eq!(back.last, done, "{shape:?}");
    }
}
