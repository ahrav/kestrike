//! In the production zone loop, host 2 owns canary shard 1 and is the standby of shard 2, whose owner, host 3,
//! has `Color(0)` and therefore stays on `OLD` during the `Color(2)` wave.

use super::*;
use crate::failover::rollout::tests::{Plant, changed, with_plant};

const CANARY: u32 = 1;
const PAIRED: u32 = 2;
const NEXT: u32 = 3;
const WAVE: Color = Color(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Whole,
    PairedOwnerWithdrawn,
    CanaryOwnerWithdrawn,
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
}

fn tick(cell: &mut Actuated, shape: Shape, seen: &mut Seen) {
    turn_as(cell, |owned| shape.edits(owned));
    let outcome = cell.zone.deployed().unwrap().clone();
    let admitted =
        (outcome.admitted.iter()).map(|action| (action.host.get(), action.shard.0.get()));
    seen.admitted.extend(admitted);
    seen.last = Some((outcome.state, outcome.reason));
}

fn rolled(shape: Shape) -> Seen {
    let mut cell = zone();
    cell.zone.phased(start_of(WAVE)).unwrap();
    let mut seen = Seen::default();
    tick(&mut cell, Shape::Whole, &mut seen);
    tick(&mut cell, Shape::Whole, &mut seen);
    assert_eq!(seen.admitted, [(2, CANARY)]);
    restart_in_place(&mut cell, CANARY);
    for _ in 0..3 {
        tick(&mut cell, shape, &mut seen);
    }
    name_checkpoint(&mut cell, CANARY);
    let mut next_at = None;
    for at in 0..30 {
        tick(&mut cell, shape, &mut seen);
        if next_at.is_none() && seen.admitted.contains(&(4, NEXT)) {
            next_at = Some(at);
        }
        if next_at.is_some_and(|next| at == next + 1) {
            restart_in_place(&mut cell, NEXT);
        }
        if next_at.is_some_and(|next| at == next + 4) {
            name_checkpoint(&mut cell, NEXT);
        }
    }
    seen
}

const HALTED: Option<(State, Option<Reason>)> = Some((State::Halted, Some(Reason::Withdrawal)));

#[test]
fn a_wave_of_the_loop_admits_no_restart_beside_an_unplanned_withdrawal_of_the_owner_its_restarted_host_stands_by_for()
 {
    let whole = rolled(Shape::Whole);
    assert_eq!(whole.admitted, [(2, CANARY), (4, NEXT)]);
    assert_eq!(whole.last, Some((State::Done, None)));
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
