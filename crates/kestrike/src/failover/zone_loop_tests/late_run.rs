//! The `surveys-late` alarm reads the consecutive late-survey count from `zones.surveys_late`.

use crate::failover::attachments::Unlisted;
use crate::failover::records::{Host, VolumeId};
use crate::failover::report::alarm_tests::controls::{self, Twin};
use crate::failover::report::alarm_tests::{fired_on_parts, part as blank};
use crate::failover::report::status::ZonePart;
use crate::failover::standbys::Zone as ZoneId;
use crate::failover::zone_loop::actuate::Discard;
use crate::failover::zone_loop::evidence::Instance;
use crate::failover::zone_loop::sources::{
    InstanceSource, ListedVolume, ReportSource, Unreachable, VolumeSource,
};

use super::actuate::Cell;
use super::observe::S;
use super::world::World;

const TICK: u64 = 10 * S;

struct Timed<'a> {
    world: &'a mut World,
    spent_us: Option<u64>,
}

impl ReportSource for Timed<'_> {
    fn latest(&mut self, hosts: &[Host]) -> Vec<Result<Option<Vec<u8>>, Unreachable>> {
        self.world.latest(hosts)
    }
}

impl InstanceSource for Timed<'_> {
    fn instances(&mut self, zone: ZoneId) -> Result<Vec<Instance>, Unlisted> {
        self.world.instances(zone)
    }

    fn late(&mut self) -> bool {
        InstanceSource::late(self.world)
    }
}

impl VolumeSource for Timed<'_> {
    fn volumes(&mut self, zone: ZoneId) -> Result<Vec<ListedVolume>, Unlisted> {
        self.world.volumes(zone)
    }

    fn sighted(&mut self) -> Vec<(VolumeId, Vec<String>)> {
        self.world.sighted()
    }

    fn late(&mut self) -> bool {
        VolumeSource::late(self.world)
    }

    fn spent_us(&mut self) -> Option<u64> {
        self.spent_us
    }
}

fn ticked(
    cell: &mut Cell,
    spent_us: Option<u64>,
    lags_us: &[u64],
) -> (ZonePart, Vec<Option<Discard>>) {
    for number in 1..=cell.fixture.hosts {
        cell.fixture.publish(number, &[]);
    }
    let directory = Ok(cell.fixture.directory());
    let mut sources = Timed {
        world: &mut cell.fixture.world,
        spent_us,
    };
    let ticked = cell.zone.tick(directory, &mut sources, cell.now_us);
    let mut refused = Vec::new();
    for &lag_us in lags_us {
        cell.lag_us = lag_us;
        refused.push(cell.try_actuate(&ticked.survey).err());
    }
    cell.lag_us = 0;
    cell.after_actuate();
    (ticked.part, refused)
}

fn counts(spent: &[u64]) -> (Vec<u32>, Vec<ZonePart>) {
    let mut cell = Cell::new(2, 1);
    assert_eq!(cell.bounds.config().tick_us, TICK);
    let parts: Vec<ZonePart> = (spent.iter())
        .map(|&spent_us| ticked(&mut cell, Some(spent_us), &[]).0)
        .collect();
    cell.clean();
    (parts.iter().map(|part| part.surveys_late).collect(), parts)
}

#[test]
fn three_late_surveys_in_a_row_ticket_on_the_third_status_and_one_or_two_raise_nothing() {
    let (late, parts) = counts(&[TICK, TICK + 1, 3 * TICK, 2 * TICK]);
    assert_eq!(late, [1, 2, 3, 4]);
    assert_eq!(fired_on_parts("surveys-late", &parts[..2]), 0);
    assert_eq!(fired_on_parts("surveys-late", &parts[..3]), 1);
    assert_eq!(
        fired_on_parts("surveys-late", &parts),
        1,
        "one firing a run"
    );
    let third = fired_on_parts("surveys-late", &parts[2..3]);
    assert_eq!(
        third, 1,
        "an evaluator that holds the one status that reads 3"
    );
    let (two, parts) = counts(&[TICK, 2 * TICK, TICK - 1, TICK, TICK, TICK - 1]);
    assert_eq!(two, [1, 2, 0, 1, 2, 0]);
    assert_eq!(fired_on_parts("surveys-late", &parts), 0, "runs of two");
    let (one, parts) = counts(&[TICK, TICK - 1, TICK, TICK - 1, TICK]);
    assert_eq!(one, [1, 0, 1, 0, 1]);
    assert_eq!(fired_on_parts("surveys-late", &parts), 0, "runs of one");
    let kept = [parts[0].clone(), parts[2].clone(), parts[4].clone()];
    let lost = fired_on_parts("surveys-late", &kept);
    assert_eq!(
        lost, 0,
        "three statuses that read 1, the two between them lost"
    );
    let again = [1, 2, 3, 4, 0, 3].iter().enumerate().map(|(at, &count)| {
        let mut part = blank(1, at as u64 + 1);
        part.surveys_late = count;
        part
    });
    let again: Vec<ZonePart> = again.collect();
    assert_eq!(fired_on_parts("surveys-late", &again), 2, "a second run");
    let pair = Twin {
        fault: [late[0], late[1], late[2]],
        clean: [two[0], two[1], two[2]],
    };
    assert_eq!(pair, controls::surveys_late());
}

#[test]
fn a_refused_act_counts_its_tick_behind_a_survey_on_time_and_an_admitted_act_ends_the_run() {
    let mut cell = Cell::new(2, 1);
    let overrun = Some(Discard::Overrun);
    let read = |cell: &mut Cell, spent_us, lags_us: &[u64]| {
        let (part, refused) = ticked(cell, spent_us, lags_us);
        (part.surveys_late, refused)
    };
    for run in 0..4 {
        let part = read(&mut cell, Some(TICK - 1), &[TICK]);
        assert_eq!(part, (run, vec![overrun]), "a survey 1 us inside the tick");
    }
    let admitted = read(&mut cell, Some(TICK - 1), &[TICK - 1]);
    assert_eq!(admitted, (4, vec![None]), "behind the fourth refusal");
    assert_eq!(read(&mut cell, Some(TICK - 1), &[]), (0, vec![]));
    let twice = read(&mut cell, None, &[TICK, TICK + S]);
    assert_eq!(twice, (0, vec![overrun, overrun]));
    let once = read(&mut cell, None, &[]);
    assert_eq!(
        once,
        (1, vec![]),
        "one tick behind two refusals of one survey"
    );
    assert_eq!(read(&mut cell, None, &[]), (0, vec![]), "no act refused");
    let both = read(&mut cell, Some(TICK), &[TICK]);
    assert_eq!(both, (1, vec![overrun]), "late by both readings");
    assert_eq!(read(&mut cell, Some(TICK - 1), &[]), (1, vec![]));
    for run in 1..=2 {
        let late = read(&mut cell, Some(2 * TICK), &[TICK]);
        assert_eq!(
            late,
            (run, vec![overrun]),
            "a tick on time parts the two runs"
        );
    }
    cell.restart();
    assert_eq!(read(&mut cell, None, &[]), (0, vec![]), "a new loop");
    cell.clean();
}

#[test]
fn a_survey_with_no_stated_time_ends_the_run_of_a_late_one() {
    let mut cell = Cell::new(2, 1);
    let spent = [Some(TICK), None, None];
    let read = spent.map(|spent_us| ticked(&mut cell, spent_us, &[]).0.surveys_late);
    assert_eq!(read, [1, 0, 0]);
    cell.clean();
}
