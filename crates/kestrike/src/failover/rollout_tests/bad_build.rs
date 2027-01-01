use super::*;
use crate::failover::report::Ended;

const S: u64 = 1_000_000;
const TICK: u64 = 10 * S;
const DARK: u64 = 5 * S;
const NAMED: u64 = 63 * S;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Build {
    Good,
    Rolls { every_us: u64 },
    Ends { after_us: u64 },
    EndsBeside { after_us: u64 },
    NeverServes,
    NamesNone,
}

#[derive(Debug, Clone, Copy)]
enum Owner {
    Down { until_us: u64, ended: Ended },
    Up { opened_us: u64, named: bool },
}

struct Zone {
    world: World,
    gate: Gate,
    owners: BTreeMap<Shard, (Owner, Build)>,
    build: Build,
    first: usize,
    restarts: usize,
    landed: BTreeMap<Host, u64>,
    waiting: Vec<Action>,
}

#[derive(Debug, PartialEq, Eq)]
struct Told {
    halt: Option<Reason>,
    reached: usize,
    done: usize,
    alarmed: bool,
}

impl Zone {
    fn new(build: Build, first: usize) -> Self {
        let mut world = World::new();
        for number in 6..=24 {
            let owner = u64::from((number - 1) % 4 + 1);
            let standby = (owner + 1) % 4 + 1;
            world.put(shard_record(number, owner, Some(standby)));
        }
        let up = |record: &ShardRecord| {
            let (opened_us, named) = (0, true);
            (record.shard, (Owner::Up { opened_us, named }, Build::Good))
        };
        let owners = world.records.values().map(up).collect();
        let bounds = Bounds::new(1, 1, TICK, 900 * S, 300 * S, 30 * S, 0, u64::MAX);
        let mut gate = Gate::new(bounds.unwrap());
        gate.rebuild([], [], None, 0).unwrap();
        Self {
            world,
            gate,
            owners,
            build,
            first,
            restarts: 0,
            landed: BTreeMap::new(),
            waiting: Vec::new(),
        }
    }

    fn turn(&mut self, at: Shard) -> bool {
        let now_us = self.world.now_us;
        let (owner, build) = self.owners[&at];
        let beside = self.world.records[&at].standby;
        let struck = match (self.build, beside.and_then(|host| self.landed.get(&host))) {
            (Build::EndsBeside { after_us }, Some(&landed_us)) => Some((landed_us, after_us)),
            _ => None,
        };
        let record = self.world.records.get_mut(&at).unwrap();
        let next = match owner {
            Owner::Down { until_us, ended } if until_us <= now_us => {
                record.attempts += 1;
                if build == Build::NeverServes {
                    let until_us = until_us + DARK;
                    self.owners
                        .insert(at, (Owner::Down { until_us, ended }, build));
                    return true;
                }
                let entry = VolumeEntry {
                    ended: Some(ended),
                    ..serving_entry(record)
                };
                self.world.entries.insert(at, entry);
                self.world.unreported.retain(|shard| *shard != at);
                Owner::Up {
                    opened_us: until_us,
                    named: false,
                }
            }
            Owner::Down { .. } => return false,
            Owner::Up { opened_us, named } => {
                let (end_us, ended) = match build {
                    Build::Ends { after_us } => (opened_us + after_us, Ended::Fault),
                    Build::Rolls { every_us } => (opened_us + every_us, Ended::Rerun),
                    Build::Good => {
                        let end = |(landed_us, after_us)| opened_us.max(landed_us) + after_us;
                        (struck.map_or(u64::MAX, end), Ended::Fault)
                    }
                    _ => (u64::MAX, Ended::Rerun),
                };
                let names = !named && build != Build::NamesNone;
                let named_us = if names { opened_us + NAMED } else { u64::MAX };
                if named_us.min(end_us) > now_us {
                    return false;
                }
                if named_us < end_us {
                    let generation = record.generation.get() as u32;
                    record.checkpoint = Some(NamedCheckpoint {
                        session: session_of(generation, record.attempts * 2),
                        ..NamedCheckpoint::default()
                    });
                    Owner::Up {
                        opened_us,
                        named: true,
                    }
                } else {
                    self.world.unreported.push(at);
                    let until_us = end_us + DARK;
                    Owner::Down { until_us, ended }
                }
            }
        };
        self.owners.insert(at, (next, build));
        true
    }

    fn deliver(&mut self) {
        let view = self.world.observation();
        let waiting = std::mem::take(&mut self.waiting);
        let (now, later): (Vec<Action>, Vec<Action>) = (waiting.into_iter())
            .partition(|action| self.gate.deliverable(action.id, &view).is_ok());
        self.waiting = later;
        for action in now {
            self.gate.sent(action.id);
            let at = action.shard.0;
            let stands = self.world.records[&at].attempts == action.shard.2;
            if !stands || !matches!(self.owners[&at].0, Owner::Up { .. }) {
                continue;
            }
            self.restarts += 1;
            let build = match self.restarts >= self.first {
                true => self.build,
                false => Build::Good,
            };
            if build != Build::Good {
                let landed_us = self.world.now_us;
                self.landed.entry(action.host).or_insert(landed_us);
            }
            let until_us = self.world.now_us + DARK;
            let ended = Ended::Rerun;
            self.owners
                .insert(at, (Owner::Down { until_us, ended }, build));
            self.world.unreported.push(at);
            self.world.hosts.get_mut(&action.host).unwrap().digest = Some(NEW);
        }
    }

    fn tick(&mut self, commands: Vec<Command>) -> TickOutcome {
        self.world.later(TICK);
        let shards: Vec<Shard> = self.owners.keys().copied().collect();
        for at in shards {
            while self.turn(at) {}
        }
        let outcome = self.gate.tick(&self.world.observation(), commands);
        self.deliver();
        self.waiting.extend(&outcome.admitted);
        outcome
    }

    fn wave(&mut self, ticks: usize) -> Told {
        self.watched(ticks, 0)
    }

    fn watched(&mut self, ticks: usize, mut look: usize) -> Told {
        let mut commands = vec![lasting(A)];
        let (mut done, mut alarmed) = (0, false);
        for _ in 0..ticks {
            self.world.inputs.operator = self.restarts == 1 && look > 0;
            look -= usize::from(self.world.inputs.operator);
            let read = self.tick(std::mem::take(&mut commands));
            assert!((read.decisions.iter()).all(|decision| *decision == Decision::Accepted));
            alarmed |= read.hold_alarm;
            if read.state == State::Halted {
                break;
            }
            if read.state == State::Done && done < 2 {
                done += 1;
                commands.extend((done == 1).then(|| lasting(B)));
            }
        }
        let reached = (self.owners.values()).filter(|(_, build)| *build != Build::Good);
        Told {
            halt: self.gate.halt(),
            reached: reached.count(),
            done,
            alarmed,
        }
    }
}

fn lasting(color: Color) -> Command {
    let mut command = start(color, release(1, NEW));
    if let Command::Start { authorization, .. } = &mut command {
        *authorization = authorization.ending(u64::MAX);
    }
    command
}

#[test]
fn a_build_whose_owners_end_halts_the_wave_and_one_whose_owners_roll_does_not() {
    let told = |halt, reached, done, alarmed| Told {
        halt,
        reached,
        done,
        alarmed,
    };
    let ended = Some(Reason::OwnerEnded);
    let late = Some(Reason::ProgressUnverified);
    let after = |seconds: u64| Build::Ends {
        after_us: seconds * S,
    };
    let beside = |seconds: u64| Build::EndsBeside {
        after_us: seconds * S,
    };
    let every = |seconds: u64| Build::Rolls {
        every_us: seconds * S,
    };
    for (build, first, wanted) in [
        (Build::Good, 1, told(None, 0, 2, false)),
        (every(70), 1, told(None, 24, 1, true)),
        (every(10), 1, told(None, 1, 0, true)),
        (after(100), 1, told(ended, 7, 0, false)),
        (after(30), 1, told(ended, 1, 0, false)),
        (after(30), 2, told(ended, 3, 0, false)),
        (after(12), 2, told(ended, 2, 0, false)),
        (beside(12), 1, told(ended, 7, 0, false)),
        (beside(30), 1, told(ended, 8, 0, false)),
        (Build::NeverServes, 2, told(late, 1, 0, true)),
        (Build::NamesNone, 1, told(None, 1, 0, true)),
        (Build::NamesNone, 2, told(None, 11, 0, true)),
    ] {
        let mut zone = Zone::new(build, first);
        assert_eq!(zone.wave(400), wanted, "{build:?} from restart {first}");
    }
}

#[test]
fn a_zone_hold_of_two_lives_behind_the_first_restart_bounds_a_build_whose_owners_end_to_one_shard()
{
    let told = |halt, reached, done, alarmed| Told {
        halt,
        reached,
        done,
        alarmed,
    };
    let ended = Some(Reason::OwnerEnded);
    let lives = [(100, 7), (300, 13)];
    for (life, reached) in lives {
        let build = Build::Ends { after_us: life * S };
        let look = 2 * (life * S + DARK) / TICK + 2;
        let free = Zone::new(build, 1).wave(800);
        assert_eq!(
            (free.halt, free.reached),
            (ended, reached),
            "a life of {life} s"
        );
        let held = Zone::new(build, 1).watched(800, look as usize);
        let alarmed = look * TICK > 300 * S;
        assert_eq!(held, told(ended, 1, 0, alarmed), "a life of {life} s");
    }
    let good = Zone::new(Build::Good, 1).watched(800, 122);
    assert_eq!(good, told(None, 0, 2, true));
}
