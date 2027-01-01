//! DECIDED of the deploy gate through the zone loop: the directory that a survey read names the decisions, and the
//! requests that the loop sends show what the gate let pass.

use sha2::{Digest, Sha256};

use super::*;
use crate::failover::rollout::decision::{Kind, Statement};
use crate::failover::rollout::{Authorization, Release, Undecided, Wave};
use crate::failover::zone_loop::actuate::Discard;

/// The start of [`start_of`] under the decision file `file`, read 1,000 seconds behind 1970.
fn started_under(color: Color, file: &str, now_us: u64) -> Command {
    let Command::Start { release, .. } = start_of(color) else {
        unreachable!("`start_of` builds a `Start`");
    };
    let wave = Wave { zone: ZONE, color };
    let read = Authorization::read(file.as_bytes(), wave, u64::MAX, 1_000 * S, now_us);
    Command::Start {
        release,
        authorization: read.expect("the decision file reads"),
        order: mint(),
    }
}

/// The case to run ahead of a first wave in a staging zone. A made zone of two colors has a directory that names no
/// decision. The controller gives a start for the owner's color under a decision file that reads. The gate refuses it
/// with its cause and the loop sends nothing. The directory's next version names the file. A copy of the start under its
/// old order reads the first refusal again; given under a new order it installs, and one restart request leaves, to the
/// owner.
#[test]
fn a_start_in_a_zone_whose_directory_names_no_decision_is_refused_with_its_cause_until_it_names_it()
{
    let mut zone = Zone::new();
    for number in 1..=zone.fixture.hosts {
        zone.fixture.digests.insert(number, OLD);
    }
    zone.fixture.decisions = [None, None];
    zone.fixture.listing.as_mut().unwrap().version += 1;
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    let color = zone.owner_color();
    let Command::Start { release, .. } = zone.start() else {
        unreachable!("`start_of` builds a `Start`");
    };
    let wave = Wave { zone: ZONE, color };
    let file = Statement::of(Kind::Start, &release, wave, 1_000).to_string();
    let first = started_under(color, &file, zone.now_us);
    let refused = zone.decided(vec![first.clone()]);
    let none = (State::Idle, Some(Reason::NoWave));
    let authorization = Decision::Refused(Reason::Authorization);
    assert_eq!(refused, (0, vec![authorization], none.0, none.1));
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!(
        outcome.details,
        [Some(Detail::Undecided(Undecided::Unnamed))]
    );
    println!("{:?}: {}", outcome.decisions[0], Undecided::Unnamed);
    for _ in 0..3 {
        assert_eq!(zone.decided(Vec::new()), (0, vec![], none.0, none.1));
    }

    zone.fixture.decisions[0] = Some(Sha256::digest(&file).into());
    zone.fixture.listing.as_mut().unwrap().version += 1;
    let copied = zone.decided(vec![first]);
    assert_eq!(copied, (0, vec![authorization], none.0, none.1));
    let taken = zone.decided(vec![started_under(color, &file, zone.now_us)]);
    assert_eq!(taken, (0, vec![Decision::Accepted], State::Admitting, None));
    zone.step();
    let sent: Vec<_> = (zone.fixture.world.requests.iter())
        .map(|(to, _)| to.get())
        .collect();
    assert_eq!(sent, [OWNER]);
}

const WAVE: Color = Color(2);
const OTHER: Color = Color(1);

/// A zone of two colors with four shards. Hosts 2, 3 and 4 are of the wave's color and own shards 1, 2 and 3. Host 5
/// owns shard 4 and is of the other color, with hosts 1 and 6.
fn two_colors() -> Actuated {
    let mut cell = Actuated::new(6, 4);
    cell.fixture.waiting = true;
    for entry in &mut cell.fixture.listing.as_mut().unwrap().hosts {
        entry.placement.color =
            [OTHER, WAVE, WAVE, WAVE, OTHER, OTHER][entry.host.get() as usize - 1];
    }
    for (number, standby) in [(1, 1), (2, 5), (3, 6), (4, 3)] {
        super::super::survey::designate_attached(&mut cell.fixture, number, host(standby));
    }
    for number in 1..=6 {
        cell.fixture.digests.insert(number, OLD);
    }
    let owners = [1, 2, 3, 4].map(|number| cell.shard(number).owner.get());
    assert_eq!(owners, [2, 3, 4, 5]);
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

fn toward(id: u64, target: [u8; 32]) -> Release {
    let current = FormatSet::current();
    Release {
        id,
        target,
        configuration: [0x22; 32],
        policy: 1,
        colors: vec![WAVE, OTHER],
        formats: vec![(OLD, current), (NEW, current)],
    }
}

/// The two decision files of one wave: the start of release 1 onto `NEW`, which states the rollback, and the rollback
/// to release 2 on `OLD`.
fn files() -> [String; 2] {
    let wave = Wave {
        zone: ZONE,
        color: WAVE,
    };
    let back = Statement::of(Kind::Rollback, &toward(2, OLD), wave, 1_000).to_string();
    let start = Statement {
        rollback: Some(Sha256::digest(&back).into()),
        ..Statement::of(Kind::Start, &toward(1, NEW), wave, 1_000)
    };
    [start.to_string(), back]
}

/// A request as the loop handed it on: the host it went to, its owner, its shard and the tenure it is bound to.
type Sent = (u64, u64, u32, (u64, u32));

/// A wave of [`two_colors`] under way. Each owner whose request leaves restarts on `build` ahead of the next tick, and
/// three ticks later its record names a checkpoint. The owners of `stuck` take no request.
struct Drill {
    cell: Actuated,
    build: [u8; 32],
    stuck: &'static [u32],
    /// What the owner's entry of a shard reads beside a served tenure.
    edit: fn(&mut VolumeEntry),
    restarted: Vec<(usize, u32)>,
    ticks: usize,
}

impl Drill {
    fn of(decisions: [Option<&str>; 2]) -> Self {
        let mut drill = Self {
            cell: two_colors(),
            build: NEW,
            stuck: &[],
            edit: |_| {},
            restarted: Vec::new(),
            ticks: 0,
        };
        drill.name(decisions);
        drill
    }

    /// The next version of the directory names `decisions`.
    fn name(&mut self, decisions: [Option<&str>; 2]) {
        let fixture = &mut self.cell.fixture;
        fixture.decisions = decisions.map(|file| Some(Sha256::digest(file?).into()));
        fixture.listing.as_mut().unwrap().version += 1;
    }

    /// Gives the command of `release` for the wave's color under the decision file `file`.
    fn give(&mut self, kind: Kind, release: Release, file: &str) {
        let wave = Wave {
            zone: ZONE,
            color: WAVE,
        };
        let now_us = self.cell.now_us;
        let read = Authorization::read(file.as_bytes(), wave, u64::MAX, 1_000 * S, now_us);
        let (authorization, order) = (read.expect("the decision file reads"), mint());
        let command = match kind {
            Kind::Start => Command::Start {
                release,
                authorization,
                order,
            },
            Kind::Rollback => Command::Rollback {
                release,
                authorization,
                order,
            },
        };
        self.cell.zone.phased(command).unwrap();
    }

    fn run(&mut self, ticks: usize) {
        for _ in 0..ticks {
            let before = self.sent().len();
            turn_as(&mut self.cell, self.edit);
            for request in self.sent().split_off(before) {
                let (_, owner, number, _) = request;
                assert_eq!(request, self.due(number));
                if !self.stuck.contains(&number) {
                    restart_in_place(&mut self.cell, number);
                    (self.cell.fixture.digests).insert(owner, self.build);
                    self.restarted.push((self.ticks, number));
                }
            }
            for at in 0..self.restarted.len() {
                let (taken, number) = self.restarted[at];
                if taken + 3 == self.ticks {
                    name_checkpoint(&mut self.cell, number);
                }
            }
            self.ticks += 1;
        }
    }

    /// Runs until a tick admits the restart of shard `number`.
    fn run_to_admission(&mut self, number: u32) {
        for _ in 0..40 {
            self.run(1);
            let admitted = &self.cell.zone.deployed().unwrap().admitted;
            if admitted.iter().any(|action| action.shard.0.get() == number) {
                return;
            }
        }
        panic!("shard {number}: {:?}", self.cell.zone.deployed());
    }

    /// The host that each request was handed to, in order.
    fn hosts(&self) -> Vec<u64> {
        self.sent().into_iter().map(|(to, ..)| to).collect()
    }

    /// What a restart of shard `number` at its record's tenure sends to the shard's owner.
    fn due(&self, number: u32) -> Sent {
        let record = self.cell.shard(number);
        let (owner, tenure) = (
            record.owner.get(),
            (record.generation.get(), record.attempts),
        );
        (owner, owner, number, tenure)
    }

    /// Every request of the loop, in order. Each asks a restart.
    fn sent(&self) -> Vec<Sent> {
        let fixture = &self.cell.fixture;
        (fixture.world.requests.iter().zip(decoded(fixture)))
            .map(|((to, _), request)| {
                assert_eq!(request.kind, crate::failover::planned::Kind::Restart);
                let tenure = (request.generation.get(), request.attempts);
                (to.get(), request.owner.get(), request.shard.get(), tenure)
            })
            .collect()
    }

    /// One tick whose survey admits the directory's last version and is then discarded, since its actuation comes one
    /// tick late.
    fn overrun(&mut self) {
        let survey = surveyed_as(&mut self.cell, self.edit);
        let view = survey.observation().zone.as_ref().unwrap();
        assert_eq!(
            view.directory.version(),
            self.cell.fixture.listing.as_ref().unwrap().version
        );
        self.cell.lag_us = 10 * S;
        let discarded = self.cell.try_actuate(&survey).err();
        assert_eq!(discarded, Some(Discard::Overrun));
        self.cell.lag_us = 0;
        self.cell.now_us += 10 * S;
        self.ticks += 1;
    }
}

/// The wave sends three requests, each to the owner of its shard and bound to the tenure of the shard's record ahead
/// of the wave. Host 5 of the other color and the two hosts that own no shard take none.
#[test]
fn a_wave_under_a_named_decision_sends_one_restart_to_each_owner_of_its_color_and_none_elsewhere() {
    let [start, back] = files();
    let mut drill = Drill::of([Some(&start), Some(&back)]);
    let due = [1, 2, 3].map(|number| drill.due(number));
    drill.give(Kind::Start, toward(1, NEW), &start);
    drill.run(60);
    let mut sent = drill.sent();
    sent.sort_unstable();
    assert_eq!(sent, due);
    assert_eq!(due.map(|(to, ..)| to), [2, 3, 4]);
    assert_eq!(drill.cell.zone.deployed().unwrap().state, State::Done);
}

/// Which tick reads a directory without the start's digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loss {
    Never,
    /// One whose survey the loop discards, and the next version names the decision again.
    Discarded,
    /// Each of six that act.
    Read,
}

/// The canary is done, the restart of shard 2 was sent and its owner has not restarted, and the restart of shard 3 is
/// admitted with no copy out. Then the directory drops the start's digest: neither a second copy for host 3 nor the
/// first one for host 4 leaves, also once the digest is back, until the start is given anew. Under a directory that
/// keeps the digest both leave. Where the one tick without the digest is discarded, nothing leaves on it and the wave
/// goes on behind it.
#[test]
fn a_dropped_start_decision_lets_no_further_request_of_its_wave_leave() {
    let [start, back] = files();
    let named = [Some(&start[..]), Some(&back[..])];
    let onward = |drill: &Drill| {
        let later = drill.hosts().split_off(2);
        assert!(later.contains(&3) && later.contains(&4), "{later:?}");
    };
    for loss in [Loss::Never, Loss::Discarded, Loss::Read] {
        let mut drill = Drill::of(named);
        drill.give(Kind::Start, toward(1, NEW), &start);
        drill.run_to_admission(2);
        drill.stuck = &[2, 3];
        drill.run_to_admission(3);
        assert_eq!(drill.hosts(), [2, 3]);
        if loss != Loss::Never {
            drill.name([None, Some(&back)]);
        }
        if loss == Loss::Discarded {
            drill.overrun();
            assert_eq!(drill.hosts(), [2, 3], "on the discarded tick");
            drill.name(named);
        }
        drill.run(6);
        if loss != Loss::Read {
            onward(&drill);
            continue;
        }
        assert_eq!(drill.hosts(), [2, 3], "while the digest is gone");
        drill.name(named);
        drill.run(6);
        assert_eq!(drill.hosts(), [2, 3], "once the digest is back");
        drill.give(Kind::Start, toward(1, NEW), &start);
        drill.run(2);
        onward(&drill);
    }
}

/// Hosts 2 and 3 run the new build, whose tenure of shard 2 counts a read defect, so the gate halts ahead of host 4.
/// The directory drops the start's digest and keeps the rollback's. The rollback sends one restart to each owner of its
/// color at its tenure of then: hosts 2 and 3 go back onto the build they left, and host 4, which the start never
/// restarted, restarts on it. The start's decision installs nothing any more.
#[test]
fn a_rollback_restarts_the_restarted_hosts_while_the_start_s_decision_is_dropped() {
    let [start, back] = files();
    let mut drill = Drill::of([Some(&start), Some(&back)]);
    drill.give(Kind::Start, toward(1, NEW), &start);
    drill.run_to_admission(2);
    drill.edit = |owned| {
        if owned.shard.get() == 2 {
            owned.read_defects = Some(1);
        }
    };
    drill.stuck = &[3];
    drill.run(6);
    let halted = drill.cell.zone.deployed().unwrap();
    let damage = (State::Halted, Some(Reason::LoadDamage));
    assert_eq!((halted.state, halted.reason), damage);
    let forth = drill.hosts();
    assert_eq!(forth, [2, 3]);

    let due = [1, 2, 3].map(|number| drill.due(number));
    drill.name([None, Some(&back)]);
    drill.edit = |_| {};
    drill.stuck = &[];
    drill.build = OLD;
    drill.give(Kind::Rollback, toward(2, OLD), &back);
    drill.run(40);
    let mut returned = drill.sent().split_off(forth.len());
    returned.sort_unstable();
    assert_eq!(returned, due);
    let builds = [2, 3, 4].map(|number| drill.cell.fixture.digests[&number]);
    assert_eq!(builds, [OLD; 3]);
    drill.give(Kind::Start, toward(1, NEW), &start);
    drill.run(1);
    let refused = drill.cell.zone.deployed().unwrap();
    let unnamed = Detail::Undecided(Undecided::Unnamed);
    assert_eq!(refused.details, [Some(unnamed)]);
}
