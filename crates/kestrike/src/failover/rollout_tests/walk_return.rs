use super::*;

const S: u64 = 1_000_000;
const TICK_US: u64 = 10 * S;
const LIFE_US: u64 = 1_700 * S;
const TICKS: usize = 200;

struct Walk {
    gate: Gate,
    world: World,
    admitted: Vec<Action>,
}

impl Walk {
    fn new() -> Self {
        let mut world = World::new();
        let pattern = world.hosts[&host(1)].clone();
        world.hosts.clear();
        world.records.clear();
        world.entries.clear();
        world.states.clear();
        for number in 1..=6 {
            let mut hosted = pattern.clone();
            hosted.placement = placed(number as u32, if number <= 3 { A } else { B });
            world.hosts.insert(host(number), hosted);
        }
        for owner in 1..=3 {
            world.put(ShardRecord {
                active: volume(&format!("vol-1{owner}")),
                ..shard_record(owner as u32, owner, Some(owner + 3))
            });
        }
        world.now_us = 100 * S;
        let bounds = Bounds::new(1, 1, 60 * S, 600 * S, 300 * S, 30 * S, 30 * S, 1_800 * S);
        let mut gate = Gate::new(bounds.unwrap());
        gate.rebuild([], [], None, 0).unwrap();
        Self {
            gate,
            world,
            admitted: Vec::new(),
        }
    }

    fn authorized(&self, target: [u8; 32]) -> Authorization {
        Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target,
            until_us: self.world.now_us + LIFE_US,
        }
    }

    fn start(&self) -> Command {
        Command::Start {
            order: mint(),
            release: release(1, NEW),
            authorization: self.authorized(NEW),
        }
    }

    fn rollback(&self) -> Command {
        Command::Rollback {
            order: mint(),
            release: release(2, OLD),
            authorization: self.authorized(OLD),
        }
    }

    fn tick(&mut self, commands: Vec<Command>) -> TickOutcome {
        self.world.later(TICK_US);
        let outcome = tick(&mut self.gate, &mut self.world, commands);
        self.admitted.extend(outcome.admitted.iter().copied());
        outcome
    }

    fn unreleased(&self) -> usize {
        self.gate.unreleased().count()
    }

    fn upgraded(&self) -> usize {
        let digests = self.world.hosts.values().map(|hosted| hosted.digest);
        digests.filter(|digest| *digest == Some(NEW)).count()
    }

    fn second_in_flight() -> (Self, Action) {
        let mut walk = Self::new();
        let start = walk.start();
        let canary = walk.tick(vec![start]).admitted[0];
        walk.world.complete(&canary);
        while walk.admitted.len() < 2 {
            walk.tick(Vec::new());
        }
        let second = walk.admitted[1];
        (walk, second)
    }
}

#[test]
fn a_wave_that_goes_well_has_a_tick_ahead_of_done_with_no_unreleased_action() {
    let mut walk = Walk::new();
    let start = walk.start();
    let mut outcome = walk.tick(vec![start]);
    assert_eq!(admitted_pairs(&outcome), [(1, 1)]);
    let mut readings = Vec::new();
    for _ in 0..TICKS {
        for action in &outcome.admitted {
            walk.world.complete(action);
        }
        outcome = walk.tick(Vec::new());
        if outcome.state == State::Done {
            break;
        }
        readings.push(walk.unreleased());
    }
    assert_eq!((outcome.state, walk.upgraded()), (State::Done, 3));
    assert!(readings.contains(&0), "{readings:?}");
}

#[test]
fn a_rollback_installs_under_the_zone_hold_once_the_restart_in_flight_verifies() {
    let (mut walk, second) = Walk::second_in_flight();
    walk.world.complete(&second);
    let early = walk.rollback();
    let refused = walk.tick(vec![early]).decisions;
    assert_eq!(refused, [Decision::Refused(Reason::Busy)]);
    walk.world.inputs.operator = true;
    for _ in 0..TICKS {
        let outcome = walk.tick(Vec::new());
        assert_eq!(outcome.reason, Some(Reason::OperatorHold));
        if walk.unreleased() == 0 {
            break;
        }
    }
    let back = walk.rollback();
    let held = walk.tick(vec![back]);
    assert_eq!(held.decisions, [Decision::Accepted]);
    assert_eq!((held.admitted.len(), walk.upgraded()), (0, 2));
    walk.world.inputs.operator = false;
    assert_eq!(admitted_pairs(&walk.tick(Vec::new())), [(1, 1)]);
}

#[test]
fn a_second_owner_that_never_serves_halts_the_wave_and_refuses_its_rollback() {
    let (mut walk, second) = Walk::second_in_flight();
    walk.world.unreported.push(second.shard.0);
    let mut outcome = walk.tick(Vec::new());
    let mut ahead = (outcome.state, outcome.reason);
    for _ in 0..TICKS {
        if outcome.state == State::Halted {
            break;
        }
        ahead = (outcome.state, outcome.reason);
        outcome = walk.tick(Vec::new());
    }
    assert_eq!(ahead, (State::Verifying, Some(Reason::HostCap)));
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    assert_eq!((outcome.state, outcome.reason), halted);
    let resumed = walk.tick(vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!((resumed.state, resumed.reason), halted);
    let back = walk.rollback();
    let refused = walk.tick(vec![back]).decisions;
    assert_eq!(refused, [Decision::Refused(Reason::Busy)]);
}

#[test]
fn a_start_refused_under_the_zone_hold_leaves_the_hold_s_pair_and_no_release() {
    let mut walk = Walk::new();
    walk.world.inputs.operator = true;
    let mut unlisted = release(1, NEW);
    unlisted.formats.retain(|(digest, _)| *digest != OLD);
    let start = Command::Start {
        order: mint(),
        release: unlisted,
        authorization: walk.authorized(NEW),
    };
    let outcome = walk.tick(vec![start]);
    assert_eq!(outcome.decisions, [Decision::Refused(Reason::Digest)]);
    let pair = (outcome.state, outcome.reason);
    let reading = walk.gate.reading(pair, outcome.hold_alarm, None);
    assert_eq!(pair, (State::Held, Some(Reason::OperatorHold)));
    assert_eq!((reading.release, reading.rebuilt), (None, true));
}
