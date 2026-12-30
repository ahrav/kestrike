use super::*;
use crate::failover::sim::on_threads;

const ZONE_HOSTS: u64 = 24;
const STANDS: usize = 360;
const HELD: End = End::Stands(State::Held, Some(Reason::OwnerNotServing));

#[derive(Debug, Clone, Copy)]
struct Outage {
    fault: Fault,
    late_us: u64,
    cap: u32,
    ahead: bool,
}

impl Outage {
    fn forward(self) -> (End, Day) {
        let day = Day::over(standing_of(ZONE_HOSTS, 2), false, self.fault);
        let mut day = day.opened_under(self.cap);
        (day.late, day.ahead) = ((self.late_us, 0), self.ahead);
        let end = wave(&mut day, &[1, 0], STANDS);
        (end, day)
    }
}

fn on_the_build(day: &Day) -> usize {
    let reports = day.cell.fixture.digests.values();
    let reports = reports.filter(|&&digest| digest == NEW).count();
    let records = day.records();
    let runs = |number: &u64| {
        let mut owned = (records.iter()).filter(|record| record.owner == host(*number));
        owned.any(|record| day.processes[&record.shard.get()].build == NEW)
    };
    reports.max((1..=ZONE_HOSTS).filter(runs).count())
}

fn returned(day: &mut Day) -> Vec<End> {
    day.plan(Release {
        id: 2,
        target: OLD,
        ..release(&[1, 0])
    });
    let mut ends = vec![follow(day, STANDS)];
    while ends.len() < 4 && matches!(ends.last(), Some(End::Halted(_))) {
        let order = day.order();
        day.cell.zone.command(Command::Resume { order }).unwrap();
        ends.push(follow(day, STANDS));
    }
    ends
}

fn returns_every_host(outage: Outage, stood: (usize, usize)) {
    let (end, mut day) = outage.forward();
    let sick = day.declared(&day.records()).len();
    assert!(sick >= BRAKE, "{outage:?}: {sick} unhealthy hosts");
    let held = (end, on_the_build(&day), unserved(&day));
    assert_eq!(held, (HELD, stood.0, stood.1), "{outage:?}");
    let ends = returned(&mut day);
    let left = (on_the_build(&day), unserved(&day));
    let resumed_once = vec![End::Halted(Reason::Takeover), End::Done];
    assert_eq!((ends, left), (resumed_once, (0, 0)), "{outage:?}");
}

#[test]
fn a_rollback_returns_every_host_of_a_build_whose_fault_shows_at_300_s_and_leaves_no_shard_out() {
    on_threads(2, |at| {
        let outage = Outage {
            fault: Fault::Pairs,
            late_us: 300 * S,
            cap: 1,
            ahead: at == 1,
        };
        returns_every_host(outage, (4, 16));
    });
}

#[test]
fn a_rollback_returns_every_host_of_a_build_that_strikes_owners_on_either_build_at_a_host_cap_of_3()
{
    on_threads(2, |at| {
        let outage = Outage {
            fault: Fault::Either,
            late_us: 400 * S,
            cap: 3,
            ahead: at == 1,
        };
        returns_every_host(outage, (10, 40));
    });
}
