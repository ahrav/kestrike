use crate::failover::attachments::{InstanceId, Mismatch};
use crate::failover::poll::{Holder, Reads, owner_listing};
use crate::failover::records::{EventKind, Host, VolumeId};
use crate::failover::sim::host;
use crate::failover::zone_loop::actuate::{CALL_IN_TICK, ELAPSED};
use crate::failover::zone_loop::evidence::StatusCheck;
use crate::failover::zone_loop::plan::{LISTED_STANDBY, Step};
use crate::failover::zone_loop::sources::Attacher;
use crate::failover::zone_loop::status::ShardState;
use crate::host::inputs::peers;

use super::actuate::{After, Cell, Faults, Hook, Loop};
use super::config::config_of;
use super::directory::instance;
use super::observe::{S, volume};
use super::world::{AttachFault, DetachFault, Event};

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

fn attach_calls(cell: &Cell) -> usize {
    cell.attach_calls().len()
}

fn detach_calls(cell: &Cell) -> Vec<(VolumeId, InstanceId)> {
    let events = cell.fixture.world.events();
    let calls = events.iter().filter_map(|event| match *event {
        Event::Detach(volume, instance) => Some((volume, instance)),
        _ => None,
    });
    calls.collect()
}

fn owner_check(cell: &Cell) -> Option<Result<(), Mismatch>> {
    let shard = cell.shard(1);
    let held = cell.volume(1);
    let listed = cell.listed(1);
    let holder = Holder {
        volume: shard.active,
        host: shard.owner,
        instance: instance(shard.owner.get()),
    };
    let bound = peers(&holder, &held, |host| Some(instance(host.get()))).unwrap();
    let reads = Reads {
        shard: Some(&shard),
        volume: Some(&held),
        listed: Some(&listed),
        peers: &bound,
    };
    owner_listing(&holder, &reads)
}

fn host_of(step: &Step) -> Option<Host> {
    match *step {
        Step::Reserve { host, .. }
        | Step::RecordAttach { host, .. }
        | Step::Attach { host, .. }
        | Step::Designate { host, .. }
        | Step::Release { host, .. }
        | Step::End { host, .. }
        | Step::Detach { host, .. }
        | Step::ReleaseAttach { host, .. } => Some(host),
        Step::Replace { host, .. } => host,
    }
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

fn impair(cell: &mut Cell, n: u64) {
    let mut found = cell.fixture.world.instances.iter_mut();
    let listed = found.find(|listed| listed.instance == instance(n)).unwrap();
    listed.system_check = StatusCheck::Impaired;
    cell.silent.push(n);
}

fn recover(cell: &mut Cell, n: u64) {
    let mut found = cell.fixture.world.instances.iter_mut();
    let listed = found.find(|listed| listed.instance == instance(n)).unwrap();
    listed.system_check = StatusCheck::Ok;
    cell.silent.retain(|silent| *silent != n);
}

fn judged(cell: &Cell, landed: usize) {
    assert!(cell.breaks.is_empty(), "{:?}", cell.breaks);
    let early = cell.fixture.early.borrow();
    assert!(early.is_empty(), "{early:?}");
    let breaks = &cell.fixture.world.breaks;
    assert_eq!(breaks.len(), landed, "{breaks:?}");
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

fn until(cell: &mut Cell, ticks: usize, done: impl Fn(&Cell) -> bool) -> u64 {
    for _ in 0..ticks {
        let at = cell.now_us;
        cell.tick();
        if done(cell) {
            return at;
        }
    }
    panic!("no fixpoint within {ticks} ticks");
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Peer {
    Older,
    Started,
}

struct Held {
    host: Host,
    call: (VolumeId, InstanceId),
    at_us: u64,
}

fn hold_attach(pair: &mut Pair, rounds: usize) -> Held {
    for _ in 0..rounds {
        let at_us = pair.cell.now_us;
        pair.swap();
        let survey = pair.cell.survey();
        let due = attaching(&survey.plan().steps);
        let before = attach_calls(&pair.cell);
        if due.is_some() {
            let fault = AttachFault::Unknown { attached: false };
            pair.cell.fixture.world.faults.attach.push_back(fault);
        }
        pair.cell.actuate(&survey);
        let calls = pair.cell.attach_calls();
        pair.swap();
        if calls.len() > before {
            return Held {
                host: due.unwrap(),
                call: calls[before],
                at_us,
            };
        }
        if due.is_some() {
            pair.cell.fixture.world.faults.attach.pop_back();
        }
        let survey = pair.cell.survey();
        if attaching(&survey.plan().steps).is_none() {
            pair.cell.actuate(&survey);
        }
        pair.cell.after_actuate();
    }
    panic!("no attach request within {rounds} rounds");
}

fn hold_detach(pair: &mut Pair, rounds: usize) -> Held {
    for _ in 0..rounds {
        let at_us = pair.cell.now_us;
        pair.swap();
        let survey = pair.cell.survey();
        let due = detaching(&survey.plan().steps);
        let before = detach_calls(&pair.cell).len();
        if due.is_some() {
            let fault = DetachFault::Unknown { detached: false };
            pair.cell.fixture.world.faults.detach.push_back(fault);
        }
        pair.cell.actuate(&survey);
        let calls = detach_calls(&pair.cell);
        pair.swap();
        if calls.len() > before {
            return Held {
                host: due.unwrap(),
                call: calls[before],
                at_us,
            };
        }
        if due.is_some() {
            pair.cell.fixture.world.faults.detach.pop_back();
        }
        let survey = pair.cell.survey();
        pair.cell.actuate(&survey);
        pair.cell.after_actuate();
    }
    panic!("no detach request within {rounds} rounds");
}

fn land_attach(cell: &mut Cell, held: &Held) -> (usize, Option<Result<(), Mismatch>>) {
    cell.fixture.world.faults.attach.clear();
    let (on, bound) = held.call;
    let before = cell.fixture.world.breaks.len();
    let _ = Attacher::attach(&mut cell.fixture.world, on, bound);
    let breaks = cell.fixture.world.breaks.len() - before;
    (breaks, owner_check(cell))
}

fn unlisted_after(cell: &mut Cell, host: Host, ticks: usize) -> Option<usize> {
    (1..=ticks).find(|_| {
        cell.tick();
        !shown(cell, host)
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Landing {
    AtOnce,
    Ended,
    Gone,
}

fn stuck_row(settle_us: u64, peer: Peer, landing: Landing, lingers: bool) {
    let mut pair = Pair::new(cell_of(6, settle_us));
    let held = hold_attach(&mut pair, 40);
    if peer == Peer::Started {
        pair.cell.restart();
    }
    let refused = vec![AttachFault::Refuse; 8];
    pair.cell.fixture.world.faults.attach.extend(refused);
    let host = held.host;
    let wanted = match landing {
        Landing::AtOnce => {
            let (breaks, owner) = land_attach(&mut pair.cell, &held);
            assert_eq!((breaks, &owner), (0, &Some(Ok(()))));
            println!(
                "row: attach stuck settle {} s peer {peer:?} lands at {landing:?} stop 0 s breaks {breaks} \
                 owner {owner:?}",
                settle_us / S,
            );
            judged(&pair.cell, 0);
            return;
        }
        Landing::Ended => EventKind::Ended,
        Landing::Gone => EventKind::Gone,
    };
    let reached = until(&mut pair.cell, 400, |cell| {
        kind_of(cell, host) == Some(wanted)
    });
    let (breaks, owner) = land_attach(&mut pair.cell, &held);
    let name = instance(host.get()).as_str().to_owned();
    let foreign = Some(Err(Mismatch::Foreign(name)));
    match landing {
        Landing::Gone => assert_eq!(owner, foreign),
        _ => assert_eq!(owner, Some(Ok(()))),
    }
    assert_eq!(breaks, 1);
    if lingers {
        let fault = DetachFault::Lingers;
        pair.cell.fixture.world.faults.detach.push_back(fault);
    }
    let repaired = unlisted_after(&mut pair.cell, host, 80);
    println!(
        "row: attach stuck settle {} s peer {peer:?} lands at {landing:?} stop {} s breaks {breaks} \
         owner {owner:?} first detach lingers {lingers} unlisted after {repaired:?} ticks",
        settle_us / S,
        (reached - held.at_us) / S + 10,
    );
    judged(&pair.cell, 1);
}

#[test]
fn a_held_attach_lands_behind_the_end_and_the_gone_mark_of_a_stuck_entry() {
    for settle_us in [300 * S, 130 * S] {
        for peer in [Peer::Older, Peer::Started] {
            for landing in [Landing::AtOnce, Landing::Ended, Landing::Gone] {
                stuck_row(settle_us, peer, landing, false);
            }
        }
        stuck_row(settle_us, Peer::Older, Landing::Gone, true);
    }
}

fn replaced_row(settle_us: u64) {
    let mut pair = Pair::new(cell_of(6, settle_us));
    let held = hold_attach(&mut pair, 40);
    let host = held.host;
    until(&mut pair.cell, 40, |cell| {
        cell.shard(1).standby == Some(host)
    });
    assert!(shown(&pair.cell, host));
    let impaired = pair.cell.now_us;
    impair(&mut pair.cell, host.get());
    let gone = until(&mut pair.cell, 400, |cell| {
        kind_of(cell, host) == Some(EventKind::Gone)
    });
    assert!(!shown(&pair.cell, host));
    recover(&mut pair.cell, host.get());
    let (breaks, owner) = land_attach(&mut pair.cell, &held);
    let name = instance(host.get()).as_str().to_owned();
    assert_eq!(owner, Some(Err(Mismatch::Foreign(name))));
    assert_eq!(breaks, 1);
    let repaired = unlisted_after(&mut pair.cell, host, 80);
    println!(
        "row: attach replaced settle {} s stop {} s ({} s behind the impairment) breaks {breaks} \
         owner {owner:?} unlisted after {repaired:?} ticks",
        settle_us / S,
        (gone - held.at_us) / S + 10,
        (gone - impaired) / S + 10,
    );
    judged(&pair.cell, 1);
}

#[test]
fn a_held_attach_lands_behind_the_gone_mark_of_a_replaced_standby() {
    for settle_us in [300 * S, 130 * S] {
        replaced_row(settle_us);
    }
}

fn detach_row(hosts: u64, settle_us: u64, enrolls: bool, listed: bool) {
    let mut pair = Pair::new(cell_of(hosts, settle_us));
    for _ in 0..40 {
        if pair.cell.shard(1).standby.is_some() {
            break;
        }
        both(&mut pair);
    }
    let first = pair.cell.shard(1).standby.unwrap();
    impair(&mut pair.cell, first.get());
    let held = hold_detach(&mut pair, 120);
    assert_eq!(held.host, first);
    let survey = pair.cell.survey();
    pair.cell.actuate(&survey);
    pair.cell.after_actuate();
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
    let reached = until(&mut pair.cell, 400, |cell| {
        let named = cell.shard(1).standby == Some(first);
        shown(cell, first) && (named || !enrolls)
    });
    let (on, bound) = held.call;
    let before = pair.cell.fixture.world.breaks.len();
    let _ = pair.cell.fixture.world.detached(on, bound);
    let breaks = pair.cell.fixture.world.breaks.len() - before;
    assert_eq!(breaks, 1);
    assert!(!shown(&pair.cell, first));
    let owner = owner_check(&pair.cell);
    let mut relisted = None;
    let mut protected = 0;
    let mut overdue = None;
    let (mut quiet, mut named_steps) = (0, 0);
    LISTED_STANDBY.set(listed);
    for tick in 1..=120 {
        let (survey, _) = pair.cell.tick();
        let row = &survey.status().shards[0];
        protected += usize::from(row.state == ShardState::Protected);
        quiet += usize::from(row.blocker.is_none() && row.exposure_us.is_none());
        let steps = survey.plan().steps.iter();
        named_steps += steps.filter(|step| host_of(step) == Some(first)).count();
        if overdue.is_none() && row.overdue {
            overdue = Some(tick);
        }
        if relisted.is_none() && shown(&pair.cell, first) {
            relisted = Some(tick);
        }
    }
    let named = pair.cell.shard(1).standby == Some(first);
    println!(
        "row: detach hosts {hosts} settle {} s enrolls {enrolls} listed standby rule {listed} stop {} s breaks \
         {breaks} owner {owner:?} listed again after {relisted:?} ticks, named standby at the horizon {named}, \
         surveys reading Protected {protected} of 120, with no blocker and no exposure clock {quiet} of 120, \
         steps that name the host {named_steps}, overdue from tick {overdue:?}",
        settle_us / S,
        (reached - held.at_us) / S + 10,
    );
    assert_eq!(on, volume(1));
    if enrolls {
        assert_eq!((relisted, named), (None, true));
        assert_eq!(protected, if listed { 0 } else { 120 });
        assert_eq!(quiet, protected);
        assert_eq!(named_steps, 0);
        assert_eq!(overdue.is_some(), listed);
        assert!(pair.cell.volume(1).enrolled(first).is_some());
        let owner = pair.cell.shard(1).owner;
        pair.cell.lose(owner.get());
        let mut read = Vec::new();
        let mut steps = 0;
        for _ in 0..120 {
            let (survey, _) = pair.cell.tick();
            let row = &survey.status().shards[0];
            let seen = format!("{:?} {:?}", row.state, row.blocker);
            if read.last() != Some(&seen) {
                read.push(seen);
            }
            steps += survey.plan().steps.len();
        }
        println!(
            "row: detach hosts {hosts} settle {} s listed standby rule {listed}, then the owner lost for 120 \
             ticks: states {read:?} steps planned {steps} listed {}",
            settle_us / S,
            shown(&pair.cell, first),
        );
    }
    LISTED_STANDBY.set(false);
    judged(&pair.cell, 1);
}

#[test]
fn a_held_detach_lands_on_the_attachment_of_its_hosts_next_entry() {
    for settle_us in [300 * S, 130 * S] {
        for enrolls in [false, true] {
            detach_row(3, settle_us, enrolls, false);
        }
        detach_row(6, settle_us, true, false);
        detach_row(6, settle_us, true, true);
    }
}

fn relisted_row(settle_us: u64) {
    let mut pair = Pair::new(cell_of(3, settle_us));
    while pair.cell.shard(1).standby.is_none() {
        both(&mut pair);
    }
    let first = pair.cell.shard(1).standby.unwrap();
    impair(&mut pair.cell, first.get());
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
    let held = hold_detach(&mut pair, 40);
    assert_eq!(held.call, (volume(1), bound));
    let survey = pair.cell.survey();
    pair.cell.actuate(&survey);
    pair.cell.after_actuate();
    assert!(!shown(&pair.cell, first));
    let reached = until(&mut pair.cell, 400, |cell| {
        shown(cell, first) && cell.shard(1).standby == Some(first)
    });
    let before = pair.cell.fixture.world.breaks.len();
    let _ = pair.cell.fixture.world.detached(volume(1), bound);
    let breaks = pair.cell.fixture.world.breaks.len() - before;
    assert_eq!(breaks, 1);
    assert!(!shown(&pair.cell, first));
    let relisted = (1..=120).find(|_| {
        pair.cell.tick();
        shown(&pair.cell, first)
    });
    let named = pair.cell.shard(1).standby == Some(first);
    assert_eq!((relisted, named), (None, true));
    println!(
        "row: detach relisted settle {} s stop {} s breaks {breaks} listed again after {relisted:?} ticks, \
         named standby at the horizon {named}",
        settle_us / S,
        (reached - held.at_us) / S + 10,
    );
    judged(&pair.cell, 1);
}

#[test]
fn a_held_detach_of_a_relisted_instance_lands_on_its_hosts_next_attachment() {
    for settle_us in [300 * S, 130 * S] {
        relisted_row(settle_us);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Call {
    Attach,
    Detach,
}

fn calls_of(call: Call, cell: &Cell) -> usize {
    match call {
        Call::Attach => attach_calls(cell),
        Call::Detach => detach_calls(cell).len(),
    }
}

fn due(call: Call, steps: &[Step]) -> bool {
    match call {
        Call::Attach => attaching(steps).is_some(),
        Call::Detach => detaching(steps).is_some(),
    }
}

fn sent_behind(call: Call, stop_us: u64, armed: bool) -> (usize, bool) {
    let mut pair = match call {
        Call::Attach => Pair::new(cell_of(6, 300 * S)),
        Call::Detach => {
            let mut pair = Pair::new(cell_of(3, 300 * S));
            while pair.cell.shard(1).standby.is_none() {
                both(&mut pair);
            }
            let first = pair.cell.shard(1).standby.unwrap();
            impair(&mut pair.cell, first.get());
            pair
        }
    };
    for round in 0..200 {
        let at_us = pair.cell.now_us;
        pair.swap();
        let survey = pair.cell.survey();
        let planned = due(call, &survey.plan().steps);
        let before = calls_of(call, &pair.cell);
        CALL_IN_TICK.set(armed);
        ELAPSED.set(planned.then_some(at_us + stop_us));
        pair.cell.actuate(&survey);
        CALL_IN_TICK.set(false);
        ELAPSED.set(None);
        let sent = calls_of(call, &pair.cell) > before;
        pair.swap();
        if planned {
            return (round, sent);
        }
        let survey = pair.cell.survey();
        if !due(call, &survey.plan().steps) {
            pair.cell.actuate(&survey);
        }
        pair.cell.after_actuate();
    }
    panic!("no {call:?} step within 200 rounds");
}

#[test]
fn a_spend_behind_a_stop_of_a_tick_sends_no_call_under_the_guard() {
    for call in [Call::Attach, Call::Detach] {
        for stop_us in [0, 9 * S, 10 * S, 680 * S] {
            let (round, present) = sent_behind(call, stop_us, false);
            let (same, guarded) = sent_behind(call, stop_us, true);
            assert_eq!(round, same);
            assert!(present, "{call:?} {stop_us}");
            assert_eq!(guarded, stop_us < 10 * S, "{call:?} {stop_us}");
            println!(
                "row: guard {call:?} stop {} s sent in the present form {present} under the guard {guarded}",
                stop_us / S
            );
        }
    }
}
