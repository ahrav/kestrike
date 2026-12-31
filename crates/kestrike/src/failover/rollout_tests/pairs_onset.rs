//! The wave tests two changes to a shard for which the restarted host is standby: the shard's owner leaves
//! service at the recorded tenure, or the host's own standby entry leaves its report. Each case runs the
//! production gate over the fixture's reports.

use super::pairs::zone;
use super::*;
use crate::failover::report::Ended;

const TICK_US: u64 = 20;
const PROGRESS_TICKS: usize = 200;
const ALARM_TICKS: usize = 50;
const WINDOW_OF_THREE_TICKS_US: u64 = 3 * TICK_US;
const WINDOW_INSIDE_ONE_TICK_US: u64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Label,
    Starting,
    Unreported,
    Retiring,
    Flip,
    Silent,
    Unlisted,
}

impl Shape {
    pub(super) fn leaves(self, world: &mut World, at: Shard) {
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

    pub(super) fn returns(self, world: &mut World, at: Shard) {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    Paired,
    /// Host 2 takes the canary's standby assignment; all other `Paired` assignments stay the same.
    BareCanary,
    /// The first two hosts of each color stand by for every shard of the other color, in turn.
    Pool,
}

impl Layout {
    pub(super) fn zone(self, hosts: u64) -> World {
        let mut world = zone(hosts);
        let half = hosts / 2;
        for record in world.records.values_mut() {
            let own = u64::from(record.shard.get());
            let first = if own <= half { half + 1 } else { 1 };
            record.standby = match self {
                Self::Paired => record.standby,
                Self::BareCanary if record.standby == Some(host(1)) => Some(host(2)),
                Self::BareCanary => record.standby,
                Self::Pool => Some(host(first + own % 2)),
            };
        }
        world
    }
}

/// A restarted host's pairs change on the tick after the selected event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Onset {
    Landing,
    Release,
    Done,
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    hosts: u64,
    layout: Layout,
    onset: Onset,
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
    /// `lack` records the first tick whose view shows a changed pair and the number of restarts the gate admitted
    /// before that tick.
    lack: Option<(usize, usize)>,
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

fn stood_by(world: &World, standby: Host) -> Vec<Shard> {
    (world.records.values())
        .filter(|record| record.standby == Some(standby) && record.owner != standby)
        .map(|record| record.shard)
        .collect()
}

fn rolled_with(cell: Cell) -> (Rolled, Gate, World) {
    let mut world = cell.layout.zone(cell.hosts);
    let bounds = Bounds::new(1, 1, cell.window_us, 4_000, 1_000, 100, 0, u64::MAX).unwrap();
    let mut gate = Gate::new(bounds);
    gate.rebuild([], [], None, 0).unwrap();
    let mut commands = vec![start(A, release(1, NEW))];
    let mut landing: Vec<(usize, Action)> = Vec::new();
    let mut naming: Vec<(usize, (Shard, NamedCheckpoint))> = Vec::new();
    let mut leaving: Vec<(usize, Shard)> = Vec::new();
    let mut returning: Vec<(usize, Shard)> = Vec::new();
    let mut downing: Vec<(usize, Action)> = Vec::new();
    let mut awaited: Vec<Action> = Vec::new();
    let mut out = BTreeSet::new();
    let (mut landed, mut held) = (0, 0);
    let mut rolled = Rolled {
        admitted: 0,
        lack: None,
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
        for action in due(&mut downing, now) {
            Shape::Starting.leaves(&mut world, action.shard.0);
            world.unlisted.extend(stood_by(&world, action.host));
        }
        for at in due(&mut returning, now) {
            cell.shape.unwrap().returns(&mut world, at);
        }
        for at in due(&mut leaving, now) {
            cell.shape.unwrap().leaves(&mut world, at);
            out.insert(at);
            rolled.lack.get_or_insert((now, rolled.admitted));
            returning.extend(cell.lasts.map(|lasts| (now + lasts, at)));
        }
        for action in due(&mut landing, now) {
            world.complete(&action);
            if cell.down {
                let back = stood_by(&world, action.host);
                world.unlisted.retain(|at| !back.contains(at));
            }
            landed += 1;
            let at = action.shard.0;
            if cell.named > 0 {
                let record = world.records.get_mut(&at).unwrap();
                let named = record.checkpoint.take().unwrap();
                naming.push((now + cell.named, (at, named)));
            }
            let faulted = cell.shape.is_some() && (cell.each || landed == 1);
            awaited.extend(faulted.then_some(action));
        }
        for (at, named) in due(&mut naming, now) {
            world.records.get_mut(&at).unwrap().checkpoint = Some(named);
        }
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        let first_done = outcome.state == State::Done && rolled.done.is_empty();
        let (changing, waiting): (Vec<_>, Vec<_>) =
            awaited.into_iter().partition(|action| match cell.onset {
                Onset::Landing => true,
                Onset::Release => gate.unreleased().all(|held| held.id != action.id),
                Onset::Done => first_done,
            });
        awaited = waiting;
        for action in changing {
            let pairs = stood_by(&world, action.host);
            leaving.extend(pairs.into_iter().map(|at| (now + 1, at)));
        }
        rolled.admitted += outcome.admitted.len();
        landing.extend((outcome.admitted.iter()).map(|action| (now + cell.flight, *action)));
        let flying = (outcome.admitted.iter()).filter(|_| cell.down && cell.flight > 1);
        downing.extend(flying.map(|action| (now + 1, *action)));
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
    layout: Layout::Paired,
    onset: Onset::Landing,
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

fn unheld(cell: Cell) -> usize {
    (cell.window_us / TICK_US) as usize + 1
}

fn beside(cell: Cell, shape: Shape) -> Rolled {
    rolled(Cell {
        shape: Some(shape),
        ..cell
    })
}

fn beyond_a_label(cell: Cell, shapes: &[Shape], restarts: usize, beyond: usize) {
    for hosts in [8, 96] {
        let cell = Cell { hosts, ..cell };
        let label = beside(cell, Shape::Label);
        assert_eq!((label.admitted, label.last), (restarts, HALTED), "{hosts}");
        for &shape in shapes {
            let read = beside(cell, shape);
            assert_eq!(
                read.admitted,
                label.admitted + beyond,
                "{hosts} hosts, {shape:?}: the gate ended {:?} with {} shards that no host serves; beside a \
                 withdrawal label it ended {:?}",
                read.last,
                read.unserved,
                label.last
            );
        }
    }
}

#[test]
fn beside_an_owner_that_starts_again_without_end_behind_the_release_a_wave_admits_the_restarts_of_one_window_beyond_a_withdrawal_label()
 {
    let shapes = [Shape::Starting, Shape::Unreported];
    beyond_a_label(BEHIND_THE_RELEASE, &shapes, 2, 1);
}

#[test]
fn a_restart_that_lands_behind_its_observation_window_is_not_released_into_a_wave_beside_an_owner_that_starts_again_without_end()
 {
    let shapes = [Shape::Starting, Shape::Unreported];
    beyond_a_label(LANDS_BEHIND_THE_WINDOW, &shapes, 2, 0);
}

#[test]
fn beside_a_pair_whose_row_reads_a_retirement_request_and_whose_owner_serves_nothing_a_wave_admits_the_restarts_of_one_window_beyond_a_withdrawal_label()
 {
    let shapes = [Shape::Retiring, Shape::Flip];
    beyond_a_label(INSIDE_THE_WINDOW, &shapes, 1, 1);
    beyond_a_label(BEHIND_THE_RELEASE, &shapes, 2, 1);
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
        let from = 3 + unheld(INSIDE_THE_WINDOW);
        let held = Some((from, Reason::OwnerNotServing));
        assert_eq!((read.held, read.last), (held, UNVERIFIED), "{shape:?}");
        assert_eq!(read.held_ticks, read.ticks - from, "{shape:?}");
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
        let held = Some((fault + unheld(cell), Reason::OwnerNotServing));
        assert_eq!(read.held, held, "{shape:?}");
        assert_eq!(read.alarm, Some(evidence + ALARM_TICKS), "{shape:?}");
    }
}

const DONE: Read = (State::Done, None);

#[test]
fn a_healthy_zone_holds_for_no_restart_of_its_own_and_rolls_in_the_ticks_it_takes_with_the_hold_unread()
 {
    for hosts in [8, 24, 40, 96] {
        for (flight, down) in [(1, false), (3, true)] {
            for layout in [Layout::Paired, Layout::BareCanary, Layout::Pool] {
                let cell = Cell {
                    hosts,
                    layout,
                    flight,
                    down,
                    ..BEHIND_THE_RELEASE
                };
                let read = rolled(cell);
                let restarts = hosts as usize;
                let name = format!(
                    "{hosts} hosts, {layout:?}, a restart lands {flight} ticks behind its admission"
                );
                assert_eq!(
                    (read.admitted, &read.done[..], read.last),
                    (restarts, &[A, B][..], DONE),
                    "{name}"
                );
                assert_eq!(
                    (read.held_ticks, read.ticks),
                    (0, restarts * flight + 2),
                    "{name}: a host that the gate itself restarts holds nothing on either side of a pair"
                );
                let unread = with_plant(Plant::PairHoldUnread, || rolled(cell));
                assert!(!changed(), "{name}");
                assert_eq!(unread, read, "{name}");
            }
        }
    }
}

#[test]
fn an_owner_s_own_restart_behind_the_release_holds_the_wave_from_one_window_on_for_its_ticks_alone_and_the_wave_then_goes_on_by_itself()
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
            let from = 3 + unheld(cell);
            let ticks = lasts - unheld(cell);
            let held = (ticks > 0).then_some((from, Reason::OwnerNotServing));
            assert_eq!(read.held, held, "{name}");
            assert_eq!(
                (read.held_ticks, read.ticks),
                (ticks, restarts + 2 + ticks),
                "{name}"
            );
            let alarm = (ticks > ALARM_TICKS).then_some(from + ALARM_TICKS);
            assert_eq!(read.alarm, alarm, "{name}");
        }
    }
}

#[test]
fn an_owner_s_restart_of_two_ticks_behind_every_restart_costs_the_wave_one_held_tick_a_restart() {
    let cell = Cell {
        lasts: Some(2),
        ..BEHIND_THE_RELEASE
    };
    let read = beside(cell, Shape::Starting);
    assert_eq!((read.admitted, &read.done[..]), (8, &[A, B][..]));
    assert_eq!((read.held_ticks, read.ticks, read.alarm), (7, 17, None));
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

const WAITLESS: Read = (State::Held, Some(Reason::Enrolling));

#[test]
fn beside_a_restarted_host_without_its_standby_entry_a_wave_admits_the_restarts_of_one_window() {
    let window = (WINDOW_OF_THREE_TICKS_US / TICK_US) as usize;
    let zones: Vec<_> = [8, 24, 96]
        .into_iter()
        .flat_map(|hosts| {
            [Layout::Paired, Layout::BareCanary, Layout::Pool].map(|layout| (hosts, layout))
        })
        .collect();
    let released = crate::failover::sim::on_threads(zones.len(), |at| {
        let (hosts, layout) = zones[at];
        let mut released = 0;
        for flight in [1, 2, 5] {
            for onset in [Onset::Landing, Onset::Release, Onset::Done] {
                let cell = Cell {
                    hosts,
                    layout,
                    onset,
                    flight,
                    ..INSIDE_THE_WINDOW
                };
                let read = beside(cell, Shape::Unlisted);
                let name = format!(
                    "{hosts} hosts, {layout:?}, a restart lands {flight} ticks behind its admission, {onset:?}"
                );
                let (lack, before) = read.lack.unwrap();
                let unreleased = onset == Onset::Landing && flight < window;
                let beyond = usize::from(onset != Onset::Done && !unreleased && flight <= window);
                assert_eq!(
                    read.admitted,
                    before + beyond,
                    "{name}: the gate ended {:?} with {} shards whose standby does not wait",
                    read.last,
                    read.unserved
                );
                let paired = match layout {
                    Layout::BareCanary => 2,
                    _ => 1,
                };
                let restarts = match onset {
                    Onset::Done => hosts as usize / 2,
                    _ if unreleased => paired,
                    _ => paired + 1 + beyond,
                };
                let from = match onset {
                    Onset::Done => lack,
                    _ => lack + unheld(cell),
                };
                assert_eq!(read.admitted, restarts, "{name}");
                let (last, held) = match unreleased {
                    true => (UNVERIFIED, None),
                    false => (WAITLESS, Some((from, Reason::Enrolling))),
                };
                assert_eq!((read.last, read.held), (last, held), "{name}");
                if !unreleased {
                    assert_eq!(read.alarm, Some(from + ALARM_TICKS), "{name}");
                    released += 1;
                }
            }
        }
        released
    });
    assert_eq!(released.into_iter().sum::<usize>(), 63);
}

#[test]
fn a_first_color_s_host_whose_standby_entry_leaves_behind_the_color_s_done_holds_the_second_color_from_one_window_on()
 {
    for hosts in [8, 96] {
        for layout in [Layout::Paired, Layout::Pool] {
            let cell = Cell {
                hosts,
                layout,
                onset: Onset::Done,
                each: false,
                ..BEHIND_THE_RELEASE
            };
            let read = beside(cell, Shape::Unlisted);
            let name = format!("{hosts} hosts, {layout:?}");
            let (lack, before) = read.lack.unwrap();
            assert_eq!(
                (read.admitted, before),
                (hosts as usize / 2 + 1, hosts as usize / 2),
                "{name}: the gate ended {:?}",
                read.last
            );
            assert_eq!((&read.done[..], read.last), (&[A][..], WAITLESS), "{name}");
            let from = lack + unheld(cell);
            assert_eq!(read.held, Some((from, Reason::Enrolling)), "{name}");
        }
    }
}

#[test]
fn a_standby_entry_that_leaves_behind_the_release_holds_the_wave_from_one_window_on_for_its_ticks_alone_and_the_wave_then_goes_on_by_itself()
 {
    for hosts in [8, 96] {
        for lasts in [1, 5, 50, 250] {
            let cell = Cell {
                hosts,
                each: false,
                lasts: Some(lasts),
                ..BEHIND_THE_RELEASE
            };
            let read = beside(cell, Shape::Unlisted);
            let restarts = hosts as usize;
            let name = format!("{hosts} hosts, the standby waits again {lasts} ticks later");
            assert_eq!(
                (read.admitted, &read.done[..], read.last),
                (restarts, &[A, B][..], DONE),
                "{name}"
            );
            let from = 3 + unheld(cell);
            let ticks = lasts - unheld(cell);
            let held = (ticks > 0).then_some((from, Reason::Enrolling));
            assert_eq!(read.held, held, "{name}");
            assert_eq!(
                (read.held_ticks, read.ticks),
                (ticks, restarts + 2 + ticks),
                "{name}"
            );
            let alarm = (ticks > ALARM_TICKS).then_some(from + ALARM_TICKS);
            assert_eq!(read.alarm, alarm, "{name}");
        }
    }
}

#[test]
fn a_pair_that_is_short_on_both_sides_holds_the_wave_with_the_owner_s_reason() {
    let cell = Cell {
        shape: Some(Shape::Unlisted),
        each: false,
        ..BEHIND_THE_RELEASE
    };
    let (read, mut gate, mut world) = rolled_with(cell);
    assert_eq!((read.admitted, read.last), (3, WAITLESS));
    let pair = shard(5);
    assert_eq!(world.records[&pair].standby, Some(host(1)));
    assert_eq!(world.unlisted, [pair]);
    world.later(TICK_US);
    Shape::Starting.leaves(&mut world, pair);
    let first = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((first.state, first.reason), WAITLESS);
    world.later(TICK_US);
    let both = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((both.state, both.reason), OWNERLESS);
}
