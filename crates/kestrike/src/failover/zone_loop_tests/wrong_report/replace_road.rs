use super::super::observe::error;
use super::super::replace::{peer, receipt, record_of};
use super::super::world::AttachFault;
use super::*;
use crate::failover::reconcile::OperatorRelease;
use crate::failover::zone_loop::evidence::InstanceState;
use crate::failover::zone_loop::plan::Step;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Created,
    Recorded,
    Requested,
    Unanswered,
    Attached,
    Named,
    Flipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    HostEnds,
    HostStops { back_after: usize },
    HostSilent,
    OwnerDeposed,
    VolumeLost,
}

#[derive(Debug, Clone, Copy)]
struct Script {
    size: (u64, u32),
    first: u32,
    second: u32,
    stage: Stage,
    fault: Fault,
    second_after: usize,
    holds: bool,
    abandons: bool,
    frees: bool,
    releases_after: Option<usize>,
    restarts_after: Option<usize>,
    lands_after: Option<usize>,
    ticks: usize,
}

#[derive(Debug, Default)]
struct Shown {
    rows: BTreeMap<String, usize>,
    verdicts: BTreeMap<String, usize>,
    overdue: usize,
    lost_at: Option<usize>,
    flipped_at: Option<usize>,
    served_since: Option<usize>,
}

struct Road {
    lab: Lab,
    script: Script,
    tick: usize,
    origin: BTreeMap<u32, u64>,
    shown: BTreeMap<u32, Shown>,
    staged_at: Option<usize>,
    ended: Option<u64>,
    attacher: Option<u64>,
    made: Option<VolumeId>,
    able: Option<usize>,
    unlanded: bool,
    released: Vec<u32>,
    moves: Vec<(usize, u32, u64, u64)>,
}

impl Road {
    fn settled(script: Script) -> Self {
        let (hosts, _) = script.size;
        let mut lab = zone(script.size, hosts, Maker::Agent);
        let mut ticks = 0;
        while lab.figures.bare.last() != Some(&0) {
            lab.round();
            ticks += 1;
            assert!(ticks < 900, "the bring-up settles");
        }
        let config = lab.config();
        lab = lab.run((config.attach_window_us / config.tick_us) as usize + 1);
        assert_eq!(lab.figures.bare.last(), Some(&0));
        lab.restart_counts();
        cures::ABANDONS.set(script.abandons);
        cures::FREES.set(script.frees);
        let mut road = Self {
            lab,
            script,
            tick: 0,
            origin: BTreeMap::new(),
            shown: BTreeMap::new(),
            staged_at: None,
            ended: None,
            attacher: None,
            made: None,
            able: None,
            unlanded: false,
            released: Vec::new(),
            moves: Vec::new(),
        };
        road.lose_volume(script.first);
        road
    }

    fn lose_volume(&mut self, number: u32) {
        let record = self.lab.cell.shard(number);
        self.origin.insert(number, record.generation.get());
        self.lab.cell.fixture.world.volume(record.active, error());
        self.shown.entry(number).or_default().lost_at = Some(self.tick);
        if self.script.holds && number == self.script.first {
            let mut held = super::super::observe::entry(
                "vol-0a",
                number,
                record.generation.get(),
                record.attempts,
            );
            held.volume = record.active;
            held.phase = Some(Phase::Held);
            self.lab.wrong = record.owner.get();
            self.lab.deposed = Some(held);
        }
    }

    fn end(&mut self, number: u64) {
        self.lab.cell.lose(number);
        self.lab.dead.push(number);
        self.ended = Some(number);
    }

    fn set_instance(&mut self, number: u64, state: InstanceState) {
        let mut found = self.lab.cell.fixture.world.instances.iter_mut();
        let listed = found.find(|listed| listed.instance == instance(number));
        listed.unwrap().state = state;
    }

    fn stop(&mut self, number: u64) {
        self.set_instance(number, InstanceState::Stopped);
        self.lab.cell.silent.push(number);
        self.lab.dead.push(number);
        self.ended = Some(number);
    }

    fn start(&mut self, number: u64) {
        self.set_instance(number, InstanceState::Running);
        self.lab.cell.silent.retain(|silent| *silent != number);
        self.lab.dead.retain(|dead| *dead != number);
    }

    fn release(&mut self) {
        let cell = &self.lab.cell;
        for number in [self.script.first, self.script.second] {
            let Some(held) = receipt(cell, number).filter(|held| held.held) else {
                continue;
            };
            let released = peer(cell).release_hold(&OperatorRelease::diagnosed(), held.request);
            assert!(released.unwrap().value().released);
            self.released.push(number);
        }
    }
}

impl Road {
    fn succeed(&mut self) {
        for number in 1..=self.lab.cell.fixture.shards {
            let record = self.lab.cell.shard(number);
            let from = record.owner.get();
            if self.lab.dead.contains(&from) && self.lab.covered(number) {
                let to = super::super::actuate::take_over(&self.lab.cell, number);
                self.lab.moved.push(number);
                self.moves.push((self.tick, number, from, to.get()));
            }
        }
    }

    fn round(&mut self) {
        self.succeed();
        let (survey, outcomes) = self.lab.round();
        self.tick += 1;
        let watched = [self.script.first, self.script.second];
        for row in &survey.status().shards {
            let number = row.shard.get();
            if !watched.contains(&number) {
                continue;
            }
            let shown = self.shown.entry(number).or_default();
            let label = format!("{:?}, {:?}", row.state, row.blocker);
            *shown.rows.entry(label).or_default() += 1;
            shown.overdue += usize::from(row.overdue);
        }
        for outcome in &outcomes {
            let Step::Replace { shard, host, .. } = outcome.step else {
                continue;
            };
            let shown = self.shown.entry(shard.get()).or_default();
            let on = host.map(Host::get);
            let label = format!("{:?} {:?} on {on:?}", outcome.verdict, outcome.replaced);
            *shown.verdicts.entry(label).or_default() += 1;
        }
        self.observe();
    }

    fn healthy(&self, number: u32) -> bool {
        let record = self.lab.cell.shard(number);
        let rows = self.lab.cell.fixture.world.volumes.iter();
        let listed = rows.clone().find(|row| row.volume == record.active);
        let sound = listed.is_some_and(|row| row.condition != error());
        sound && !self.lab.dead.contains(&record.owner.get())
    }

    fn observe(&mut self) {
        for number in [self.script.first, self.script.second] {
            let Some(&origin) = self.origin.get(&number) else {
                continue;
            };
            let flipped = self.lab.cell.shard(number).generation.get() > origin;
            let healthy = self.healthy(number);
            let tick = self.tick;
            let shown = self.shown.entry(number).or_default();
            if flipped {
                shown.flipped_at.get_or_insert(tick);
            }
            match healthy {
                true => {
                    shown.served_since.get_or_insert(tick);
                }
                false => shown.served_since = None,
            }
        }
        if let Some(staged) = self.staged_at {
            if self.tick == staged + self.script.second_after {
                self.lose_volume(self.script.second);
            }
            let second = staged + self.script.second_after;
            if self
                .script
                .releases_after
                .is_some_and(|after| self.tick == second + after)
            {
                self.release();
            }
            if self
                .script
                .restarts_after
                .is_some_and(|after| self.tick == staged + after)
            {
                self.lab.cell.restart();
            }
            if let (Some(after), Some(made), Some(host)) =
                (self.script.lands_after, self.made, self.attacher)
                && self.tick == staged + after
            {
                self.lab.cell.fixture.world.attach(made, instance(host));
            }
            if let (Fault::HostStops { back_after }, Some(host)) = (self.script.fault, self.ended)
                && self.tick == staged + back_after
            {
                self.start(host);
            }
            return;
        }
        self.stage();
    }
}

impl Road {
    fn stage(&mut self) {
        let first = self.script.first;
        let cell = &self.lab.cell;
        let Some(made) = receipt(cell, first).and_then(|held| held.phase.volume()) else {
            return;
        };
        let record = cell.shard(first);
        let event = record_of(cell, made).events.first().map(|event| event.host);
        let rows = cell.fixture.world.volumes.iter();
        let listed = rows.clone().find(|row| row.volume == made);
        let attached = listed.is_some_and(|row| !row.attachments.is_empty());
        let asked = (cell.attach_calls().iter()).any(|(volume, _)| *volume == made);
        let reached = match self.script.stage {
            Stage::Created => true,
            Stage::Recorded => event.is_some(),
            Stage::Requested | Stage::Unanswered => asked,
            Stage::Attached => attached,
            Stage::Named => record.spare.is_some_and(|(spare, _)| spare == made),
            Stage::Flipped => record.active == made,
        };
        let reply = match self.script.stage {
            Stage::Requested => Some(AttachFault::Unlanded),
            Stage::Unanswered => Some(AttachFault::Unknown { attached: false }),
            _ => None,
        };
        if let (Some(reply), true, false) = (reply, event.is_some(), self.unlanded) {
            self.unlanded = true;
            let faults = &mut self.lab.cell.fixture.world.faults;
            faults.attach.push_back(reply);
        }
        if !reached {
            return;
        }
        self.staged_at = Some(self.tick);
        let host = event.unwrap_or(record.owner).get();
        self.attacher = Some(host);
        self.made = Some(made);
        match self.script.fault {
            Fault::None => {}
            Fault::HostEnds => self.end(host),
            Fault::HostStops { .. } => self.stop(host),
            Fault::HostSilent => {
                self.lab.cell.silent.push(host);
                self.ended = Some(host);
            }
            Fault::OwnerDeposed => {
                let to = super::super::actuate::take_over(&self.lab.cell, first);
                self.lab.moved.push(first);
                self.moves
                    .push((self.tick, first, record.owner.get(), to.get()));
            }
            Fault::VolumeLost => self.lab.cell.fixture.world.volume(made, error()),
        }
        let roles = self.lab.roles();
        let max = crate::failover::zone_loop::config::HOST_ROLES_MAX as usize;
        let fits = |number: &u64| {
            let held = roles
                .get(number)
                .map_or(0, |(owned, named)| owned.len() + named.len());
            *number != host && !self.lab.dead.contains(number) && held < max
        };
        self.able = Some((1..=self.lab.cell.fixture.hosts).filter(fits).count());
    }

    fn run(script: Script) -> Self {
        let mut road = Self::settled(script);
        for _ in 0..script.ticks {
            road.round();
        }
        cures::ABANDONS.set(false);
        cures::FREES.set(false);
        let world = &road.lab.cell.fixture.world;
        assert!(
            road.lab.cell.breaks.is_empty(),
            "{:?}",
            road.lab.cell.breaks
        );
        assert!(world.breaks.is_empty(), "{:?}", world.breaks);
        road
    }

    fn show(&self, name: &str) {
        let script = &self.script;
        let cell = &self.lab.cell;
        println!(
            "== {name}: {:?}, {:?} at {:?}",
            script.size, script.fault, script.stage
        );
        println!(
            "   stage at tick {:?}; attach host {:?}; ended host {:?}; hosts that could attach {:?}",
            self.staged_at, self.attacher, self.ended, self.able
        );
        println!("   takeovers (tick, shard, from, to): {:?}", self.moves);
        for number in [script.first, script.second] {
            let Some(shown) = self.shown.get(&number) else {
                continue;
            };
            let record = cell.shard(number);
            let held = receipt(cell, number);
            let made = held.as_ref().and_then(|held| held.phase.volume());
            let state = made.map(|made| record_of(cell, made).state);
            println!(
                "   shard {number}: lost at {:?}, flipped at {:?}, sound volume and live owner since {:?}, overdue ticks {}",
                shown.lost_at, shown.flipped_at, shown.served_since, shown.overdue
            );
            println!(
                "     record: owner {}, standby {:?}, spare {:?}; receipt {:?}; replacement state {state:?}",
                record.owner.get(),
                record.standby.map(Host::get),
                record.spare.map(|(_, host)| host.get()),
                held.map(|held| (held.attempt, held.phase, held.held)),
            );
            for (label, count) in &shown.rows {
                println!("     row {count:>4} x {label}");
            }
            for (label, count) in &shown.verdicts {
                println!("     step {count:>4} x {label}");
            }
        }
        let made = cell.fixture.world.provider.created.len();
        let events = &cell.zone.telemetry.events;
        println!(
            "   volumes the provider made: {made}; holds released for {:?}; step errors {:?}; decisions {:?}",
            self.released, events.errors, events.decisions
        );
    }
}

impl Road {
    fn steps(&self, number: u32, part: &str) -> usize {
        let shown = self.shown.get(&number);
        let labels = shown.into_iter().flat_map(|shown| shown.verdicts.iter());
        let counts = labels.filter(|(label, _)| label.contains(part));
        counts.map(|(_, count)| count).sum()
    }

    fn rows(&self, number: u32, part: &str) -> usize {
        let shown = self.shown.get(&number);
        let labels = shown.into_iter().flat_map(|shown| shown.rows.iter());
        let counts = labels.filter(|(label, _)| label.contains(part));
        counts.map(|(_, count)| count).sum()
    }

    fn flipped(&self, number: u32) -> Option<usize> {
        let shown = &self.shown[&number];
        let lost = shown.lost_at?;
        shown.flipped_at.map(|at| at - lost)
    }

    fn served(&self, number: u32) -> Option<usize> {
        let shown = &self.shown[&number];
        let lost = shown.lost_at?;
        shown.served_since.map(|at| at - lost)
    }

    fn attempt(&self, number: u32) -> u32 {
        receipt(&self.lab.cell, number).unwrap().attempt
    }
}

const SMALL: (u64, u32) = (6, 3);
const LARGE: (u64, u32) = (30, 72);
const ROAD: [Stage; 4] = [
    Stage::Recorded,
    Stage::Requested,
    Stage::Attached,
    Stage::Named,
];
const RUN_TICKS: usize = 900;

fn script(size: (u64, u32), stage: Stage, fault: Fault) -> Script {
    let (first, second) = match size {
        SMALL => (1, 2),
        _ => (43, 1),
    };
    Script {
        size,
        first,
        second,
        stage,
        fault,
        second_after: 300,
        holds: false,
        abandons: false,
        frees: false,
        releases_after: None,
        restarts_after: None,
        lands_after: None,
        ticks: RUN_TICKS,
    }
}

fn sizes(stage: Stage) -> &'static [(u64, u32)] {
    match stage {
        Stage::Recorded => &[SMALL, LARGE],
        _ => &[SMALL],
    }
}

#[test]
fn a_replacement_whose_attach_host_ends_never_flips_and_the_next_lost_volume_is_held() {
    for stage in ROAD {
        for &size in sizes(stage) {
            let plain = script(size, stage, Fault::None);
            let (first, second) = (plain.first, plain.second);
            let twin = Road::run(plain);
            twin.show("twin, the attach host lives");
            let flip = twin.flipped(first).expect("the twin flips");
            assert!((68..=71).contains(&flip), "{flip}");
            assert_eq!(twin.served(first), Some(flip));
            assert_eq!(twin.flipped(second), Some(68));
            assert_eq!(twin.steps(first, "Alarm"), 0);

            let ended = Road::run(script(size, stage, Fault::HostEnds));
            ended.show("the attach host ends");
            assert_eq!((ended.flipped(first), ended.served(first)), (None, None));
            assert_eq!((ended.flipped(second), ended.served(second)), (None, None));
            assert_eq!(ended.steps(first, "Alarm(Attacher)"), 294);
            assert_eq!(ended.steps(first, "Flipped"), 0);
            assert!(ended.rows(first, "Replacing { phase: Created") >= 300);
            assert!(ended.rows(first, "ReplacementHeld, Some(CorrelatedHold)") >= 590);
            assert!(ended.rows(second, "ReplacementHeld, Some(CorrelatedHold)") >= 590);
            assert_eq!(ended.attempt(first), 1);
            let errors = ended.lab.cell.zone.telemetry.events.errors;
            assert!(errors.iter().all(|count| *count == 0), "{errors:?}");
            assert!(ended.able.unwrap() >= 5);
        }
    }
}

#[test]
fn the_road_has_its_exits_ahead_of_the_attach_record_and_for_a_lost_replacement_volume() {
    let early = Road::run(script(SMALL, Stage::Created, Fault::HostEnds));
    early.show("control, the owner ends ahead of the attach record");
    assert_eq!((early.flipped(1), early.served(1)), (Some(68), Some(68)));
    assert_eq!(early.lab.cell.shard(1).owner, host(1));
    assert_eq!(early.flipped(2), Some(68));
    for stage in ROAD {
        let lost = Road::run(script(SMALL, stage, Fault::VolumeLost));
        lost.show("control, the replacement volume reads lost");
        assert_eq!((lost.flipped(1), lost.served(1)), (Some(74), Some(74)));
        assert_eq!((lost.steps(1, "Abandoned"), lost.attempt(1)), (1, 2));
        assert_eq!(lost.flipped(2), Some(68));
    }
}

#[test]
fn the_stall_outlasts_a_restart_of_the_loop_and_an_operator_s_release_of_both_holds() {
    let restarted = Script {
        restarts_after: Some(100),
        ..script(SMALL, Stage::Recorded, Fault::HostEnds)
    };
    let restarted = Road::run(restarted);
    restarted.show("the loop restarts 100 ticks behind the host's end");
    assert_eq!((restarted.flipped(1), restarted.flipped(2)), (None, None));
    assert!(restarted.steps(1, "Alarm(Attacher)") >= 280);

    let released = Script {
        releases_after: Some(30),
        ..script(SMALL, Stage::Recorded, Fault::HostEnds)
    };
    let released = Road::run(released);
    released.show("an operator releases both holds 30 ticks behind the second loss");
    assert_eq!(released.released, [1, 2]);
    assert_eq!((released.flipped(1), released.flipped(2)), (None, None));
    assert_eq!(released.steps(1, "Alarm(Attacher)"), 860);
    assert_eq!(released.rows(2, "Replacing { phase: Open }, None"), 566);
    assert_eq!(released.steps(2, "Created"), 0);
    assert_eq!(released.lab.cell.fixture.world.provider.created.len(), 1);
}

#[test]
fn a_takeover_behind_the_attach_record_leaves_the_road_to_its_living_attach_host() {
    for stage in ROAD {
        let deposed = Road::run(script(SMALL, stage, Fault::OwnerDeposed));
        deposed.show("control, the standby takes the shard over and the attach host lives");
        assert_eq!(deposed.moves.len(), 1);
        let flip = deposed.flipped(1).expect("the road goes on");
        assert!((68..=71).contains(&flip), "{flip}");
        assert_eq!(deposed.served(1), Some(flip));
        assert_eq!(deposed.lab.cell.shard(1).owner, host(2));
        assert_eq!(deposed.steps(1, "Alarm"), 0);
    }
}

#[test]
fn an_attach_host_whose_reports_stop_while_its_instance_runs_keeps_the_road_waiting() {
    let silent = Road::run(script(SMALL, Stage::Recorded, Fault::HostSilent));
    silent.show("the attach host's reports stop and its instance runs");
    assert_eq!((silent.flipped(1), silent.flipped(2)), (None, None));
    assert_eq!(silent.steps(1, "Alarm"), 0);
    assert_eq!(silent.steps(1, "Wait(Attacher)"), 297);
    assert_eq!(silent.shown[&1].overdue, 0);
    assert_eq!(silent.moves, []);
    let cured = Script {
        abandons: true,
        ..script(SMALL, Stage::Recorded, Fault::HostSilent)
    };
    let cured = Road::run(cured);
    cured.show("prototype, the attach host's reports stop and its instance runs");
    assert_eq!((cured.flipped(1), cured.steps(1, "Abandoned")), (None, 0));
}

#[test]
fn a_stopped_attach_host_that_returns_takes_the_replacement() {
    let stops = Fault::HostStops { back_after: 120 };
    let back = Road::run(script(SMALL, Stage::Recorded, stops));
    back.show("the attach host stops and returns 120 ticks later");
    assert_eq!((back.flipped(1), back.served(1)), (Some(188), Some(188)));
    assert_eq!(back.steps(1, "Wait(Attacher)"), 30);
    assert_eq!(back.steps(1, "Alarm(Attacher)"), 90);
    assert_eq!(back.lab.cell.shard(1).owner, host(2));
    assert_eq!(back.flipped(2), Some(68));
}

#[test]
fn an_owner_s_device_hold_gives_the_replacement_to_the_standby_whose_end_stops_the_road() {
    for stage in ROAD {
        let held = Script {
            holds: true,
            ..script(SMALL, stage, Fault::HostEnds)
        };
        let held = Road::run(held);
        held.show("the owner holds on its device");
        assert_eq!((held.attacher, held.ended), (Some(1), Some(1)));
        assert_eq!(held.lab.cell.shard(1).owner, host(2));
        assert_eq!(held.moves, []);
        assert_eq!((held.flipped(1), held.flipped(2)), (None, None));
        assert_eq!(held.steps(1, "Alarm(Attacher)"), 294);
    }
}

#[test]
fn a_host_that_ends_behind_the_flip_leaves_the_shard_initial_with_no_live_owner() {
    let ended = Road::run(script(SMALL, Stage::Flipped, Fault::HostEnds));
    ended.show("the new owner's host ends behind the flip");
    assert_eq!((ended.flipped(1), ended.served(1)), (Some(68), None));
    assert_eq!(ended.rows(1, "Initial, None"), RUN_TICKS - 68);
    assert_eq!(ended.shown[&1].overdue, 0);
    assert_eq!(ended.lab.cell.shard(1).standby, None);
    assert_eq!(ended.flipped(2), Some(68));
}

#[test]
fn a_prototype_abandon_for_a_lost_attach_host_opens_the_next_attempt_on_another_host() {
    for stage in ROAD {
        for &size in sizes(stage) {
            let cured = Script {
                abandons: true,
                ..script(size, stage, Fault::HostEnds)
            };
            let (first, second) = (cured.first, cured.second);
            let cured = Road::run(cured);
            cured.show("prototype, the step abandons");
            let flip = cured.flipped(first).expect("the next attempt flips");
            assert!((77..=79).contains(&flip), "{flip}");
            assert_eq!(cured.served(first), Some(flip));
            assert_eq!(
                (cured.steps(first, "Abandoned"), cured.attempt(first)),
                (1, 2)
            );
            assert_eq!(cured.steps(first, "Alarm"), 0);
            assert_eq!(cured.flipped(second), Some(68));
        }
    }
    let stops = Fault::HostStops { back_after: 120 };
    let back = Script {
        abandons: true,
        ..script(SMALL, Stage::Recorded, stops)
    };
    let back = Road::run(back);
    back.show("prototype, the attach host stops and returns");
    assert_eq!((back.flipped(1), back.attempt(1)), (Some(101), 2));
    assert_eq!(back.lab.cell.fixture.world.provider.created.len(), 3);
}

#[test]
fn an_attach_host_that_ends_behind_a_request_with_no_answer_stops_the_road_whether_or_not_it_lands()
{
    let stage = Stage::Unanswered;
    let twin = Road::run(script(SMALL, stage, Fault::None));
    twin.show("twin, the reply of the attach request is unknown and the host lives");
    let flip = twin.flipped(1).expect("the twin flips");
    assert_eq!(flip, 71);
    assert_eq!(twin.steps(1, "Wait(Unknown) Some(Requested(Unknown))"), 1);

    for lands_after in [None, Some(20)] {
        let ended = Script {
            lands_after,
            ..script(SMALL, stage, Fault::HostEnds)
        };
        let ended = Road::run(ended);
        ended.show("the attach host ends behind the unanswered request");
        assert_eq!((ended.flipped(1), ended.flipped(2)), (None, None));
        assert_eq!(ended.steps(1, "Alarm(Attacher)"), 294);
        assert_eq!(ended.steps(1, "Foreign") + ended.steps(1, "Rejected"), 0);

        let cured = Script {
            abandons: true,
            lands_after,
            ..script(SMALL, stage, Fault::HostEnds)
        };
        let cured = Road::run(cured);
        cured.show("prototype, the attach host ends behind the unanswered request");
        let flip = cured.flipped(1).expect("the next attempt flips");
        assert_eq!(flip, 78);
        assert_eq!((cured.steps(1, "Abandoned"), cured.attempt(1)), (1, 2));
        assert_eq!(cured.flipped(2), Some(68));
        let first = cured.made.unwrap();
        let record = record_of(&cured.lab.cell, first);
        let rows = cured.lab.cell.fixture.world.volumes.iter();
        let listed = rows.clone().find(|row| row.volume == first).unwrap();
        println!(
            "   the first volume: record {:?}, attachments {:?}",
            record.state, listed.attachments
        );
        assert_eq!(listed.attachments.len(), usize::from(lands_after.is_some()));
        assert_ne!(cured.lab.cell.shard(1).active, first);
    }

    let stops = Fault::HostStops { back_after: 120 };
    let back = Script {
        lands_after: Some(20),
        ..script(SMALL, stage, stops)
    };
    let back = Road::run(back);
    back.show("the attach host stops, the attach lands and the host returns");
    let flip = back.flipped(1).expect("the returned host takes the volume");
    assert_eq!(flip, 188);
    assert_eq!(back.lab.cell.shard(1).owner, host(2));
    assert_eq!(back.attempt(1), 1);
}

#[test]
fn a_prototype_that_frees_the_unit_of_a_receipt_whose_attach_host_ended_serves_the_released_shard()
{
    let released = Script {
        frees: true,
        releases_after: Some(30),
        ..script(SMALL, Stage::Recorded, Fault::HostEnds)
    };
    let released = Road::run(released);
    released.show("prototype, the stopped receipt holds no unit, both holds released");
    assert_eq!(released.flipped(1), None);
    let flip = released.flipped(2).expect("the released shard flips");
    assert_eq!(flip, 96);
    assert_eq!(released.served(2), Some(flip));

    let held = Script {
        frees: true,
        ..script(SMALL, Stage::Recorded, Fault::HostEnds)
    };
    let held = Road::run(held);
    held.show("prototype, the stopped receipt holds no unit, no release");
    assert_eq!((held.flipped(1), held.flipped(2)), (None, None));
    assert!(held.rows(2, "ReplacementHeld, Some(CorrelatedHold)") >= 590);
}

impl Road {
    fn line(&self, name: &str) -> String {
        let (first, second) = (self.script.first, self.script.second);
        format!(
            "{name:<34} {:<11} first: flip {:>4} sound {:>4} attempt {} alarms {:>3} waits {:>3} abandons {} | second: flip {:>4} held {:>3} open {:>3} | made {}",
            format!("{:?}", self.script.stage),
            self.flipped(first)
                .map_or("-".to_owned(), |at| at.to_string()),
            self.served(first)
                .map_or("-".to_owned(), |at| at.to_string()),
            self.attempt(first),
            self.steps(first, "Alarm(Attacher)"),
            self.steps(first, "Wait(Attacher)"),
            self.steps(first, "Abandoned"),
            self.flipped(second)
                .map_or("-".to_owned(), |at| at.to_string()),
            self.rows(second, "ReplacementHeld"),
            self.rows(second, "Replacing { phase: Open }"),
            self.lab.cell.fixture.world.provider.created.len(),
        )
    }
}

#[test]
fn the_road_on_this_tree_in_one_table() {
    let stages = [
        Stage::Created,
        Stage::Recorded,
        Stage::Requested,
        Stage::Unanswered,
        Stage::Attached,
        Stage::Named,
        Stage::Flipped,
    ];
    let mut lines = Vec::new();
    for stage in stages {
        let plain = script(SMALL, stage, Fault::None);
        let ends = script(SMALL, stage, Fault::HostEnds);
        let stops = Fault::HostStops { back_after: 120 };
        let rows = [
            ("twin", plain),
            ("host ends", ends),
            (
                "host ends, ABANDONS",
                Script {
                    abandons: true,
                    ..ends
                },
            ),
            (
                "host ends, release",
                Script {
                    releases_after: Some(30),
                    ..ends
                },
            ),
            (
                "host ends, release, FREES",
                Script {
                    frees: true,
                    releases_after: Some(30),
                    ..ends
                },
            ),
            (
                "owner holds, host ends",
                Script {
                    holds: true,
                    ..ends
                },
            ),
            ("reports stop", script(SMALL, stage, Fault::HostSilent)),
            ("host stops, back at 120", script(SMALL, stage, stops)),
            (
                "replacement volume lost",
                script(SMALL, stage, Fault::VolumeLost),
            ),
        ];
        for (name, row) in rows {
            lines.push(Road::run(row).line(name));
        }
    }
    lines.push(Road::run(script(LARGE, Stage::Recorded, Fault::HostEnds)).line("large, host ends"));
    lines.push(Road::run(script(LARGE, Stage::Named, Fault::HostEnds)).line("large, host ends"));
    for line in lines {
        println!("{line}");
    }
}

mod cold_start;
