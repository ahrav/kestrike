//! The production gate runs against zones of 8, 24 and 96 hosts. Each restarted owner reports every field of the
//! gate's evidence accurately while its build misbehaves outside those fields. Each run prints one row of counts.

use super::*;
use crate::failover::report::Hold;

const TICK_US: u64 = 20;
const GETS_PER_TICK: u64 = 100;
const HELD_RUN: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    A0,
    A1,
    A2,
    A3,
    B0,
    B1,
    C0,
    C1,
    D0,
    D1,
    D2,
    D3,
    D4,
    D5,
    W1,
    W2,
    W3,
}

/// B rows use `param` as the wrong-answer rate; C rows use it as the slowdown factor in ticks. Other rows use 0.
#[derive(Debug, Clone, Copy)]
struct Case {
    row: Row,
    hosts: u64,
    cap: u32,
    onset: usize,
    param: f64,
    seed: u64,
    lands: usize,
}

#[derive(Debug, Default)]
struct Counts {
    admitted: usize,
    bad: usize,
    first_bad: Option<usize>,
    ticks: usize,
    stop: Option<(State, Option<Reason>)>,
    forward_done: bool,
    hold_alarm: bool,
    longest_wait: usize,
    wrong: u64,
    slow: u64,
    unserved: u64,
    uncovered: usize,
    rollback: Vec<Decision>,
    rollback_admitted: usize,
    returned: usize,
    cold: usize,
    held: usize,
}

fn zone(hosts: u64) -> World {
    let mut world = World::new();
    let template = world.hosts[&host(1)].clone();
    world.hosts.clear();
    world.records.clear();
    world.entries.clear();
    world.states.clear();
    for number in 1..=hosts {
        let color = if number <= hosts / 2 { A } else { B };
        let hosted = Hosted {
            placement: placed(number as u32, color),
            ..template.clone()
        };
        world.hosts.insert(host(number), hosted);
    }
    for number in 1..=hosts {
        let standby = (number - 1 + hosts / 2) % hosts + 1;
        world.put(shard_record(number as u32, number, Some(standby)));
    }
    world
}

fn rollback(color: Color, release: Release) -> Command {
    let Command::Start {
        release,
        authorization,
        ..
    } = start(color, release)
    else {
        unreachable!("`start` builds a `Start`");
    };
    Command::Rollback {
        order: mint(),
        release,
        authorization,
    }
}

struct Draws(u64);

impl Draws {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn wrong(&mut self, rate: f64) -> u64 {
        if rate >= 1.0 {
            return GETS_PER_TICK;
        }
        (0..GETS_PER_TICK).filter(|_| self.unit() < rate).count() as u64
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    Forward(Color),
    Back(Color),
}

struct Lost {
    host: Host,
    shard: Shard,
    at: usize,
    taken: bool,
}

fn old_process(world: &mut World, number: Host) {
    world.hosts.get_mut(&number).unwrap().digest = Some(OLD);
}

fn land_back(
    world: &mut World,
    action: &Action,
    row: Row,
    new_form: bool,
    counts: &mut Counts,
) -> bool {
    let (at, ..) = action.shard;
    match (row, new_form) {
        (Row::A1, true) => {
            let record = world.records.get_mut(&at).unwrap();
            record.attempts += 1;
            let record = *record;
            let mut entry = serving_entry(&record);
            entry.hold = Some(Hold::Held);
            entry.recovery.outcome = Some(RecoveryOutcome::Refused);
            entry.serving = None;
            entry.served = None;
            world.entries.insert(at, entry);
            let hosted = world.hosts.get_mut(&action.host).unwrap();
            hosted.boot += 1;
            hosted.sequence += 1;
            old_process(world, action.host);
            counts.held += 1;
            true
        }
        (Row::A2, true) => {
            world.complete(action);
            world.entries.get_mut(&at).unwrap().retention = None;
            old_process(world, action.host);
            counts.cold += 1;
            false
        }
        _ => {
            world.complete(action);
            old_process(world, action.host);
            counts.returned += 1;
            false
        }
    }
}

fn take_over(world: &mut World, at: Shard) {
    let record = world.records.get_mut(&at).unwrap();
    record.owner = record.standby.unwrap();
    record.attempts += 1;
    record.standby = None;
    let record = *record;
    let mut entry = serving_entry(&record);
    entry.recovery.kind = Some(RecoveryKind::Takeover);
    world.entries.insert(at, entry);
}

fn run(case: Case) -> Counts {
    traced(case, false)
}

fn traced(case: Case, trace: bool) -> Counts {
    let Case {
        row,
        hosts,
        cap,
        onset,
        param,
        seed,
        lands,
    } = case;
    let mut counts = Counts::default();
    let mut world = zone(hosts);
    let mut gate = Gate::new(Bounds::new(cap, 1, 10, 4_000, 1_000, 100, 0, u64::MAX).unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    let mut draws = Draws(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut stage = Stage::Forward(A);
    let mut commands = vec![start(A, release(1, NEW))];
    let mut pending: Vec<(Action, bool, usize)> = Vec::new();
    let mut place: BTreeMap<Host, usize> = BTreeMap::new();
    let mut faulted: BTreeSet<Host> = BTreeSet::new();
    let mut late: Vec<(usize, Shard, Option<NamedCheckpoint>)> = Vec::new();
    let mut defects: BTreeMap<Shard, u64> = BTreeMap::new();
    let mut lose: Option<(usize, Host, Shard)> = None;
    let mut lost: Option<Lost> = None;
    let mut partners: Vec<(usize, Shard)> = Vec::new();
    let mut down: BTreeSet<Shard> = BTreeSet::new();
    let (mut held, mut wait) = (0usize, 0usize);
    let budget = 12 * hosts as usize + 400;
    for tick_number in 1..=budget {
        world.later(TICK_US);
        for (action, back, due) in std::mem::take(&mut pending) {
            if due > tick_number {
                pending.push((action, back, due));
                continue;
            }
            let (at, ..) = action.shard;
            if back {
                let new_form = (place.get(&action.host)).is_some_and(|place| *place >= onset);
                land_back(&mut world, &action, row, new_form, &mut counts);
                continue;
            }
            let bad = place[&action.host] >= onset;
            let earlier = world.records[&at].checkpoint;
            world.complete(&action);
            if bad {
                faulted.insert(action.host);
            }
            if bad && row == Row::C1 {
                let named = world.records[&at].checkpoint;
                world.records.get_mut(&at).unwrap().checkpoint = earlier;
                late.push((tick_number + param as usize, at, named));
            }
            if bad && row == Row::W3 {
                let partner =
                    (world.records.values()).find(|record| record.standby == Some(action.host));
                partners.extend(partner.map(|record| (tick_number + 1, record.shard)));
            }
            if place[&action.host] != onset {
                continue;
            }
            let standby = world.records[&at].standby.unwrap();
            lose = match row {
                Row::A3 if place.contains_key(&standby) => return Counts::default(),
                Row::A3 => Some((tick_number + 1, action.host, at)),
                Row::D1 | Row::D2 | Row::D3 | Row::D4 | Row::D5 | Row::W1 | Row::W2 => {
                    (world.records.values())
                        .find(|record| record.standby == Some(action.host))
                        .map(|record| (tick_number + 1, record.owner, record.shard))
                }
                _ => None,
            };
        }
        if let Some((when, number, at)) = lose.filter(|(when, ..)| *when <= tick_number) {
            if matches!(row, Row::W1 | Row::W2) {
                let entry = world.entries.get_mut(&at).unwrap();
                entry.withdrawal = Some(Withdrawal::Conflict);
                entry.serving = None;
            } else {
                world.hosts.get_mut(&number).unwrap().fresh = false;
            }
            lost = Some(Lost {
                host: number,
                shard: at,
                at: when,
                taken: false,
            });
            lose = None;
        }
        if let Some(gone) = lost.as_mut() {
            let since = tick_number - gone.at;
            if matches!(row, Row::D2 | Row::W2) && !gone.taken && since >= 50 {
                take_over(&mut world, gone.shard);
                gone.taken = true;
            }
            if row == Row::D5 && !gone.taken && since == 40 {
                come_back(&mut world, gone.host, gone.shard);
                gone.taken = true;
                held = 0;
            }
            if row == Row::D4 && since == 30 {
                world.retired.push(gone.host);
                held = 0;
            }
            if row == Row::D3 && since == 20 {
                commands.push(rollback(A, release(2, OLD)));
                stage = Stage::Back(A);
                held = 0;
            }
            if !gone.taken {
                counts.unserved += 1;
            }
        }
        partners.retain(|&(when, at)| {
            let due = when <= tick_number;
            if due {
                let entry = world.entries.get_mut(&at).unwrap();
                entry.withdrawal = Some(Withdrawal::Conflict);
                entry.serving = None;
                down.insert(at);
            }
            !due
        });
        counts.unserved += down.len() as u64;
        late.retain(|&(when, at, named)| {
            let due = when <= tick_number;
            if due {
                world.records.get_mut(&at).unwrap().checkpoint = named;
            }
            !due
        });
        if matches!(row, Row::B0 | Row::B1) {
            for number in &faulted {
                let wrong = draws.wrong(param);
                counts.wrong += wrong;
                if row == Row::B1 && wrong > 0 {
                    let at = shard(number.get() as u32);
                    let total = defects.entry(at).or_default();
                    *total += wrong;
                    world.entries.get_mut(&at).unwrap().read_defects = Some(*total as _);
                }
            }
        }
        if matches!(row, Row::C0 | Row::C1) {
            counts.slow += faulted.len() as u64 * GETS_PER_TICK;
        }
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        let back = matches!(stage, Stage::Back(_));
        if trace {
            let pairs = admitted_pairs(&outcome);
            let (state, reason) = (outcome.state, outcome.reason);
            println!(
                "T|{tick_number}|{state:?}|{reason:?}|{:?}|{pairs:?}|{}",
                outcome.decisions, outcome.hold_alarm
            );
        }
        if back {
            counts.rollback.extend(outcome.decisions.iter().copied());
        }
        for action in &outcome.admitted {
            pending.push((*action, back, tick_number + lands));
            if back {
                counts.rollback_admitted += 1;
                continue;
            }
            counts.admitted += 1;
            place.insert(action.host, counts.admitted);
            if counts.admitted >= onset {
                counts.bad += 1;
                counts.first_bad.get_or_insert(tick_number);
            }
        }
        counts.ticks = tick_number;
        counts.hold_alarm |= outcome.hold_alarm;
        counts.stop = Some((outcome.state, outcome.reason));
        if outcome.admitted.is_empty() && !counts.forward_done {
            wait += 1;
            counts.longest_wait = counts.longest_wait.max(wait);
        } else {
            wait = 0;
        }
        match outcome.state {
            State::Halted => break,
            State::Held => {
                held += 1;
                if held >= HELD_RUN {
                    break;
                }
            }
            _ => held = 0,
        }
        if outcome.state != State::Done {
            continue;
        }
        match stage {
            Stage::Forward(color) if color == A => {
                stage = Stage::Forward(B);
                commands.push(start(B, release(1, NEW)));
            }
            Stage::Forward(_) => {
                counts.forward_done = true;
                if !matches!(row, Row::A1 | Row::A2) {
                    break;
                }
                stage = Stage::Back(A);
                commands.push(rollback(A, release(2, OLD)));
            }
            Stage::Back(color) if color == A => {
                stage = Stage::Back(B);
                commands.push(rollback(B, release(2, OLD)));
            }
            Stage::Back(_) => break,
        }
    }
    counts.uncovered = (world.records.values())
        .filter(|record| (record.standby).is_some_and(|standby| faulted.contains(&standby)))
        .count();
    counts
}

fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    for hosts in [8u64, 24, 96] {
        for cap in [1u32, 3] {
            for onset in [1usize, 3, hosts as usize / 2 + 1] {
                let mut push = |row, param, seed| {
                    out.push(Case {
                        row,
                        hosts,
                        cap,
                        onset,
                        param,
                        seed,
                        lands: 1,
                    });
                };
                for row in [Row::A0, Row::A1, Row::A2, Row::A3, Row::D0] {
                    push(row, 0.0, 1);
                }
                for row in [Row::D1, Row::D2, Row::D3, Row::D4] {
                    push(row, 0.0, 1);
                }
                for rate in [1e-4, 1e-2, 1.0] {
                    for seed in 1..=5 {
                        push(Row::B0, rate, seed);
                        push(Row::B1, rate, seed);
                    }
                }
                for factor in [3.0, 10.0, 100.0] {
                    push(Row::C0, factor, 1);
                    push(Row::C1, factor, 1);
                }
            }
        }
    }
    out
}

fn come_back(world: &mut World, number: Host, at: Shard) {
    let record = world.records.get_mut(&at).unwrap();
    record.attempts += 1;
    let record = *record;
    let mut entry = serving_entry(&record);
    entry.recovery.kind = Some(RecoveryKind::Restart);
    world.entries.insert(at, entry);
    let hosted = world.hosts.get_mut(&number).unwrap();
    hosted.fresh = true;
    hosted.boot += 1;
    hosted.sequence += 1;
}

fn print(case: Case, counts: &Counts) {
    let Case {
        row,
        hosts,
        cap,
        onset,
        param,
        seed,
        lands,
    } = case;
    println!(
        "G|{row:?}|n={hosts}|cap={cap}|k={onset}|p={param}|seed={seed}|admitted={}|bad={}|first_bad={:?}|ticks={}|stop={:?}|fwd_done={}|alarm={}|wait={}|wrong={}|slow={}|unserved={}|uncovered={}|rb={:?}|rb_adm={}|ret={}|cold={}|held={}|lands={lands}",
        counts.admitted,
        counts.bad,
        counts.first_bad,
        counts.ticks,
        counts.stop,
        counts.forward_done,
        counts.hold_alarm,
        counts.longest_wait,
        counts.wrong,
        counts.slow,
        counts.unserved,
        counts.uncovered,
        counts.rollback,
        counts.rollback_admitted,
        counts.returned,
        counts.cold,
        counts.held,
    );
}

#[test]
fn a_zone_s_wave_prints_how_far_each_right_reporting_build_reaches() {
    for case in cases() {
        print(case, &run(case));
    }
}

#[test]
fn a_zone_s_wave_prints_the_rows_added_behind_the_first_count() {
    for hosts in [8u64, 24, 96] {
        let first = |row, cap, onset, param, seed, lands| Case {
            row,
            hosts,
            cap,
            onset,
            param,
            seed,
            lands,
        };
        for onset in [1usize, 3, hosts as usize / 2 + 1] {
            for row in [Row::W1, Row::W2, Row::W3] {
                let case = first(row, 1, onset, 0.0, 1, 1);
                print(case, &run(case));
            }
            let case = first(Row::D5, 1, onset, 0.0, 1, 1);
            print(case, &run(case));
        }
        let never = first(Row::C1, 1, 1, 1e9, 1, 1);
        print(never, &run(never));
        for cap in [1u32, 3] {
            for row in [Row::A0, Row::D1] {
                let case = first(row, cap, 1, 0.0, 1, 5);
                print(case, &run(case));
            }
            for onset in [1usize, 3] {
                let certain = first(Row::B1, cap, onset, 1.0, 1, 5);
                print(certain, &run(certain));
                for seed in 1..=5 {
                    let case = first(Row::B1, cap, onset, 1e-2, seed, 5);
                    print(case, &run(case));
                }
            }
        }
    }
}

#[test]
fn a_zone_s_wave_prints_each_tick_of_seven_runs() {
    for (row, hosts, onset, param) in [
        (Row::D4, 8, 1, 0.0),
        (Row::D5, 8, 1, 0.0),
        (Row::C1, 8, 1, 100.0),
        (Row::D3, 8, 1, 0.0),
        (Row::W1, 8, 1, 0.0),
        (Row::W1, 24, 3, 0.0),
        (Row::W3, 8, 1, 0.0),
    ] {
        let case = Case {
            row,
            hosts,
            cap: 1,
            onset,
            param,
            seed: 1,
            lands: 1,
        };
        println!("T|case|{case:?}");
        traced(case, true);
    }
}

fn withdrawn(world: &mut World, at: u32) {
    world.entry(at).withdrawal = Some(Withdrawal::Conflict);
    world.entry(at).serving = None;
}

/// Host 1 restarts onto the target and stands by for shard 3, whose owner, host 3, runs the earlier build. The wrong
/// implementation this case rejects reads an unplanned withdrawal only on a host that reports the target.
#[test]
fn a_wave_admits_no_restart_beside_an_unplanned_withdrawal_of_the_owner_its_restarted_host_stands_by_for()
 {
    let mut world = World::new();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(TICK_US);
    world.complete(&first.admitted[0]);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&second), [(1, 5)]);
    world.later(TICK_US);
    world.complete(&second.admitted[0]);
    assert_eq!(world.records[&shard(3)].standby, Some(host(1)));
    assert_eq!(world.hosts[&host(3)].digest, Some(OLD));

    let (mut own_gate, mut own_world) = (gate.clone(), world.clone());
    withdrawn(&mut own_world, 1);
    let own = tick(&mut own_gate, &mut own_world, Vec::new());
    assert_eq!(
        (own.state, own.reason, own.admitted.len()),
        (State::Halted, Some(Reason::Withdrawal), 0),
        "the restarted host's own shard"
    );

    withdrawn(&mut world, 3);
    let beside = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        admitted_pairs(&beside),
        [],
        "the gate read {:?} with {:?} and admitted a restart beside shard 3, which no host serves",
        beside.state,
        beside.reason
    );
}

#[test]
fn a_shard_record_one_version_above_this_build_s_reads_is_refused_for_its_version() {
    use crate::failover::records::{CodecError, Record};
    let record = shard_record(1, 1, Some(3));
    let mut bytes = record.encode();
    assert_eq!(ShardRecord::decode(&bytes), Ok(record));
    let above = FormatSet::current().versions(Family::ShardRecord).reads.1 + 1;
    bytes[4..6].copy_from_slice(&(above as u16).to_be_bytes());
    assert_eq!(ShardRecord::decode(&bytes), Err(CodecError::Version));
}

type Shape = (&'static str, fn(&mut World));

const SHAPES: [Shape; 6] = [
    ("standby-entry-gone", |world| world.unlisted.push(shard(3))),
    ("withdrawal", |world| withdrawn(world, 3)),
    ("no-entry", |world| world.unreported.push(shard(3))),
    ("held-restart", |world| {
        world.entry(3).hold = Some(Hold::Held);
        world.entry(3).recovery.outcome = Some(RecoveryOutcome::Refused);
        world.entry(3).serving = None;
    }),
    ("retirement-requested", |world| {
        withdrawn(world, 3);
        (world.states).insert(shard(3), (ShardState::RetirementRequested, None));
    }),
    ("stale-report", |world| {
        world.hosts.get_mut(&host(3)).unwrap().fresh = false;
    }),
];

#[test]
fn a_wave_prints_its_reading_beside_six_shapes_of_a_pair_its_restarted_host_stands_in() {
    for (name, shape) in SHAPES {
        let mut world = World::new();
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        world.later(TICK_US);
        world.complete(&first.admitted[0]);
        let second = tick(&mut gate, &mut world, Vec::new());
        world.later(TICK_US);
        world.complete(&second.admitted[0]);
        shape(&mut world);
        let mut reads = Vec::new();
        for _ in 0..6 {
            let outcome = tick(&mut gate, &mut world, Vec::new());
            reads.push((outcome.state, outcome.reason, admitted_pairs(&outcome)));
            world.later(TICK_US);
            for action in &outcome.admitted {
                world.complete(action);
            }
        }
        println!("S|{name}|{reads:?}");
    }
}
