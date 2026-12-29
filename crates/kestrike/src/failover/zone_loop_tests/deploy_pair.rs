use super::*;

const CANARY: u32 = 1;
const PAIRED: u32 = 2;
const NEXT: u32 = 3;
const WAVE: Color = Color(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Whole,
    PairedOwnerWithdrawn,
    PairedOwnerSealsNoEntry,
    PairedOwnerHeldRestart,
    RestartedHostSealsNoStandbyEntry,
    PairedOwnerHostSilent,
    CanaryOwnerWithdrawn,
}

impl Shape {
    const ALL: [Self; 7] = [
        Self::Whole,
        Self::PairedOwnerWithdrawn,
        Self::PairedOwnerSealsNoEntry,
        Self::PairedOwnerHeldRestart,
        Self::RestartedHostSealsNoStandbyEntry,
        Self::PairedOwnerHostSilent,
        Self::CanaryOwnerWithdrawn,
    ];

    /// A `true` result tells the caller to include `owned` in the host's report.
    fn owner(self, record: &ShardRecord, owned: &mut VolumeEntry) -> bool {
        let withdraw = |owned: &mut VolumeEntry| {
            owned.withdrawal = Some(Withdrawal::Conflict);
            owned.serving = Some(Serving::Withdrawn);
        };
        match (self, owned.shard.get()) {
            (Self::PairedOwnerWithdrawn, PAIRED) | (Self::CanaryOwnerWithdrawn, CANARY) => {
                withdraw(owned);
            }
            (Self::PairedOwnerSealsNoEntry, PAIRED) => return false,
            (Self::PairedOwnerHeldRestart, PAIRED) => {
                *owned = super::super::held::held(record);
            }
            _ => {}
        }
        true
    }

    fn stands_by(self, shard: u32) -> bool {
        !(self == Self::RestartedHostSealsNoStandbyEntry && shard == PAIRED)
    }
}

/// `surveyed_keeping` of the parent module, with the entries of the pair under `shape`.
fn surveyed_under(cell: &mut Actuated, shape: Shape) -> Survey {
    let records: Vec<ShardRecord> = (1..=cell.fixture.shards)
        .map(|number| cell.shard(number))
        .collect();
    for number in 1..=cell.fixture.hosts {
        if cell.silent.contains(&number) {
            continue;
        }
        let mut entries = Vec::new();
        for record in &records {
            let (name, shard) = (record.active, record.shard.get());
            if record.owner == host(number) {
                let mut owned = VolumeEntry {
                    serving: Some(Serving::Serving),
                    served: Some(5),
                    read_defects: Some(0),
                    metadata: Some(crate::failover::report::Metadata::Open),
                    retention: crate::failover::rollout::tests::kept(),
                    ..entry(
                        name.as_str(),
                        shard,
                        record.generation.get(),
                        record.attempts,
                    )
                };
                if shape.owner(record, &mut owned) {
                    entries.push(owned);
                }
            } else if record.standby == Some(host(number)) && shape.stands_by(shard) {
                entries.push(VolumeEntry {
                    shard: record.shard,
                    named: Some(true),
                    phase: Some(Phase::Standby),
                    ..bare(name.as_str(), RecordedRole::Standby)
                });
            }
        }
        cell.fixture.publish(number, &entries);
    }
    let directory = Ok(cell.fixture.directory());
    (cell.zone).survey(directory, &mut cell.fixture.world, cell.now_us)
}

fn zone() -> Actuated {
    let mut cell = Actuated::new(6, 4);
    cell.fixture.waiting = true;
    for entry in &mut cell.fixture.listing.as_mut().unwrap().hosts {
        entry.placement.color = Color([1, 2, 0, 2, 1, 0][entry.host.get() as usize - 1]);
    }
    for (number, standby) in [(CANARY, 1), (PAIRED, 2), (NEXT, 6), (4, 6)] {
        super::super::survey::designate_attached(&mut cell.fixture, number, host(standby));
    }
    for number in 1..=6 {
        cell.fixture.digests.insert(number, OLD);
    }
    let owners = [CANARY, PAIRED, NEXT].map(|number| cell.shard(number).owner.get());
    assert_eq!(owners, [2, 3, 4]);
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

#[derive(Debug, Default)]
struct Seen {
    ticks: usize,
    admitted: Vec<(u64, u32)>,
    last: Option<(State, Option<Reason>)>,
    next_at: Option<usize>,
    done_at: Option<usize>,
    clock_at: Option<usize>,
    past_at: Option<usize>,
    counted_s: Option<u64>,
}

fn tick(cell: &mut Actuated, shape: Shape, step: &str, seen: &mut Seen) {
    let survey = surveyed_under(cell, shape);
    let survey = acted(cell, survey);
    let outcome = cell.zone.deployed().unwrap().clone();
    let admitted: Vec<(u64, u32)> = (outcome.admitted.iter())
        .map(|action| (action.host.get(), action.shard.0.get()))
        .collect();
    let unreleased: Vec<u64> = (cell.zone.unreleased().unwrap().iter())
        .map(|action| action.host.get())
        .collect();
    let plan = survey.plan();
    let paired = (plan.shards.iter())
        .find(|row| row.shard.get() == PAIRED)
        .map(|row| {
            format!(
                "{:?}/{:?}/protected={}",
                row.state, row.blocker, row.protected
            )
        });
    let steps: Vec<String> = (plan.steps.iter())
        .filter(|step| step.shard().get() == PAIRED)
        .map(|step| {
            let text = format!("{step:?}");
            text.split([' ', '{', '(']).next().unwrap_or("").to_owned()
        })
        .collect();
    let unserved = (survey.status().shards.iter())
        .find(|row| row.shard.get() == PAIRED)
        .map(|row| {
            (
                row.unserved.is_some(),
                row.exposure_us.is_some(),
                row.overdue,
            )
        });
    println!(
        "L|{shape:?}|{}|{step}|gate={:?}/{:?}|decisions={}|admitted={admitted:?}|unreleased={unreleased:?}|paired={paired:?}|steps={steps:?}|status={:?}|unserved={unserved:?}",
        seen.ticks,
        outcome.state,
        outcome.reason,
        outcome.decisions.len(),
        gate_pair(&survey)
    );
    seen.ticks += 1;
    seen.admitted.extend(admitted);
    seen.last = Some((outcome.state, outcome.reason));
    let clock = (survey.status().shards.iter())
        .find(|row| row.shard.get() == PAIRED)
        .and_then(|row| row.unserved);
    let at = seen.ticks - 1;
    if let Some(clock) = clock {
        seen.clock_at.get_or_insert(at);
        if clock.past {
            seen.past_at.get_or_insert(at);
        }
        seen.counted_s = Some(clock.counted_us / S);
    }
    if seen.admitted.iter().any(|&(_, shard)| shard == NEXT) {
        seen.next_at.get_or_insert(at);
    }
    if outcome.state == State::Done {
        seen.done_at.get_or_insert(at);
    }
}

fn traced(shape: Shape) -> Seen {
    let mut cell = zone();
    cell.zone.phased(start_of(WAVE)).unwrap();
    let mut seen = Seen::default();
    tick(&mut cell, Shape::Whole, "start", &mut seen);
    tick(&mut cell, Shape::Whole, "sent", &mut seen);
    restart_in_place(&mut cell, CANARY);
    if shape == Shape::RestartedHostSealsNoStandbyEntry {
        cell.fixture.waiting = false;
    }
    if shape == Shape::PairedOwnerHostSilent {
        cell.silent.push(3);
    }
    for _ in 0..3 {
        tick(&mut cell, shape, "restarted", &mut seen);
    }
    name_checkpoint(&mut cell, CANARY);
    let mut next_at = None;
    for n in 0..120 {
        tick(&mut cell, shape, "named", &mut seen);
        let admitted = seen.admitted.iter().any(|&(_, shard)| shard == NEXT);
        if next_at.is_none() && admitted {
            next_at = Some(n);
        }
        if next_at.is_some_and(|at| n == at + 1) {
            restart_in_place(&mut cell, NEXT);
        }
        if next_at.is_some_and(|at| n == at + 4) {
            name_checkpoint(&mut cell, NEXT);
        }
    }
    println!(
        "LS|{shape:?}|ticks={}|next_at={:?}|done_at={:?}|last={:?}|clock_at={:?}|past_at={:?}|counted_s={:?}",
        seen.ticks,
        seen.next_at,
        seen.done_at,
        seen.last,
        seen.clock_at,
        seen.past_at,
        seen.counted_s
    );
    seen
}

#[test]
fn the_loop_s_wave_prints_each_shape_of_the_pair() {
    for shape in Shape::ALL {
        traced(shape);
    }
}

#[test]
fn a_wave_of_the_loop_admits_no_restart_beside_an_unplanned_withdrawal_of_the_owner_its_restarted_host_stands_by_for()
 {
    let own = traced(Shape::CanaryOwnerWithdrawn);
    assert_eq!(own.last, Some((State::Halted, Some(Reason::Withdrawal))));
    assert!(own.admitted.iter().all(|&(_, shard)| shard == CANARY));
    let paired = traced(Shape::PairedOwnerWithdrawn);
    let beside: Vec<(u64, u32)> = (paired.admitted.iter())
        .copied()
        .filter(|&(_, shard)| shard != CANARY)
        .collect();
    assert_eq!(
        beside,
        [],
        "the loop's gate ended {:?} and admitted a restart beside shard 2, which no host serves",
        paired.last
    );
}
