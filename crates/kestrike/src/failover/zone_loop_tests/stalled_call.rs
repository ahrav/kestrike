use crate::failover::attachments::InstanceId;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{EventKind, Host, VolumeId};
use crate::failover::sim::host;
use crate::failover::zone_loop::actuate::{Discard, Outcome, Reason, Verdict};
use crate::failover::zone_loop::evidence::StatusCheck;
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::sources::{Attacher, Elapsed};

use super::actuate::{After, Cell, Faults, Hook, Loop};
use super::config::config_of;
use super::directory::instance;
use super::observe::{S, volume};
use super::world::{AttachFault, DetachFault, Event};

const TICK_US: u64 = 10 * S;

struct Pair {
    cell: Cell,
    other: Loop,
    other_faults: Faults,
}

impl Pair {
    fn new(cell: Cell) -> Self {
        let faults = Faults::default();
        let hook = Hook::default();
        let after = After::default();
        let other = Cell::open(&cell.fixture, &faults, &hook, &after, &cell.bounds);
        Self {
            cell,
            other,
            other_faults: faults,
        }
    }

    fn swap(&mut self) {
        std::mem::swap(&mut self.cell.zone, &mut self.other);
        std::mem::swap(&mut self.cell.faults, &mut self.other_faults);
    }
}

fn kind_of(cell: &Cell, host: Host) -> Option<EventKind> {
    cell.volume(1).latest(host).map(|(_, event)| event.kind)
}

fn shown(cell: &Cell, host: Host) -> bool {
    let name = instance(host.get()).as_str().to_owned();
    cell.listed(1).contains(&name)
}

fn detach_calls(cell: &Cell) -> Vec<(VolumeId, InstanceId)> {
    let events = cell.fixture.world.events();
    let calls = events.iter().filter_map(|event| match *event {
        Event::Detach(volume, instance) => Some((volume, instance)),
        _ => None,
    });
    calls.collect()
}

fn attaching(steps: &[Step]) -> Option<Host> {
    steps.iter().find_map(|step| match *step {
        Step::Attach { host, .. } => Some(host),
        _ => None,
    })
}

fn detaching(steps: &[Step]) -> Option<Host> {
    steps.iter().find_map(|step| match *step {
        Step::Detach { host, .. } => Some(host),
        _ => None,
    })
}

fn check_of(cell: &mut Cell, n: u64, check: StatusCheck) {
    let mut found = cell.fixture.world.instances.iter_mut();
    let listed = found.find(|listed| listed.instance == instance(n)).unwrap();
    listed.system_check = check;
}

fn impair(cell: &mut Cell, n: u64) {
    check_of(cell, n, StatusCheck::Impaired);
    cell.silent.push(n);
}

fn recover(cell: &mut Cell, n: u64) {
    check_of(cell, n, StatusCheck::Ok);
    cell.silent.retain(|silent| *silent != n);
}

fn cell_of(hosts: u64, settle_us: u64) -> Cell {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    config.detach_settle_us = settle_us;
    Cell::with(hosts, 1, true, config.validate().unwrap())
}

fn both(pair: &mut Pair) {
    pair.swap();
    let survey = pair.cell.survey();
    pair.cell.actuate(&survey);
    pair.swap();
    let survey = pair.cell.survey();
    pair.cell.actuate(&survey);
    pair.cell.after_actuate();
}

fn until(cell: &mut Cell, ticks: usize, done: impl Fn(&Cell) -> bool) {
    for _ in 0..ticks {
        cell.tick();
        if done(cell) {
            return;
        }
    }
    panic!("no fixpoint within {ticks} ticks");
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Call {
    Attach,
    Detach,
}

impl Call {
    fn due(self, steps: &[Step]) -> Option<Host> {
        match self {
            Self::Attach => attaching(steps),
            Self::Detach => detaching(steps),
        }
    }

    fn sent(self, cell: &Cell) -> Vec<(VolumeId, InstanceId)> {
        match self {
            Self::Attach => cell.attach_calls(),
            Self::Detach => detach_calls(cell),
        }
    }

    fn verdict(self, outcomes: &[Outcome]) -> Option<Verdict> {
        let step = outcomes.iter().find(|outcome| {
            matches!(
                (self, outcome.step),
                (Self::Attach, Step::Attach { .. }) | (Self::Detach, Step::Detach { .. })
            )
        });
        step.map(|outcome| outcome.verdict)
    }

    fn hold_reply(self, cell: &mut Cell) {
        let faults = &mut cell.fixture.world.faults;
        match self {
            Self::Attach => (faults.attach).push_back(AttachFault::Unknown { attached: false }),
            Self::Detach => (faults.detach).push_back(DetachFault::Unknown { detached: false }),
        }
    }

    fn drop_reply(self, cell: &mut Cell) {
        let faults = &mut cell.fixture.world.faults;
        match self {
            Self::Attach => drop(faults.attach.pop_back()),
            Self::Detach => drop(faults.detach.pop_back()),
        }
    }
}

struct Held {
    host: Host,
    request: Option<(VolumeId, InstanceId)>,
    verdict: Verdict,
    at_us: u64,
}

fn hold(pair: &mut Pair, call: Call, rounds: usize, stall_us: Option<u64>) -> Held {
    for _ in 0..rounds {
        let at_us = pair.cell.now_us;
        pair.swap();
        let survey = pair.cell.survey();
        let planned = call.due(&survey.plan().steps);
        let before = call.sent(&pair.cell).len();
        if planned.is_some() {
            call.hold_reply(&mut pair.cell);
            pair.cell.stall_us = stall_us;
        }
        let outcomes = pair.cell.actuate(&survey);
        pair.cell.stall_us = Some(0);
        let request = call.sent(&pair.cell).get(before).copied();
        if planned.is_some() && request.is_none() {
            call.drop_reply(&mut pair.cell);
        }
        pair.swap();
        let verdict = call.verdict(&outcomes);
        let refused = verdict == Some(Verdict::Wait(Reason::Overrun));
        if let (Some(host), true) = (planned, request.is_some() || refused) {
            return Held {
                host,
                request,
                verdict: verdict.unwrap(),
                at_us,
            };
        }
        let survey = pair.cell.survey();
        if call == Call::Detach || attaching(&survey.plan().steps).is_none() {
            pair.cell.actuate(&survey);
        }
        pair.cell.after_actuate();
    }
    panic!("no {call:?} step reached its spend within {rounds} rounds");
}

fn land(cell: &mut Cell, call: Call, held: &Held) -> usize {
    let Some((on, bound)) = held.request else {
        return 0;
    };
    let world = &mut cell.fixture.world;
    let before = world.breaks.len();
    match call {
        Call::Attach => {
            world.faults.attach.clear();
            let _ = Attacher::attach(world, on, bound);
        }
        Call::Detach => drop(world.detached(on, bound)),
    }
    world.breaks.len() - before
}

fn judged(cell: &mut Cell, call: Call, held: &Held, stall_us: Option<u64>) -> u64 {
    let landed = land(cell, call, held);
    let breaks = &cell.fixture.world.breaks;
    assert_eq!(landed, 0, "{breaks:?}");
    assert!(breaks.is_empty(), "{breaks:?}");
    assert!(cell.breaks.is_empty(), "{:?}", cell.breaks);
    let early = cell.fixture.early.borrow();
    assert!(early.is_empty(), "{early:?}");
    let sends = stall_us.is_some_and(|stall_us| stall_us < TICK_US);
    assert_eq!(held.request.is_some(), sends, "{call:?} {stall_us:?}");
    if !sends {
        assert_eq!(held.verdict, Verdict::Wait(Reason::Overrun));
    }
    cell.now_us - held.at_us
}

fn exact(row: impl Fn(u64) -> u64) {
    let stop_us = row(TICK_US);
    assert!(stop_us >= 2 * TICK_US);
    assert_eq!(row(stop_us), stop_us);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Peer {
    Older,
    Started,
}

fn stuck_row(settle_us: u64, peer: Peer, wanted: EventKind, stop_us: u64) -> u64 {
    let mut pair = Pair::new(cell_of(6, settle_us));
    let held = hold(&mut pair, Call::Attach, 40, Some(stop_us));
    if peer == Peer::Started {
        pair.cell.restart();
    }
    let refused = vec![AttachFault::Refuse; 8];
    pair.cell.fixture.world.faults.attach.extend(refused);
    until(&mut pair.cell, 400, |cell| {
        kind_of(cell, held.host) == Some(wanted)
    });
    let stop = judged(&mut pair.cell, Call::Attach, &held, Some(stop_us));
    println!(
        "row: attach stuck settle {} s peer {peer:?} at {wanted:?} stop {} s",
        settle_us / S,
        stop / S
    );
    stop
}

#[test]
fn an_attach_stopped_ahead_of_its_spend_lands_behind_no_end_or_gone_mark_of_a_stuck_entry() {
    for settle_us in [300 * S, 140 * S] {
        for peer in [Peer::Older, Peer::Started] {
            for wanted in [EventKind::Ended, EventKind::Gone] {
                exact(|stop_us| stuck_row(settle_us, peer, wanted, stop_us));
            }
        }
    }
}

fn replaced_row(settle_us: u64, stop_us: u64) -> u64 {
    let mut pair = Pair::new(cell_of(6, settle_us));
    let held = hold(&mut pair, Call::Attach, 40, Some(stop_us));
    let host = held.host;
    until(&mut pair.cell, 40, |cell| {
        cell.shard(1).standby == Some(host)
    });
    assert!(shown(&pair.cell, host));
    impair(&mut pair.cell, host.get());
    until(&mut pair.cell, 400, |cell| {
        kind_of(cell, host) == Some(EventKind::Gone)
    });
    assert!(!shown(&pair.cell, host));
    recover(&mut pair.cell, host.get());
    let stop = judged(&mut pair.cell, Call::Attach, &held, Some(stop_us));
    println!(
        "row: attach replaced settle {} s stop {} s",
        settle_us / S,
        stop / S
    );
    stop
}

#[test]
fn an_attach_stopped_ahead_of_its_spend_lands_behind_no_gone_mark_of_a_replaced_standby() {
    for settle_us in [300 * S, 140 * S] {
        exact(|stop_us| replaced_row(settle_us, stop_us));
    }
}

fn named(hosts: u64, settle_us: u64) -> (Pair, Host) {
    let mut pair = Pair::new(cell_of(hosts, settle_us));
    for _ in 0..40 {
        if pair.cell.shard(1).standby.is_some() {
            break;
        }
        both(&mut pair);
    }
    let first = pair.cell.shard(1).standby.unwrap();
    impair(&mut pair.cell, first.get());
    (pair, first)
}

fn detach_row(hosts: u64, settle_us: u64, enrolls: bool, stop_us: u64) -> u64 {
    let (mut pair, first) = named(hosts, settle_us);
    let held = hold(&mut pair, Call::Detach, 120, Some(stop_us));
    assert_eq!(held.host, first);
    until(&mut pair.cell, 400, |cell| {
        kind_of(cell, first) == Some(EventKind::Gone)
    });
    let second = pair.cell.shard(1).standby.unwrap();
    recover(&mut pair.cell, first.get());
    impair(&mut pair.cell, second.get());
    let owner = pair.cell.shard(1).owner;
    for number in 1..=hosts {
        if ![owner, first, second].contains(&host(number)) {
            pair.cell.drain(host(number));
        }
    }
    if !enrolls {
        pair.cell.unenrolled.push(first.get());
    }
    until(&mut pair.cell, 400, |cell| {
        let named = cell.shard(1).standby == Some(first);
        shown(cell, first) && (named || !enrolls)
    });
    let stop = judged(&mut pair.cell, Call::Detach, &held, Some(stop_us));
    assert!(shown(&pair.cell, first));
    println!(
        "row: detach hosts {hosts} settle {} s enrolls {enrolls} stop {} s",
        settle_us / S,
        stop / S
    );
    stop
}

#[test]
fn a_detach_stopped_ahead_of_its_spend_lands_on_no_attachment_of_its_hosts_next_entry() {
    for settle_us in [300 * S, 140 * S] {
        for (hosts, enrolls) in [(3, false), (3, true), (6, true)] {
            exact(|stop_us| detach_row(hosts, settle_us, enrolls, stop_us));
        }
    }
}

fn relisted_row(settle_us: u64, stop_us: u64) -> u64 {
    let (mut pair, first) = named(3, settle_us);
    for _ in 0..400 {
        if kind_of(&pair.cell, first) == Some(EventKind::Gone) {
            break;
        }
        both(&mut pair);
    }
    assert_eq!(kind_of(&pair.cell, first), Some(EventKind::Gone));
    let second = pair.cell.shard(1).standby.unwrap();
    recover(&mut pair.cell, first.get());
    impair(&mut pair.cell, second.get());
    let bound = instance(first.get());
    pair.cell.fixture.world.attach(volume(1), bound);
    let held = hold(&mut pair, Call::Detach, 40, Some(stop_us));
    assert_eq!(held.host, first);
    until(&mut pair.cell, 40, |cell| !shown(cell, first));
    until(&mut pair.cell, 400, |cell| {
        shown(cell, first) && cell.shard(1).standby == Some(first)
    });
    let stop = judged(&mut pair.cell, Call::Detach, &held, Some(stop_us));
    assert!(shown(&pair.cell, first));
    println!(
        "row: detach relisted settle {} s stop {} s",
        settle_us / S,
        stop / S
    );
    stop
}

#[test]
fn a_relisted_detach_stopped_ahead_of_its_spend_lands_on_no_next_attachment_of_its_host() {
    for settle_us in [300 * S, 140 * S] {
        exact(|stop_us| relisted_row(settle_us, stop_us));
    }
}

fn primed(call: Call) -> Pair {
    match call {
        Call::Attach => Pair::new(cell_of(6, 300 * S)),
        Call::Detach => named(3, 300 * S).0,
    }
}

#[test]
fn a_call_is_spent_only_on_a_clock_reading_inside_the_surveys_tick() {
    for call in [Call::Attach, Call::Detach] {
        let stalls = [0, 9 * S, 10 * S, 680 * S].map(Some);
        for stall_us in stalls.into_iter().chain([None]) {
            let mut pair = primed(call);
            let held = hold(&mut pair, call, 200, stall_us);
            judged(&mut pair.cell, call, &held, stall_us);
            println!(
                "row: guard {call:?} clock {stall_us:?} past the entry, sent {}",
                held.request.is_some()
            );
        }
    }
}

struct Unread;

impl Elapsed for Unread {
    fn elapsed_us(&mut self) -> Option<u64> {
        None
    }
}

#[test]
fn actuate_discards_a_call_whose_clock_gives_no_reading_on_entry() {
    let gate = StandbyGate::qualified();
    let mut cell = cell_of(6, 300 * S);
    let survey = cell.planned(|step| matches!(step, Step::Attach { .. }));
    let events = cell.fixture.world.events().len();
    let world = &mut cell.fixture.world;
    let refused = cell.zone.actuate(&gate, &survey, Unread, world);
    assert_eq!(refused.err(), Some(Discard::Unread));
    assert_eq!(cell.fixture.world.events().len(), events);
    let outcomes = cell.actuate(&survey);
    assert_eq!(Call::Attach.verdict(&outcomes), Some(Verdict::Advance));
    assert_eq!(cell.attach_calls().len(), 1);
}

/// CALL-IN-TICK beside the slot's clock. The loop reserves a census slot for a host and plans its `Attach`. On
/// twenty ticks in a row, 200 s against a stuck bound of 120 s, the tick's end refuses the call ahead of its
/// request, so the loop sends none. The slot's clock stands still on each of them: the plan names the same host on
/// every tick, and the first call in time is that host's. A clock that runs through those ticks fails the host at
/// the stuck bound for a call the loop never sent, and the plan names another host.
#[test]
fn an_attach_that_overruns_past_the_stuck_bound_charges_the_slot_s_host_nothing() {
    let mut cell = cell_of(6, 300 * S);
    let mut first = None;
    for _ in 0..40 {
        let survey = cell.survey();
        first = attaching(&survey.plan().steps);
        if first.is_some() {
            break;
        }
        cell.actuate(&survey);
        cell.after_actuate();
    }
    let first = first.expect("an Attach step of the slot's host");
    let before = cell.attach_calls().len();
    for tick in 0..20 {
        let survey = cell.survey();
        assert_eq!(
            attaching(&survey.plan().steps),
            Some(first),
            "tick {tick}: the plan keeps the slot's host"
        );
        cell.stall_us = Some(TICK_US);
        let outcomes = cell.actuate(&survey);
        cell.stall_us = Some(0);
        assert_eq!(
            Call::Attach.verdict(&outcomes),
            Some(Verdict::Wait(Reason::Overrun)),
            "tick {tick}"
        );
        cell.after_actuate();
    }
    assert_eq!(
        cell.attach_calls().len(),
        before,
        "an overrun sends no call"
    );
    let survey = cell.survey();
    assert_eq!(attaching(&survey.plan().steps), Some(first));
    cell.actuate(&survey);
    let sent = cell.attach_calls();
    assert_eq!(
        sent[before..],
        [(cell.shard(1).active, instance(first.get()))],
        "the first call in time attaches the slot's first host"
    );
}

#[test]
fn a_survey_whose_actuation_is_discarded_late_past_the_stuck_bound_charges_the_slot_s_host_nothing()
{
    let gate = StandbyGate::qualified();
    for late in [true, false] {
        let mut cell = cell_of(6, 300 * S);
        let mut first = None;
        for _ in 0..40 {
            let survey = cell.survey();
            first = attaching(&survey.plan().steps);
            if first.is_some() {
                break;
            }
            cell.actuate(&survey);
            cell.after_actuate();
        }
        let first = first.expect("an Attach step of the slot's host");
        let before = cell.attach_calls().len();
        let mut moved = None;
        for tick in 0..20 {
            let older = cell.survey();
            let (survey, at_us, discard) = match late {
                true => (older, cell.now_us + TICK_US, Discard::Overrun),
                false => {
                    let _newer = cell.survey();
                    (older, cell.now_us, Discard::Superseded)
                }
            };
            if attaching(&survey.plan().steps) != Some(first) {
                moved = moved.or(Some(tick));
            }
            let world = &mut cell.fixture.world;
            let refused = cell.zone.actuate(&gate, &survey, at_us, world);
            assert_eq!(refused.err(), Some(discard), "late {late}: tick {tick}");
            cell.after_actuate();
        }
        assert_eq!(
            cell.attach_calls().len(),
            before,
            "late {late}: a discarded actuation sends no call"
        );
        assert_eq!(
            moved.is_none(),
            late,
            "late {late}: twenty surveys, 200 s against a stuck bound of 120 s. Behind actuations discarded \
             as late the slot's clock stands and the plan keeps the slot's host; behind surveys that a \
             newer one replaced the clock runs and the plan names another host: {moved:?}"
        );
    }
}
