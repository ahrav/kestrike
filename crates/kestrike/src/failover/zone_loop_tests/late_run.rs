//! The `surveys-late` alarm reads the consecutive late-survey count from `zones.surveys_late`.

use crate::failover::attachments::Unlisted;
use crate::failover::records::{Host, VolumeId};
use crate::failover::report::alarm_tests::controls::{self, Twin};
use crate::failover::report::alarm_tests::fired_on_parts;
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
    fn latest(&mut self, host: Host) -> Result<Option<Vec<u8>>, Unreachable> {
        self.world.latest(host)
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

/// When `lag_us` is `Some(delay)`, `ticked` calls `Cell::try_actuate` with a survey age of `delay` microseconds.
fn ticked(
    cell: &mut Cell,
    spent_us: Option<u64>,
    lag_us: Option<u64>,
) -> (ZonePart, Option<Discard>) {
    for number in 1..=cell.fixture.hosts {
        cell.fixture.publish(number, &[]);
    }
    let directory = Ok(cell.fixture.directory());
    let mut sources = Timed {
        world: &mut cell.fixture.world,
        spent_us,
    };
    let ticked = cell.zone.tick(directory, &mut sources, cell.now_us);
    let refused = lag_us.and_then(|lag_us| {
        cell.lag_us = lag_us;
        cell.try_actuate(&ticked.survey).err()
    });
    cell.lag_us = 0;
    cell.after_actuate();
    (ticked.part, refused)
}

fn counts(spent: &[u64]) -> (Vec<u32>, Vec<ZonePart>) {
    let mut cell = Cell::new(2, 1);
    assert_eq!(cell.bounds.config().tick_us, TICK);
    let parts: Vec<ZonePart> = (spent.iter())
        .map(|&spent_us| ticked(&mut cell, Some(spent_us), None).0)
        .collect();
    cell.clean();
    (parts.iter().map(|part| part.surveys_late).collect(), parts)
}

/// The `surveys-late` alarm fires once per run, on the third consecutive status with `surveys_late > 0`.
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
    let (two, parts) = counts(&[TICK, 2 * TICK, TICK - 1, TICK, TICK, TICK - 1]);
    assert_eq!(two, [1, 2, 0, 1, 2, 0]);
    assert_eq!(fired_on_parts("surveys-late", &parts), 0, "runs of two");
    let (one, parts) = counts(&[TICK - 1, TICK, TICK - 1, TICK, 0]);
    assert_eq!(one, [0, 1, 0, 1, 0]);
    assert_eq!(fired_on_parts("surveys-late", &parts), 0, "runs of one");
    let pair = Twin {
        fault: [late[0], late[1], late[2]],
        clean: [two[0], two[1], two[2]],
    };
    assert_eq!(pair, controls::surveys_late());
}

#[test]
fn a_refused_actuation_counts_its_tick_once_in_the_next_part_and_an_admitted_one_ends_the_run() {
    let mut cell = Cell::new(2, 1);
    let overrun = Some(Discard::Overrun);
    let read = |cell: &mut Cell, spent_us, lag_us| {
        let (part, refused) = ticked(cell, spent_us, lag_us);
        (part.surveys_late, refused)
    };
    assert_eq!(read(&mut cell, None, Some(TICK)), (0, overrun));
    assert_eq!(read(&mut cell, None, Some(TICK + S)), (1, overrun));
    assert_eq!(read(&mut cell, None, Some(TICK - 1)), (2, None));
    assert_eq!(
        read(&mut cell, None, None),
        (0, None),
        "behind the admitted tick"
    );
    assert_eq!(read(&mut cell, Some(TICK), Some(TICK)), (1, overrun));
    assert_eq!(read(&mut cell, None, None), (1, None), "no reading");
    assert_eq!(read(&mut cell, Some(TICK - 1), Some(TICK)), (0, overrun));
    assert_eq!(read(&mut cell, None, None), (1, None));
    assert_eq!(read(&mut cell, Some(2 * TICK), None), (2, None));
    cell.restart();
    assert_eq!(read(&mut cell, None, None), (0, None), "a new loop");
    cell.clean();
}
