//! The wave tests the gate when a restarted host's pair owner leaves service at the recorded tenure. Each case
//! runs the production gate over the fixture's reports, on the zones of `pairs::zone`.

use super::pairs::zone;
use super::*;
use crate::failover::report::Ended;

const TICK_US: u64 = 20;
const PROGRESS_TICKS: usize = 200;
const ALARM_TICKS: usize = 50;
const WINDOW_OF_THREE_TICKS_US: u64 = 3 * TICK_US;
const WINDOW_INSIDE_ONE_TICK_US: u64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Label,
    Starting,
    Unreported,
    Retiring,
    Flip,
    Silent,
    Unlisted,
}

impl Shape {
    fn leaves(self, world: &mut World, at: Shard) {
        let retirement = (
            ShardState::RetirementRequested,
            Some(Blocker::RetirementRequested),
        );
        let owner = world.records[&at].owner;
        let entry = world.entries.get_mut(&at).unwrap();
        match self {
            Self::Label => {
                entry.withdrawal = Some(Withdrawal::Conflict);
                entry.serving = Some(Serving::Withdrawn);
            }
            Self::Starting => {
                *entry = VolumeEntry {
                    volume: entry.volume,
                    shard: at,
                    role: None,
                    phase: Some(Phase::Starting),
                    ended: Some(Ended::Rerun),
                    ..bare("vol-0a", RecordedRole::Owner)
                };
            }
            Self::Unreported => world.unreported.push(at),
            Self::Retiring => {
                entry.metadata = Some(Metadata::ForeignFormat);
                entry.serving = Some(Serving::Recovering);
                world.states.insert(at, retirement);
            }
            Self::Flip => {
                entry.withdrawal = Some(Withdrawal::Report);
                entry.serving = Some(Serving::Withdrawn);
                entry.flip = true;
                world.states.insert(at, retirement);
            }
            Self::Silent => world.hosts.get_mut(&owner).unwrap().fresh = false,
            Self::Unlisted => world.unlisted.push(at),
        }
    }

    fn returns(self, world: &mut World, at: Shard) {
        let record = world.records.get_mut(&at).unwrap();
        match self {
            Self::Silent => world.hosts.get_mut(&record.owner).unwrap().fresh = true,
            Self::Unlisted => world.unlisted.retain(|listed| *listed != at),
            _ => {
                record.attempts += 1;
                let record = *record;
                world.entries.insert(at, serving_entry(&record));
                world.unreported.retain(|listed| *listed != at);
                world.states.insert(at, (ShardState::Protected, None));
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    hosts: u64,
    window_us: u64,
    flight: usize,
    named: usize,
    shape: Option<Shape>,
    each: bool,
    lasts: Option<usize>,
    down: bool,
}

type Read = (State, Option<Reason>);

#[derive(Debug, PartialEq, Eq)]
struct Rolled {
    admitted: usize,
    unserved: usize,
    done: Vec<Color>,
    last: Read,
    held: Option<(usize, Reason)>,
    alarm: Option<usize>,
    held_ticks: usize,
    ticks: usize,
}

fn due<T>(queue: &mut Vec<(usize, T)>, now: usize) -> Vec<T> {
    let (ready, later): (Vec<_>, Vec<_>) = std::mem::take(queue)
        .into_iter()
        .partition(|(at, _)| *at <= now);
    *queue = later;
    ready.into_iter().map(|(_, item)| item).collect()
}

fn rolled(cell: Cell) -> Rolled {
    rolled_with(cell).0
}

fn rolled_with(cell: Cell) -> (Rolled, Gate, World) {
    let mut world = zone(cell.hosts);
    let bounds = Bounds::new(1, 1, cell.window_us, 4_000, 1_000, 100, 0, u64::MAX).unwrap();
    let mut gate = Gate::new(bounds);
    gate.rebuild([], [], None, 0).unwrap();
    let mut commands = vec![start(A, release(1, NEW))];
    let mut landing: Vec<(usize, Action)> = Vec::new();
    let mut naming: Vec<(usize, (Shard, NamedCheckpoint))> = Vec::new();
    let mut leaving: Vec<(usize, Shard)> = Vec::new();
    let mut returning: Vec<(usize, Shard)> = Vec::new();
    let mut downing: Vec<(usize, Shard)> = Vec::new();
    let mut out = BTreeSet::new();
    let (mut landed, mut held) = (0, 0);
    let mut rolled = Rolled {
        admitted: 0,
        unserved: 0,
        done: Vec::new(),
        last: (State::Idle, None),
        held: None,
        alarm: None,
        held_ticks: 0,
        ticks: 0,
    };
    while rolled.ticks < 12 * world.hosts.len() + 3 * PROGRESS_TICKS {
        rolled.ticks += 1;
        let now = rolled.ticks;
        world.later(TICK_US);
        for at in due(&mut downing, now) {
            Shape::Starting.leaves(&mut world, at);
        }
        for at in due(&mut returning, now) {
            cell.shape.unwrap().returns(&mut world, at);
        }
        for at in due(&mut leaving, now) {
            cell.shape.unwrap().leaves(&mut world, at);
            out.insert(at);
            returning.extend(cell.lasts.map(|lasts| (now + lasts, at)));
        }
        for action in due(&mut landing, now) {
            world.complete(&action);
            landed += 1;
            let at = action.shard.0;
            if cell.named > 0 {
                let record = world.records.get_mut(&at).unwrap();
                let named = record.checkpoint.take().unwrap();
                naming.push((now + cell.named, (at, named)));
            }
            let faulted = cell.shape.is_some() && (cell.each || landed == 1);
            let pair = (world.records.values()).find(|record| record.standby == Some(action.host));
            leaving.extend(
                pair.filter(|_| faulted)
                    .map(|record| (now + 1, record.shard)),
            );
        }
        for (at, named) in due(&mut naming, now) {
            world.records.get_mut(&at).unwrap().checkpoint = Some(named);
        }
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        rolled.admitted += outcome.admitted.len();
        landing.extend((outcome.admitted.iter()).map(|action| (now + cell.flight, *action)));
        let flying = (outcome.admitted.iter()).filter(|_| cell.down && cell.flight > 1);
        downing.extend(flying.map(|action| (now + 1, action.shard.0)));
        rolled.last = (outcome.state, outcome.reason);
        held = match outcome.state {
            State::Held => held + 1,
            _ => 0,
        };
        if let (State::Held, Some(reason)) = rolled.last {
            rolled.held.get_or_insert((now, reason));
            rolled.held_ticks += 1;
        }
        if outcome.hold_alarm {
            rolled.alarm.get_or_insert(now);
        }
        match outcome.state {
            State::Halted => break,
            State::Held if held > PROGRESS_TICKS + ALARM_TICKS => break,
            State::Done if rolled.done.is_empty() => {
                rolled.done.push(A);
                commands.push(start(B, release(1, NEW)));
            }
            State::Done => {
                rolled.done.push(B);
                break;
            }
            _ => {}
        }
    }
    rolled.unserved = out.len();
    (rolled, gate, world)
}

const HALTED: Read = (State::Halted, Some(Reason::Withdrawal));
const UNVERIFIED: Read = (State::Halted, Some(Reason::ProgressUnverified));
const OWNERLESS: Read = (State::Held, Some(Reason::OwnerNotServing));

const BEHIND_THE_RELEASE: Cell = Cell {
    hosts: 8,
    window_us: WINDOW_INSIDE_ONE_TICK_US,
    flight: 1,
    named: 0,
    shape: None,
    each: true,
    lasts: None,
    down: false,
};
const INSIDE_THE_WINDOW: Cell = Cell {
    window_us: WINDOW_OF_THREE_TICKS_US,
    ..BEHIND_THE_RELEASE
};
const LANDS_BEHIND_THE_WINDOW: Cell = Cell {
    flight: 5,
    ..INSIDE_THE_WINDOW
};

fn beside(cell: Cell, shape: Shape) -> Rolled {
    rolled(Cell {
        shape: Some(shape),
        ..cell
    })
}

fn as_beside_a_label(cell: Cell, shapes: &[Shape], restarts: usize) {
    for hosts in [8, 96] {
        let cell = Cell { hosts, ..cell };
        let label = beside(cell, Shape::Label);
        assert_eq!((label.admitted, label.last), (restarts, HALTED), "{hosts}");
        for &shape in shapes {
            let read = beside(cell, shape);
            assert_eq!(
                read.admitted, label.admitted,
                "{hosts} hosts, {shape:?}: the gate ended {:?} with {} shards that no host serves; beside a \
                 withdrawal label it ended {:?}",
                read.last, read.unserved, label.last
            );
        }
    }
}

#[test]
fn a_wave_admits_no_more_restarts_beside_an_owner_that_starts_again_without_end_behind_the_release_than_beside_a_withdrawal_label()
 {
    let shapes = [Shape::Starting, Shape::Unreported];
    as_beside_a_label(BEHIND_THE_RELEASE, &shapes, 2);
}

#[test]
fn a_restart_that_lands_behind_its_observation_window_is_not_released_into_a_wave_beside_an_owner_that_starts_again_without_end()
 {
    let shapes = [Shape::Starting, Shape::Unreported];
    as_beside_a_label(LANDS_BEHIND_THE_WINDOW, &shapes, 2);
}

#[test]
fn a_wave_admits_no_more_restarts_beside_a_pair_whose_row_reads_a_retirement_request_and_whose_owner_serves_nothing_than_beside_a_withdrawal_label()
 {
    as_beside_a_label(INSIDE_THE_WINDOW, &[Shape::Retiring, Shape::Flip], 1);
    as_beside_a_label(BEHIND_THE_RELEASE, &[Shape::Retiring, Shape::Flip], 2);
}

#[test]
fn control_an_owner_that_starts_again_without_end_one_tick_behind_a_restart_that_lands_inside_the_window_stops_the_wave_at_the_canary()
 {
    for hosts in [8, 96] {
        for shape in [Shape::Starting, Shape::Unreported] {
            let cell = Cell {
                hosts,
                ..INSIDE_THE_WINDOW
            };
            let read = beside(cell, shape);
            assert_eq!(
                (read.admitted, read.unserved, read.last),
                (1, 1, UNVERIFIED),
                "{hosts} hosts, {shape:?}"
            );
        }
    }
}

#[test]
fn a_restart_short_of_its_basic_evidence_holds_the_wave_beside_an_owner_that_starts_again_without_end_until_its_progress_bound()
 {
    for shape in [Shape::Starting, Shape::Unreported] {
        let read = beside(INSIDE_THE_WINDOW, shape);
        let fault = 3;
        let held = Some((fault, Reason::OwnerNotServing));
        assert_eq!((read.held, read.last), (held, UNVERIFIED), "{shape:?}");
        assert_eq!(read.held_ticks, read.ticks - fault, "{shape:?}");
    }
}
#[test]
fn a_canary_between_its_basic_and_its_full_evidence_holds_with_the_alarm_beside_an_owner_that_starts_again_without_end()
 {
    let cell = Cell {
        named: 3,
        ..BEHIND_THE_RELEASE
    };
    for shape in [Shape::Starting, Shape::Unreported] {
        let read = beside(cell, shape);
        assert_eq!(
            (read.admitted, read.unserved, read.last),
            (1, 1, OWNERLESS),
            "{shape:?}"
        );
        let (evidence, fault) = (2, 3);
        let held = Some((fault, Reason::OwnerNotServing));
        assert_eq!(read.held, held, "{shape:?}");
        assert_eq!(read.alarm, Some(evidence + ALARM_TICKS), "{shape:?}");
    }
}

const DONE: Read = (State::Done, None);

#[test]
fn a_healthy_zone_holds_for_no_restart_of_its_own_and_rolls_in_the_ticks_it_takes_with_the_hold_unread()
 {
    for hosts in [8, 24, 96] {
        for (flight, down) in [(1, false), (3, true)] {
            let cell = Cell {
                hosts,
                flight,
                down,
                ..BEHIND_THE_RELEASE
            };
            let read = rolled(cell);
            let restarts = hosts as usize;
            let name =
                format!("{hosts} hosts, a restart lands {flight} ticks behind its admission");
            assert_eq!(
                (read.admitted, &read.done[..], read.last),
                (restarts, &[A, B][..], DONE),
                "{name}"
            );
            assert_eq!(
                (read.held_ticks, read.ticks),
                (0, restarts * flight + 2),
                "{name}: the owner of a pair that the gate itself restarts holds nothing"
            );
            let unread = with_plant(Plant::PairHoldUnread, || rolled(cell));
            assert!(!changed(), "{name}");
            assert_eq!(unread, read, "{name}");
        }
    }
}

#[test]
fn an_owner_s_own_restart_behind_the_release_holds_the_wave_for_its_ticks_alone_and_the_wave_then_goes_on_by_itself()
 {
    for hosts in [8, 96] {
        for lasts in [1, 5, 50, 250] {
            let cell = Cell {
                hosts,
                each: false,
                lasts: Some(lasts),
                ..BEHIND_THE_RELEASE
            };
            let read = beside(cell, Shape::Starting);
            let restarts = hosts as usize;
            let name = format!("{hosts} hosts, the owner serves again {lasts} ticks later");
            assert_eq!(
                (read.admitted, &read.done[..], read.last),
                (restarts, &[A, B][..], DONE),
                "{name}"
            );
            let fault = 3;
            let held = Some((fault, Reason::OwnerNotServing));
            assert_eq!(read.held, held, "{name}");
            assert_eq!(
                (read.held_ticks, read.ticks),
                (lasts, restarts + 2 + lasts),
                "{name}"
            );
            let alarm = (lasts > ALARM_TICKS).then_some(fault + ALARM_TICKS);
            assert_eq!(read.alarm, alarm, "{name}");
        }
    }
}

#[test]
fn an_owner_s_restart_of_one_tick_behind_every_restart_costs_the_wave_one_held_tick_a_restart() {
    let cell = Cell {
        lasts: Some(1),
        ..BEHIND_THE_RELEASE
    };
    let read = beside(cell, Shape::Starting);
    assert_eq!((read.admitted, &read.done[..]), (8, &[A, B][..]));
    assert_eq!((read.held_ticks, read.ticks, read.alarm), (8, 18, None));
}

#[test]
fn a_pair_whose_owner_s_report_is_stale_holds_the_wave_stale_until_the_report_is_fresh() {
    let cell = Cell {
        each: false,
        lasts: Some(5),
        ..BEHIND_THE_RELEASE
    };
    let read = beside(cell, Shape::Silent);
    assert_eq!((read.admitted, &read.done[..]), (8, &[A, B][..]));
    assert_eq!(read.held, Some((3, Reason::Stale)));
    assert_eq!((read.held_ticks, read.ticks), (5, 15));
}

#[test]
fn a_finished_release_holds_for_no_owner_that_leaves_service() {
    let (read, mut gate, mut world) = rolled_with(BEHIND_THE_RELEASE);
    assert_eq!((&read.done[..], read.last), (&[A, B][..], DONE));
    world.later(TICK_US);
    Shape::Starting.leaves(&mut world, shard(5));
    let after = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (after.state, after.reason, after.hold_alarm),
        (State::Done, None, false)
    );
}
