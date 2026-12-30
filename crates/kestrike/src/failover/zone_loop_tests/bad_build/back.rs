use super::*;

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
    for ahead in [false, true] {
        let outage = Outage {
            fault: Fault::Pairs,
            late_us: 300 * S,
            cap: 1,
            ahead,
        };
        returns_every_host(outage, (4, 16));
    }
}

#[test]
fn a_rollback_returns_every_host_of_a_build_that_strikes_owners_on_either_build_at_a_host_cap_of_3()
{
    for ahead in [false, true] {
        let outage = Outage {
            fault: Fault::Either,
            late_us: 400 * S,
            cap: 3,
            ahead,
        };
        returns_every_host(outage, (10, 40));
    }
}

#[test]
fn probe_the_plays_and_print_them() {
    let rows = [
        (Fault::Pairs, 300, 1),
        (Fault::Either, 400, 3),
        (Fault::Pairs, 300, 3),
        (Fault::Pairs, 700, 3),
    ];
    let rule = std::env::var_os("NO_Q698").is_none();
    let shape = |day: &Day| {
        let sick = day.declared(&day.records()).len();
        format!(
            "build {} out {} taken {} sick {sick}",
            on_the_build(day),
            unserved(day),
            day.taken
        )
    };
    for (fault, late, cap) in rows {
        for ahead in [false, true] {
            for wait in [0, 60, 120, 300] {
                let outage = Outage {
                    fault,
                    late_us: late * S,
                    cap,
                    ahead,
                };
                let (end, mut day) = outage.forward();
                let halted = shape(&day);
                for _ in 0..wait {
                    day.tick();
                }
                let waited = shape(&day);
                let begun = day.cell.now_us;
                let ends = returned(&mut day);
                let back = shape(&day);
                let ticks = (day.cell.now_us - begun) / (10 * S);
                for _ in 0..100 {
                    day.tick();
                }
                println!(
                    "PLAY {fault:?} {late} s cap {cap} ahead {ahead} rule {rule} | {end:?} {halted} | {wait} ticks: {waited} | {ends:?} {back} in {ticks} | 100 on: {}",
                    shape(&day)
                );
            }
        }
    }
}
