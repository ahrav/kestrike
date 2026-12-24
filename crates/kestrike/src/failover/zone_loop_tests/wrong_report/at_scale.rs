use std::collections::VecDeque;

use super::*;
use crate::failover::zone_loop::config::{
    ATTACH_STARTS_PER_WINDOW, ENROLL_INFLIGHT_MAX, HOST_ROLES_MAX,
};
use crate::failover::zone_loop::plan::{Step, Unit};
use crate::failover::zone_loop::status::Blocker;
use crate::net::ownership::Shard;

#[derive(Debug, Clone, Copy)]
struct Wave {
    size: (u64, u32),
    units: u64,
    pick: Pick,
    delay: usize,
    window: u32,
    inflight: u32,
    lose: bool,
    recovery: usize,
    era: u32,
    idle_fails: bool,
    leaves_out: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    None,
    Share(u64, u64, u64),
    Color(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Wait {
    Evidence,
    NoHost,
    InFlight,
    Blocked,
    BehindUnits,
    BehindWindow,
    Other,
}

#[derive(Debug, Default)]
struct Tally {
    waits: BTreeMap<Wait, usize>,
    rows: BTreeMap<String, usize>,
    most_behind: usize,
    first_full: Option<usize>,
    held_blocked: Vec<usize>,
    full: usize,
    stalled: usize,
    busy: Vec<usize>,
    began: BTreeMap<u32, (usize, usize)>,
    blocked: BTreeMap<u32, (usize, usize)>,
    starts: BTreeMap<(Shard, Host, VolumeId), usize>,
    started: usize,
    planned: usize,
    last_full: Option<usize>,
}

struct Scene {
    lab: Lab,
    wave: Wave,
    queues: BTreeMap<u64, VecDeque<(u32, usize)>>,
    restarted: Vec<u64>,
    restart_tick: Option<usize>,
    brought: usize,
    tally: Tally,
}

fn partition(hosts: u64) -> Vec<u64> {
    (1..=hosts).filter(|number| number % 3 == 0).collect()
}

impl Scene {
    fn settled(wave: Wave) -> Self {
        let (hosts, shards) = wave.size;
        let mut config = config_of(shards as usize);
        config.attach_starts_per_window = wave.window;
        config.enroll_inflight_max = wave.inflight;
        let mut lab = Lab::with_config(hosts, shards, 1, config).with_agents();
        lab.units = wave.units;
        let mut ticks = 0;
        while lab.figures.bare.last() != Some(&0) {
            lab.round();
            ticks += 1;
            assert!(ticks < 900, "the bring-up settles");
        }
        println!("   bring-up of {:?} settled at tick {ticks}", wave.size);
        let window = lab.config().attach_window_us / lab.config().tick_us;
        for _ in 0..=window {
            lab.round();
        }
        assert_eq!(lab.figures.bare.last(), Some(&0));
        lab.cure = (false, wave.idle_fails);
        lab.leaves_out = wave.leaves_out;
        lab.restart_counts();
        Self {
            lab,
            wave,
            queues: BTreeMap::new(),
            restarted: Vec::new(),
            restart_tick: None,
            brought: ticks,
            tally: Tally::default(),
        }
    }

    fn alive(&self) -> Vec<u64> {
        let hosts = 1..=self.lab.cell.fixture.hosts;
        hosts
            .filter(|number| !self.lab.dead.contains(number))
            .collect()
    }

    fn succeed(&mut self) {
        for number in 1..=self.lab.cell.fixture.shards {
            let record = self.lab.cell.shard(number);
            if !self.lab.dead.contains(&record.owner.get()) {
                continue;
            }
            let volume = self.lab.cell.volume(number);
            let able = |named: &Host| {
                !self.lab.dead.contains(&named.get())
                    && volume.live(*named).is_some()
                    && volume.enrolled(*named).is_some()
            };
            if let Some(named) = record.standby.filter(able) {
                super::super::actuate::take_over(&self.lab.cell, number);
                self.lab.moved.push(number);
                if self.wave.recovery > 0 {
                    let queue = self.queues.entry(named.get()).or_default();
                    queue.push_back((number, self.wave.recovery));
                }
            }
        }
    }

    fn lose(&mut self, lost: &[u64]) {
        for &number in lost {
            self.lab.cell.lose(number);
            self.lab.dead.push(number);
        }
        self.succeed();
    }

    fn restart(&mut self) {
        let alive = self.alive();
        let picked = alive.iter().enumerate();
        self.restarted = picked
            .filter(|(at, number)| match self.wave.pick {
                Pick::None => false,
                Pick::Share(part, of, from) => (*at as u64 + from) % of < part,
                Pick::Color(color) => **number % 2 == color,
            })
            .map(|(_, number)| *number)
            .collect();
        let mut client = owner(self.lab.cell.store());
        for number in 1..=self.lab.cell.fixture.shards {
            let owned = self.lab.cell.shard(number).owner.get();
            if !self.restarted.contains(&owned) {
                continue;
            }
            let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
            client.bump(&read.unwrap()).unwrap();
            if self.wave.recovery > 0 {
                let queue = self.queues.entry(owned).or_default();
                queue.retain(|(held, _)| *held != number);
                queue.push_back((number, self.wave.recovery));
            }
        }
        if self.wave.era != ERA {
            let hosts = self.lab.cell.fixture.hosts;
            for &number in &self.restarted {
                self.lab.cell.fixture.eras.insert(number, self.wave.era);
                let agents = self.lab.agents.as_mut().unwrap();
                agents.insert(number, agent_of(number, hosts, self.wave.era));
            }
        }
    }

    fn advance(&mut self) {
        let units = self.wave.units as usize;
        for queue in self.queues.values_mut() {
            for running in queue.iter_mut().take(units) {
                running.1 = running.1.saturating_sub(1);
            }
            queue.retain(|(_, left)| *left > 0);
        }
        self.queues.retain(|_, queue| !queue.is_empty());
    }

    fn snap(&self) -> Snap {
        let shards = 1..=self.lab.cell.fixture.shards;
        let records: Vec<ShardRecord> = shards.map(|number| self.lab.cell.shard(number)).collect();
        let census = census_of(self.lab.cell.store());
        let slots: BTreeMap<u32, u64> = (census.iter())
            .flat_map(|census| census.entries())
            .map(|(shard, entry)| (shard.get(), entry.host.get()))
            .collect();
        Snap { records, slots }
    }

    fn full(&self, number: u64) -> bool {
        let held = self.queues.get(&number).map_or(0, VecDeque::len);
        held as u64 >= self.wave.units
    }

    fn could(&self, snap: &Snap, number: u32) -> usize {
        let config = self.lab.config();
        let owner = snap.records[number as usize - 1].owner.get();
        let fresh = self.lab.dead.contains(&owner);
        let eras = &self.lab.cell.fixture.eras;
        let takes = |candidate: &u64| {
            let candidate = *candidate;
            let placed = fresh || (candidate % 3 != owner % 3 && candidate % 2 != owner % 2);
            let owned = (snap.records.iter())
                .filter(|record| record.owner.get() == candidate)
                .count();
            let named = (snap.slots.iter())
                .filter(|(shard, slot)| **slot == candidate && **shard != number)
                .count();
            candidate != owner
                && placed
                && eras.get(&candidate).copied().unwrap_or(ERA) >= MIN_ERA
                && !self.full(candidate)
                && named < config.standbys_per_host_max as usize
                && owned + named < HOST_ROLES_MAX as usize
        };
        self.alive().into_iter().filter(takes).count()
    }
}

struct Snap {
    records: Vec<ShardRecord>,
    slots: BTreeMap<u32, u64>,
}

impl Scene {
    fn step(&mut self, tick: usize) {
        let behind = |full: usize| full + 1 + self.wave.delay == tick;
        let due = match self.wave.lose {
            true => self.tally.first_full.is_some_and(behind),
            false => tick == 1,
        };
        if due && self.wave.pick != Pick::None {
            self.restart_tick = Some(tick);
            self.restart();
        }
        let held = |(number, queue): (&u64, &VecDeque<(u32, usize)>)| (*number, queue.len() as u64);
        self.lab.busy = self.queues.iter().map(held).collect();
        let recovering = self.queues.values().flatten();
        self.lab.recovering = recovering.map(|(number, _)| *number).collect();
        let snap = self.snap();
        let (survey, _) = self.lab.round();
        self.count(tick, &snap, &survey);
        self.succeed();
        self.advance();
    }

    fn count(&mut self, tick: usize, snap: &Snap, survey: &Survey) {
        let config = self.lab.config();
        let max = config.enroll_inflight_max as usize;
        let window = (config.attach_window_us / config.tick_us) as usize;
        let plan = survey.plan();
        self.tally.starts.retain(|_, at| *at + window > tick);
        let windowed = self.tally.starts.len() >= config.attach_starts_per_window as usize;
        for start in &plan.starts {
            if !self.tally.starts.contains_key(start) {
                self.tally.starts.insert(*start, tick);
                self.tally.started += 1;
            }
        }
        self.tally.planned += plan.starts.len();
        let busy = (self.alive().iter())
            .filter(|number| self.full(**number))
            .count();
        self.tally.busy.push(busy);
        if busy > 0 {
            self.tally.last_full = Some(tick);
        }
        let enrolls = |step: &Step| {
            matches!(
                step,
                Step::Reserve { .. }
                    | Step::RecordAttach { .. }
                    | Step::Attach { .. }
                    | Step::Designate { .. }
            )
        };
        if plan.inflight >= max {
            self.tally.full += 1;
            self.tally.first_full.get_or_insert(tick);
            let idle = plan.starts.is_empty() && !plan.steps.iter().any(enrolls);
            self.tally.stalled += usize::from(idle);
        }
        let mut behind = 0;
        let blocked = |row: &&crate::failover::zone_loop::plan::ShardPlan| {
            row.unit == Unit::Held && row.blocker.is_some()
        };
        self.tally
            .held_blocked
            .push(plan.shards.iter().filter(blocked).count());
        for row in &plan.shards {
            let number = row.shard.get();
            if self.lab.covered(number) {
                continue;
            }
            let could = self.could(snap, number);
            self.tally.began.entry(number).or_insert((tick, could));
            let held = matches!(
                row.blocker,
                Some(Blocker::Headroom | Blocker::NoEligibleHost)
            );
            let free = row.blocker.is_none();
            let evidence = matches!(
                row.blocker,
                Some(Blocker::LossUnconfirmed | Blocker::OwnerNotReady)
            );
            let wait = match () {
                () if evidence => Wait::Evidence,
                () if could == 0 => Wait::NoHost,
                () if held => Wait::Blocked,
                () if free && row.unit == Unit::Held => Wait::InFlight,
                () if free && plan.inflight >= max => Wait::BehindUnits,
                () if free && windowed => Wait::BehindWindow,
                () => Wait::Other,
            };
            behind += usize::from(wait == Wait::BehindUnits);
            if wait == Wait::Blocked {
                let seen = self.tally.blocked.entry(number).or_insert((0, could));
                *seen = (seen.0 + 1, seen.1.min(could));
            }
            *self.tally.waits.entry(wait).or_default() += 1;
            let state = match row.state {
                ShardState::Enrolling { phase, .. } => format!("Enrolling {phase:?}"),
                other => format!("{other:?}"),
            };
            let label = format!("{wait:?} | {:?} | {state} | {:?}", row.unit, row.blocker);
            *self.tally.rows.entry(label).or_default() += 1;
        }
        self.tally.most_behind = self.tally.most_behind.max(behind);
    }

    fn run(self) -> Self {
        let lost = match self.wave.lose {
            true => partition(self.wave.size.0),
            false => Vec::new(),
        };
        self.run_without(&lost, RUN)
    }

    fn run_without(mut self, lost: &[u64], ticks: usize) -> Self {
        self.lose(lost);
        for tick in 0..ticks {
            self.step(tick);
        }
        self
    }

    fn times(&self, ticks: usize) -> f64 {
        let config = self.lab.config();
        ticks as f64 / (config.standby_target_us / config.tick_us) as f64
    }

    fn waited(&self, wait: Wait) -> usize {
        self.tally.waits.get(&wait).copied().unwrap_or(0)
    }

    fn show(&self, name: &str, verbose: bool) {
        let figures = &self.lab.figures;
        let (needs, last) = (self.tally.began.len(), figures.last());
        let wave = &self.wave;
        let cure = match (wave.idle_fails, wave.leaves_out) {
            (true, true) => "IDLE_FAILS and LEAVES_OUT",
            (true, false) => "IDLE_FAILS",
            _ => "base",
        };
        println!(
            "== {:?} units {} | {name} | recovery {} ticks | window {} | in flight {} | {cure}",
            wave.size, wave.units, wave.recovery, wave.window, wave.inflight
        );
        let late = |tick: &&usize| self.times(**tick) > 1.0;
        println!(
            "   needs {needs}; last settled at tick {last} ({:.2} x target); past the target {}; never {:?}; shard-ticks bare {}, overdue {}",
            self.times(last),
            figures.settled.values().filter(late).count() + self.lab.never().len(),
            self.lab.never(),
            figures.wait_ticks(),
            figures.overdue
        );
        let ends = self.tally.last_full.map(|tick| tick + 1);
        println!(
            "   restart at tick {:?} of {} hosts; hosts full at tick 0: {}, most: {}; no host full from tick {:?}",
            self.restart_tick,
            self.restarted.len(),
            self.tally.busy[0],
            self.tally.busy.iter().max().unwrap(),
            ends
        );
        let began = self.tally.began.values();
        let none = began.clone().filter(|(_, could)| *could == 0).count();
        let fewest = began.map(|(_, could)| *could).min().unwrap_or(0);
        println!(
            "   began to wait with no host able to take it: {none} of {needs}; fewest able hosts {fewest}"
        );
        println!(
            "   shard-ticks: evidence {}, no host {}, blocked {}, in flight {}, behind units {}, behind window {}, other {}",
            self.waited(Wait::Evidence),
            self.waited(Wait::NoHost),
            self.waited(Wait::Blocked),
            self.waited(Wait::InFlight),
            self.waited(Wait::BehindUnits),
            self.waited(Wait::BehindWindow),
            self.waited(Wait::Other)
        );
        println!(
            "   blocked (shard: ticks, fewest able hosts) {:?}; most behind units on one tick {}; ticks with {} units counted {}, stalled {}; starts planned {}, of them new in the window {}; attach calls {}",
            self.tally.blocked,
            self.tally.most_behind,
            self.lab.config().enroll_inflight_max,
            self.tally.full,
            self.tally.stalled,
            self.tally.planned,
            self.tally.started,
            figures.attaches
        );
        if verbose {
            for (label, count) in &self.tally.rows {
                println!("   {count:>6} {label}");
            }
        }
        let world = &self.lab.cell.fixture.world;
        assert!(self.lab.cell.breaks.is_empty() && world.breaks.is_empty());
    }
}

const OLD: u32 = MIN_ERA - 1;

fn wave(size: (u64, u32), units: u64, idle_fails: bool) -> Wave {
    Wave {
        size,
        units,
        pick: Pick::None,
        delay: 0,
        window: ATTACH_STARTS_PER_WINDOW,
        inflight: ENROLL_INFLIGHT_MAX,
        lose: true,
        recovery: 0,
        era: ERA,
        idle_fails,
        leaves_out: false,
    }
}

const SMALL: (u64, u32) = (30, 24);
const LARGE: (u64, u32) = (30, 72);
const ALL: Pick = Pick::Share(1, 1, 0);

fn row(name: &str, wave: Wave) -> Scene {
    let scene = Scene::settled(wave).run();
    scene.show(name, true);
    scene
}

fn late(scene: &Scene) -> usize {
    let settled = scene.lab.figures.settled.values();
    settled.filter(|tick| scene.times(**tick) > 1.0).count() + scene.lab.never().len()
}

#[test]
fn a_partition_loss_among_roomy_hosts_settles_at_the_rate_of_the_start_window() {
    let small = row("no recovery", wave(SMALL, 1, false));
    assert_eq!((small.tally.began.len(), late(&small)), (16, 0));
    assert!(small.lab.figures.last() <= 20);
    let large = row("no recovery", wave(LARGE, 1, false));
    assert_eq!((small.brought, large.brought), (71, 251));
    assert_eq!((large.tally.began.len(), late(&large)), (48, 32));
    assert!((130..=140).contains(&large.lab.figures.last()));
    assert!(large.waited(Wait::BehindWindow) > 3 * large.waited(Wait::BehindUnits));
    assert_eq!(large.waited(Wait::NoHost) + large.waited(Wait::Blocked), 0);
    let wide = Wave {
        window: 64,
        ..wave(LARGE, 1, false)
    };
    let wide = row("no recovery, 64 starts a window", wide);
    assert_eq!((late(&wide), wide.waited(Wait::BehindWindow)), (0, 0));
    assert!(wide.lab.figures.last() <= 50);
    let seven = Wave {
        inflight: 7,
        ..wave(LARGE, 1, false)
    };
    let seven = row("no recovery, 7 units", seven);
    assert!(late(&seven) >= 30 && seven.lab.figures.last() >= 130);
    let both = Wave {
        window: 64,
        inflight: 7,
        ..wave(LARGE, 1, false)
    };
    let both = row("no recovery, 64 starts a window and 7 units", both);
    assert!(late(&both) == 0 && both.lab.figures.last() <= 30);
    let unlost = Wave {
        pick: ALL,
        recovery: 30,
        lose: false,
        ..wave(LARGE, 1, false)
    };
    let unlost = row("all restart, no host ends", unlost);
    assert_eq!((unlost.restarted.len(), unlost.tally.began.len()), (30, 0));
}

#[test]
fn takeover_recoveries_delay_a_wave_by_their_own_length() {
    let twin = row("no recovery", wave(LARGE, 1, false));
    for recovery in [30, 90] {
        for idle_fails in [false, true] {
            let wave = Wave {
                recovery,
                ..wave(LARGE, 1, idle_fails)
            };
            let full = row("takeover recoveries", wave);
            let began = full.tally.began.values();
            assert_eq!(began.filter(|(_, could)| *could == 0).count(), 48);
            assert_eq!(full.tally.busy[0], 20);
            assert_eq!(full.waited(Wait::Blocked), 0);
            assert_eq!(full.lab.figures.last(), twin.lab.figures.last() + recovery);
        }
        let two = Wave {
            recovery,
            ..wave(LARGE, 2, false)
        };
        let two = row("takeover recoveries", two);
        assert_eq!(two.lab.figures.last(), twin.lab.figures.last());
        let small = Wave {
            recovery,
            ..wave(SMALL, 1, false)
        };
        let small = row("takeover recoveries", small);
        assert_eq!((small.tally.busy[0], small.waited(Wait::NoHost)), (8, 0));
        assert!(small.lab.figures.last() <= 20);
    }
}
#[test]
fn a_restart_wave_keeps_the_slots_in_flight_on_their_full_hosts_for_the_length_of_the_recoveries() {
    let restarted = |size, (recovery, delay), (idle_fails, leaves_out)| {
        let wave = Wave {
            pick: ALL,
            delay,
            recovery,
            leaves_out,
            ..wave(size, 1, idle_fails)
        };
        row("all restart", wave)
    };
    let cures = [(false, false), (true, false), (true, true)];
    for recovery in [30, 90] {
        for cure in cures {
            let scene = restarted(SMALL, (recovery, 3), cure);
            let blocked: Vec<(usize, usize)> = scene.tally.blocked.values().copied().collect();
            assert_eq!(blocked.len(), 4, "{blocked:?}");
            let length = |(ticks, could): &(usize, usize)| *ticks == recovery && *could >= 1;
            assert!(blocked.iter().all(length), "{blocked:?}");
            assert_eq!(scene.tally.held_blocked.iter().max(), Some(&0));
            let (never, last) = (scene.lab.never().len(), scene.lab.figures.last());
            let calls = scene.lab.figures.attaches;
            match (recovery, cure) {
                (90, (true, false)) => {
                    assert_eq!((never, calls), (4, 12));
                    assert!(scene.tally.planned > 3000);
                }
                _ => assert_eq!((never, calls), (0, 16), "last {last}"),
            }
        }
    }
    let [base, idle, both] = cures.map(|cure| restarted(LARGE, (90, 0), cure));
    assert_eq!((base.tally.planned, base.lab.figures.attaches), (52, 48));
    assert_eq!(idle.lab.figures.attaches, 48);
    assert!(idle.tally.planned > 5 * base.tally.planned);
    assert!(idle.lab.figures.last() > base.lab.figures.last() + 40);
    assert!(both.lab.never().is_empty());
}

#[test]
fn a_rollback_wave_keeps_its_reserved_slots_to_the_end_of_the_run_and_the_idle_rule_ends_them() {
    let rolled = |size, pick, idle_fails| {
        let wave = Wave {
            pick,
            delay: 3,
            recovery: 3,
            era: OLD,
            ..wave(size, 1, idle_fails)
        };
        row("a rollback", wave)
    };
    let cases = [
        (SMALL, Pick::Share(2, 3, 2), 3, 98),
        (LARGE, Pick::Share(1, 3, 2), 2, 186),
    ];
    for (size, pick, never, ends) in cases {
        let (base, idle) = (rolled(size, pick, false), rolled(size, pick, true));
        assert_eq!(base.lab.never().len(), never);
        for number in base.lab.never() {
            let (ticks, could) = base.tally.blocked[&number];
            assert!(
                ticks >= 890 && could >= 1,
                "shard {number}: {ticks} {could}"
            );
        }
        assert!((1..=2).contains(base.tally.held_blocked.last().unwrap()));
        assert!(idle.lab.never().is_empty());
        assert_eq!(idle.lab.figures.last(), ends);
        assert_eq!(idle.tally.held_blocked.last(), Some(&0));
    }
    let color = rolled(LARGE, Pick::Color(0), false);
    let unhosted = (color.lab.never().iter())
        .filter(|number| !color.tally.blocked.contains_key(number))
        .count();
    assert_eq!((color.lab.never().len(), unhosted), (22, 22));
    assert_eq!(color.tally.held_blocked.last(), Some(&2));
}

fn swept(size: (u64, u32)) {
    let picks = [
        Pick::Share(1, 3, 0),
        Pick::Share(1, 3, 1),
        Pick::Share(1, 3, 2),
        Pick::Share(2, 3, 0),
        Pick::Share(2, 3, 1),
        Pick::Share(2, 3, 2),
        Pick::Color(0),
        Pick::Color(1),
        ALL,
    ];
    let (mut held, mut kept) = (0, 0);
    for (recovery, era) in [(30, ERA), (3, OLD)] {
        for pick in picks {
            for delay in 0..5 {
                for idle_fails in [false, true] {
                    let wave = Wave {
                        pick,
                        delay,
                        recovery,
                        era,
                        ..wave(size, 1, idle_fails)
                    };
                    let scene = Scene::settled(wave).run();
                    let cure = if idle_fails { "idle" } else { "base" };
                    let units = &scene.tally.held_blocked;
                    let (most, end) = (*units.iter().max().unwrap(), *units.last().unwrap());
                    let long = scene.tally.blocked.values();
                    let long = long.filter(|(ticks, _)| *ticks >= recovery.max(30)).count();
                    println!(
                        "SWEEP {size:?} R{recovery} era{era} {pick:?} delay {delay} {cure}: last {} never {} blocked {:?} units held under a blocker: most {most} at the end {end} behind-units {} no-host {} starts planned {}",
                        scene.lab.figures.last(),
                        scene.lab.never().len(),
                        scene.tally.blocked,
                        scene.waited(Wait::BehindUnits),
                        scene.waited(Wait::NoHost),
                        scene.tally.planned
                    );
                    assert_eq!(scene.tally.stalled, 0);
                    assert!(!idle_fails || end == 0);
                    (held, kept) = (held.max(most), kept.max(long));
                }
            }
        }
    }
    println!(
        "SWEEP {size:?}: most units held under a blocker {held}; most shards blocked for the cause's length {kept}"
    );
    assert!(held <= 2 && kept <= 4);
}

#[test]
fn no_restart_or_rollback_wave_of_the_small_zone_holds_more_than_two_units_or_four_shards() {
    swept(SMALL);
}

#[test]
fn no_restart_or_rollback_wave_of_the_large_zone_holds_more_than_two_units_or_four_shards() {
    swept(LARGE);
}

fn losses(name: &str, lost: impl Iterator<Item = Vec<u64>>) -> Vec<(usize, usize, usize)> {
    let mut seen = Vec::new();
    for hosts in lost {
        let scene = Scene::settled(wave(LARGE, 1, false)).run_without(&hosts, 240);
        let needs = scene.tally.began.len();
        let (last, unsettled) = (scene.lab.figures.last(), scene.lab.never().len());
        println!(
            "LOSS {name} {hosts:?}: needs {needs}, last settled at tick {last} ({:.2} x target), past the target {}, unsettled at tick 240: {unsettled}",
            scene.times(last),
            late(&scene)
        );
        seen.push((needs, last, late(&scene)));
    }
    let needs = seen.iter().map(|(needs, ..)| *needs);
    println!(
        "LOSS {name}: {} runs; needs {:?} to {:?}; latest last settle {:?}; runs with a shard past the target {}",
        seen.len(),
        needs.clone().min(),
        needs.max(),
        seen.iter().map(|(_, last, _)| *last).max(),
        seen.iter().filter(|(.., late)| *late > 0).count()
    );
    seen
}

#[test]
fn the_loss_of_one_host_of_the_large_zone_makes_fewer_needs_than_one_window_admits() {
    let seen = losses("one host", (1..=30).map(|host| vec![host]));
    assert!(
        seen.iter()
            .all(|(needs, _, late)| *needs <= 16 && *late == 0)
    );
}

#[test]
fn the_loss_of_two_hosts_of_the_large_zone_makes_fewer_needs_than_one_window_admits() {
    let pairs = (1..=30u64)
        .flat_map(|host| [1, 2, 3, 6].map(|step| vec![host, (host - 1 + step) % 30 + 1]));
    let seen = losses("two hosts", pairs);
    assert!(
        seen.iter()
            .all(|(needs, _, late)| *needs <= 16 && *late == 0)
    );
}
