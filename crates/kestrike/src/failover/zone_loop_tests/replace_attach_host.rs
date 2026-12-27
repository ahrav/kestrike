//! The replacement volume's first attach event identifies the host targeted by `Fault::Ends` and `Fault::Retired`.

use std::collections::BTreeMap;

use crate::failover::attachments::InstanceId;
use crate::failover::loss::Phase;
use crate::failover::records::{Host, VolumeId, VolumeState};
use crate::failover::zone_loop::actuate::{Reason, Verdict};
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::InstanceState;
use crate::failover::zone_loop::replace::Replaced;

use super::super::actuate::{Cell, shard, take_over};
use super::super::directory::instance;
use super::super::observe::{error, in_use};
use super::super::turns::replace_of;
use super::super::world::AttachFault;
use super::{FLIP_TICKS, attach_requests, flipped, lost_zone, named, receipt, record_of, recorded};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Recorded,
    Unlanded,
    Slow,
    Unanswered,
    Attached,
    Named,
}

const STAGES: [Stage; 6] = [
    Stage::Recorded,
    Stage::Unlanded,
    Stage::Slow,
    Stage::Unanswered,
    Stage::Attached,
    Stage::Named,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    Ends,
    Retired,
}

/// `lands` and `second` count ticks from the stage: `lands` to the late landing of the first attempt's attachment,
/// `second` to the loss of shard 2's active volume.
#[derive(Debug, Clone, Copy)]
struct Script {
    stage: Stage,
    fault: Fault,
    lands: Option<usize>,
    second: Option<usize>,
    ticks: usize,
}

struct Road {
    cell: Cell,
    script: Script,
    host: Host,
    first: VolumeId,
    staged: usize,
    seen: Vec<Option<(Verdict, Option<Replaced>)>>,
    lost: BTreeMap<u32, (usize, u64)>,
    flips: BTreeMap<u32, usize>,
}

const STAGE_TICKS: usize = 60;

const SLOW_REQUESTS: usize = 10;

impl Road {
    fn run(script: Script) -> Self {
        let mut cell = Cell::new(6, 3);
        cell.run_until(80, Cell::designated);
        let first = cell.shard(1).active;
        let mut road = Self {
            host: cell.shard(1).owner,
            cell,
            script,
            first,
            staged: 0,
            seen: Vec::new(),
            lost: BTreeMap::new(),
            flips: BTreeMap::new(),
        };
        road.lose_volume(1);
        while !road.staged() {
            assert!(road.seen.len() < STAGE_TICKS, "{script:?}: no stage");
            road.round();
        }
        road.staged = road.seen.len();
        match script.fault {
            Fault::None => {}
            Fault::Ends => road.cell.lose(road.host.get()),
            Fault::Retired => road.cell.list(road.host, DirectoryState::Retired),
        }
        for behind in 0..script.ticks {
            if script.lands == Some(behind) {
                let instance = instance(road.host.get());
                road.cell.fixture.world.attach(road.first, instance);
            }
            if script.second == Some(behind) {
                road.lose_volume(2);
            }
            road.round();
        }
        road.cell.clean();
        road
    }

    fn lose_volume(&mut self, number: u32) {
        let record = self.cell.shard(number);
        let lost = (self.seen.len(), record.generation.get());
        self.lost.insert(number, lost);
        self.cell.fixture.world.volume(record.active, error());
    }

    fn staged(&mut self) -> bool {
        let Some(made) = receipt(&self.cell, 1).and_then(|held| held.phase.volume()) else {
            return false;
        };
        let record = record_of(&self.cell, made);
        let Some(event) = record.events.first() else {
            return false;
        };
        (self.first, self.host) = (made, event.host);
        let (reply, requests) = match self.script.stage {
            Stage::Unlanded => (Some(AttachFault::Unlanded), 1),
            Stage::Slow => (Some(AttachFault::Unlanded), SLOW_REQUESTS),
            Stage::Unanswered => (Some(AttachFault::Unknown { attached: false }), 1),
            _ => (None, 0),
        };
        let sent = attach_requests(&self.cell, made);
        if sent < requests {
            self.cell.fixture.world.faults.attach = reply.into_iter().collect();
        }
        match self.script.stage {
            Stage::Recorded => true,
            Stage::Unlanded | Stage::Slow | Stage::Unanswered => sent == requests,
            Stage::Attached => !attachments(&self.cell, made).is_empty(),
            Stage::Named => self.cell.shard(1).spare == Some((made, event.host)),
        }
    }

    fn round(&mut self) {
        for number in 1..=self.cell.fixture.shards {
            let record = self.cell.shard(number);
            let ended = |host: Host| self.cell.silent.contains(&host.get());
            let enrolled = |host: Host| self.cell.volume(number).enrolled(host).is_some();
            let ready = |host: &Host| !ended(*host) && enrolled(*host);
            if ended(record.owner) && record.standby.as_ref().is_some_and(ready) {
                take_over(&self.cell, number);
            }
        }
        let (_, outcomes) = self.cell.tick();
        let step = replace_of(&outcomes, 1);
        self.seen
            .push(step.map(|step| (step.verdict, step.replaced)));
        for (&number, &(at, generation)) in &self.lost {
            if self.cell.shard(number).generation.get() > generation {
                let ticks = self.seen.len() - at;
                self.flips.entry(number).or_insert(ticks);
            }
        }
    }

    fn steps(&self, wanted: impl Fn(Verdict, Option<Replaced>) -> bool) -> Vec<usize> {
        let seen = self.seen.iter().enumerate();
        let ticks = seen.filter(|(_, step)| step.is_some_and(|step| wanted(step.0, step.1)));
        ticks.map(|(tick, _)| tick).collect()
    }

    fn abandons(&self) -> Vec<usize> {
        self.steps(|_, replaced| replaced == Some(Replaced::Abandoned))
    }

    fn alarms(&self) -> Vec<usize> {
        self.steps(|verdict, _| matches!(verdict, Verdict::Alarm(_)))
    }

    fn served(&self, number: u32) -> bool {
        let record = self.cell.shard(number);
        let mut rows = self.cell.fixture.world.volumes.iter();
        let listed = rows.find(|row| row.volume == record.active).unwrap();
        let ended = self.cell.silent.contains(&record.owner.get());
        listed.condition != error() && !ended
    }
}

fn attachments(cell: &Cell, volume: VolumeId) -> Vec<String> {
    let mut rows = cell.fixture.world.volumes.iter();
    let row = rows.find(|row| row.volume == volume);
    row.map(|row| row.attachments.clone()).unwrap_or_default()
}

/// Runs `stage` with `fault` and asserts one abandon `silence` ticks behind the stage, no alarm, and shard 1's flip to
/// the second attempt's volume at tick `flip`. Shard 2's loss, 300 ticks behind the stage, flips as in a run with
/// `Fault::None`.
fn next_attempt_flips(stage: Stage, fault: Fault, silence: usize, flip: usize) {
    let script = Script {
        stage,
        fault,
        lands: None,
        second: Some(300),
        ticks: 420,
    };
    let twin = Road::run(Script {
        fault: Fault::None,
        ..script
    });
    assert_eq!(twin.flips[&2], 69, "{script:?}");
    let road = Road::run(script);
    assert_eq!(road.abandons(), [road.staged + silence], "{script:?}");
    assert_eq!(road.alarms(), Vec::<usize>::new(), "{script:?}");
    let flips = BTreeMap::from([(1, flip), (2, 69)]);
    assert_eq!(road.flips, flips, "{script:?}");
    let (now, held) = (road.cell.shard(1), receipt(&road.cell, 1).unwrap());
    assert_eq!((held.attempt, held.phase), (2, Phase::Created(now.active)));
    assert!(
        now.active != road.first && now.owner != road.host,
        "{now:?}"
    );
    assert!(road.served(1) && road.served(2), "{script:?}");
    let retired = record_of(&road.cell, road.first).state;
    assert_eq!(retired, VolumeState::Retired, "{script:?}");
    let sent = match stage {
        Stage::Recorded => 0,
        Stage::Slow => SLOW_REQUESTS,
        _ => 1,
    };
    assert_eq!(attach_requests(&road.cell, road.first), sent, "{script:?}");
    let made = &road.cell.fixture.world.provider.created;
    assert_eq!(made.len(), 3, "{script:?}");
}

#[test]
fn a_replacement_whose_attach_host_ends_behind_its_attach_record_flips_its_next_attempt() {
    for (stage, flip) in STAGES.into_iter().zip([78, 79, 106, 79, 79, 80]) {
        next_attempt_flips(stage, Fault::Ends, 6, flip);
    }
}

#[test]
fn a_replacement_whose_attach_host_the_directory_lists_retired_flips_its_next_attempt() {
    for (stage, flip) in STAGES.into_iter().zip([75, 75, 100, 75, 75, 75]) {
        next_attempt_flips(stage, Fault::Retired, 0, flip);
    }
}

#[test]
fn an_attach_that_lands_on_the_abandoned_volume_changes_nothing_for_the_shard() {
    let run = |lands| {
        Road::run(Script {
            stage: Stage::Unanswered,
            fault: Fault::Ends,
            lands,
            second: None,
            ticks: 120,
        })
    };
    let quiet = run(None);
    let abandoned = quiet.abandons()[0] - quiet.staged;
    assert_eq!(quiet.flips, BTreeMap::from([(1, 79)]));
    assert!(attachments(&quiet.cell, quiet.first).is_empty());
    for behind in [20, 100] {
        let landed = run(Some(abandoned + behind));
        let listed = attachments(&landed.cell, landed.first);
        assert_eq!(listed, [instance(landed.host.get()).as_str()], "{behind}");
        assert_eq!((&landed.seen, &landed.flips), (&quiet.seen, &quiet.flips));
        assert_eq!(landed.cell.shard(1), quiet.cell.shard(1), "{behind}");
        assert_eq!(receipt(&landed.cell, 1), receipt(&quiet.cell, 1));
        assert_eq!(
            record_of(&landed.cell, landed.first),
            record_of(&quiet.cell, quiet.first)
        );
    }
}

#[test]
fn an_attach_host_that_reads_unknown_or_in_conflict_keeps_the_attempt() {
    for conflict in [false, true] {
        let (mut cell, lost) = lost_zone();
        let replacement = recorded(&mut cell);
        let host = record_of(&cell, replacement).events[0].host;
        let faults = &mut cell.fixture.world.faults.attach;
        faults.extend([AttachFault::Unlanded; 256]);
        let ended = |cell: &mut Cell, ended: bool| {
            if !conflict {
                cell.silent = ended.then_some(host.get()).into_iter().collect();
                return;
            }
            let mut listed = cell.fixture.world.instances.iter_mut();
            let found = listed.find(|listed| listed.instance == instance(host.get()));
            found.unwrap().state = match ended {
                true => InstanceState::Terminated,
                false => InstanceState::Running,
            };
        };
        ended(&mut cell, true);
        let bound = cell.zone.stage_from(shard(1)).unwrap() + cell.bounds.fence_us();
        let mut waits = 0;
        while cell.now_us <= bound {
            let at = cell.now_us;
            let (_, outcomes) = cell.tick();
            let verdict = replace_of(&outcomes, 1).map(|step| step.verdict);
            waits += usize::from(verdict == Some(Verdict::Wait(Reason::Attacher)));
            let alarmed = verdict == Some(Verdict::Alarm(Reason::Fence));
            assert_eq!(alarmed, at >= bound, "{conflict} {at}: {verdict:?}");
        }
        assert!(waits > 80, "{conflict}: {waits}");
        assert_eq!(receipt(&cell, 1).unwrap().attempt, 1, "{conflict}");
        ended(&mut cell, false);
        cell.fixture.world.faults.attach.clear();
        cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
        assert_eq!(cell.shard(1).active, replacement, "{conflict}");
    }
}

#[test]
fn abandons_for_lost_attach_hosts_stop_at_the_attempt_bound() {
    let mut cell = Cell::new(8, 2);
    cell.run_until(80, Cell::designated);
    let lost = cell.shard(1);
    cell.fixture.world.volume(lost.active, error());
    let max = cell.bounds.config().create_attempts_max;
    let mut made = Vec::new();
    for attempt in 1..=max {
        let replacement = recorded(&mut cell);
        assert_eq!(receipt(&cell, 1).unwrap().attempt, attempt);
        let host = record_of(&cell, replacement).events[0].host;
        cell.list(host, DirectoryState::Retired);
        made.push(replacement);
    }
    for tick in 0..60 {
        let (_, outcomes) = cell.tick();
        let step = replace_of(&outcomes, 1).unwrap();
        let expected = match tick {
            0 => (Verdict::Advance, Some(Replaced::Abandoned)),
            _ => (Verdict::Alarm(Reason::Attempts), None),
        };
        assert_eq!((step.verdict, step.replaced), expected, "tick {tick}");
    }
    let held = receipt(&cell, 1).unwrap();
    assert_eq!((held.attempt, held.phase), (max + 1, Phase::Open));
    let created = &cell.fixture.world.provider.created;
    assert_eq!(created.len(), max as usize);
    for volume in made {
        assert_eq!(record_of(&cell, volume).state, VolumeState::Retired);
    }
    assert_eq!(cell.shard(1).generation, lost.generation);
    let second = cell.shard(2).active;
    cell.fixture.world.volume(second, error());
    cell.run_until(4, |cell| receipt(cell, 2).is_some_and(|next| next.held));
    assert_eq!(cell.fixture.world.provider.created.len(), max as usize);
    cell.clean();
}

#[test]
fn a_rejected_replacement_whose_attach_host_is_lost_keeps_its_attempt_for_the_operator() {
    for reach in [recorded, named] {
        let (mut cell, lost) = lost_zone();
        let replacement = reach(&mut cell);
        let host = record_of(&cell, replacement).events[0].host;
        let foreign = InstanceId::new("i-0000beef").unwrap();
        cell.fixture.world.attach(replacement, foreign);
        cell.run_until(4, |cell| {
            record_of(cell, replacement).state == VolumeState::Retired
        });
        cell.list(host, DirectoryState::Retired);
        for tick in 0..20 {
            let (_, outcomes) = cell.tick();
            let verdict = replace_of(&outcomes, 1).map(|step| step.verdict);
            assert_eq!(verdict, Some(Verdict::Alarm(Reason::Foreign)), "{tick}");
        }
        let held = receipt(&cell, 1).unwrap();
        assert_eq!((held.attempt, held.phase), (1, Phase::Created(replacement)));
        assert_eq!(cell.shard(1).generation, lost.generation);
    }
}

#[test]
fn a_lost_attach_host_ends_no_attempt_on_a_tick_that_reads_the_active_volume_healthy() {
    for reach in [recorded, named] {
        let (mut cell, lost) = lost_zone();
        let replacement = reach(&mut cell);
        let host = record_of(&cell, replacement).events[0].host;
        cell.fixture.world.volume(lost.active, in_use());
        cell.list(host, DirectoryState::Retired);
        for tick in 0..20 {
            let (_, outcomes) = cell.tick();
            let step = replace_of(&outcomes, 1).unwrap();
            let waits = (Verdict::Wait(Reason::Unconfirmed), None);
            assert_eq!((step.verdict, step.replaced), waits, "{tick}");
        }
        assert_eq!(receipt(&cell, 1).unwrap().attempt, 1);
        cell.fixture.world.volume(lost.active, error());
        cell.run_until(4, |cell| receipt(cell, 1).unwrap().attempt == 2);
        assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    }
}

/// BIND-STATED at the replacement's attaching host, the choice. The plan gives the replacement to the shard's
/// owner while that host qualifies. Where the owner's fresh report states another instance than its row, the
/// plan gives it to another host. A plan that asks no statement there records the owner's attach under the
/// contradicting report.
#[test]
fn a_replacement_s_attach_is_recorded_on_no_host_whose_report_contradicts_its_row() {
    let on_owner = |contradicted: bool| {
        let (mut cell, lost) = lost_zone();
        if contradicted {
            (cell.fixture.stated).insert(lost.owner.get(), instance(99));
        }
        let made = recorded(&mut cell);
        record_of(&cell, made).events[0].host == lost.owner
    };
    assert_eq!([false, true].map(on_owner), [true, false]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    Request,
    Flip,
}

/// BIND-STATED at the replacement's attaching host, the step. The attaching host's report comes to contradict
/// its row behind its recorded attach event, or behind the spare's naming. Each tick reads `Alarm(RowMismatch)`
/// on the `Replace` step: the first form sends no attach request and names no spare, and the second sends no
/// detach, flips nothing and holds the loss fence with its clock. Once the report states the row's instance the
/// shard flips. A step that takes the attaching host by its row alone sends the request in the first form and
/// flips in the second.
#[test]
fn a_recorded_attaching_host_whose_report_contradicts_its_row_takes_no_request_and_no_flip() {
    for form in [Refused::Request, Refused::Flip] {
        let (mut cell, lost) = lost_zone();
        let made = match form {
            Refused::Request => recorded(&mut cell),
            Refused::Flip => named(&mut cell),
        };
        let attacher = record_of(&cell, made).events[0].host;
        (cell.fixture.stated).insert(attacher.get(), instance(99));
        let (requests, detaches) = (attach_requests(&cell, made), detach_count(&cell));
        for _ in 0..30 {
            let (_, outcomes) = cell.tick();
            let step = replace_of(&outcomes, 1).map(|step| step.verdict);
            assert_eq!(step, Some(Verdict::Alarm(Reason::RowMismatch)), "{form:?}");
        }
        assert_eq!(attach_requests(&cell, made), requests, "{form:?}");
        assert_eq!(detach_count(&cell), detaches, "{form:?}");
        assert!(!flipped(&cell, &lost), "{form:?}");
        let fenced = cell.zone.fence_from(shard(1)).is_some();
        assert_eq!(fenced, form == Refused::Flip, "{form:?}");
        if form == Refused::Request {
            assert_eq!(cell.shard(1).spare, None);
        }
        (cell.fixture.stated).insert(attacher.get(), instance(attacher.get()));
        cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
        assert!(flipped(&cell, &lost), "{form:?}");
        assert_eq!(cell.shard(1).owner, attacher, "{form:?}");
    }
}

/// The detach requests the loop's world received.
fn detach_count(cell: &Cell) -> usize {
    let events = cell.fixture.world.events();
    let detach = |event: &&super::super::world::Event| {
        matches!(event, super::super::world::Event::Detach(..))
    };
    events.iter().filter(detach).count()
}

/// VERIFY-BEFORE-NAMING beside BIND-STATED. The attaching host's report contradicts its row while the
/// replacement lists the instance that the report states. The row's listing check retires nothing: each tick
/// reads `Alarm(RowMismatch)` and the replacement's record stays short of retired. Once the report states the
/// row's instance, the same listing is a foreign attachment by the row's check and the loop retires the
/// replacement. A loop that latches the row's check under the contradicting report retires the replacement on
/// the first of those ticks.
#[test]
fn a_replacement_is_not_retired_by_the_listing_check_of_a_row_that_a_report_contradicts() {
    let (mut cell, _) = lost_zone();
    let made = recorded(&mut cell);
    let attacher = record_of(&cell, made).events[0].host;
    let stray = instance(99);
    (cell.fixture.stated).insert(attacher.get(), stray);
    cell.fixture.world.attach(made, stray);
    for _ in 0..10 {
        let (_, outcomes) = cell.tick();
        let step = replace_of(&outcomes, 1).map(|step| step.verdict);
        assert_eq!(step, Some(Verdict::Alarm(Reason::RowMismatch)));
    }
    assert!(record_of(&cell, made).state < VolumeState::Retired);
    (cell.fixture.stated).insert(attacher.get(), instance(attacher.get()));
    cell.run_until(40, |cell| {
        record_of(cell, made).state >= VolumeState::Retired
    });
    assert!(record_of(&cell, made).state >= VolumeState::Retired);
}
