use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;
use crate::failover::report::{
    Exit, ExitOperation, ExitStatus, Health, Hold, Recovery, RecoveryKind, RecoveryOutcome,
    RecoveryTimes, Retention,
};
use crate::failover::serving::State as Serving;
use crate::net::ownership::ActivatedEpoch;

const SIZE: (u64, u32) = (12, 24);
const WRONG: u64 = 7;
const LOST: u64 = 2;
const TICKS: usize = 120;
const MOST: u64 = u64::MAX;

fn most() -> Gauge {
    Gauge::known(0, MOST)
}

fn full() -> Gauge {
    Gauge::known(MOST, MOST)
}

fn all(gauge: Gauge) -> Headroom {
    Headroom {
        ram: gauge,
        cpu_load: gauge,
        iops: gauge,
        bandwidth: gauge,
        attachments: gauge,
        workers: gauge,
        recovery: gauge,
    }
}

fn each(mut entries: Vec<VolumeEntry>, change: fn(&mut VolumeEntry)) -> Vec<VolumeEntry> {
    entries.iter_mut().for_each(change);
    entries
}

fn strangers(lab: &Lab) -> Vec<(u32, ShardRecord)> {
    let own = host(WRONG);
    let shards = 1..=lab.cell.fixture.shards;
    let records = shards.map(|number| (number, lab.cell.shard(number)));
    records
        .filter(|(number, record)| {
            record.owner != own
                && record.standby != Some(own)
                && lab.cell.volume(*number).live(own).is_none()
        })
        .collect()
}

fn claims(lab: &Lab, shape: fn(&mut VolumeEntry)) -> Vec<VolumeEntry> {
    let claim = |(number, record): (u32, ShardRecord)| {
        let generation = record.generation.get();
        let mut entry = super::super::observe::entry("vol-0a", number, generation, record.attempts);
        entry.volume = record.active;
        shape(&mut entry);
        entry
    };
    strangers(lab).into_iter().map(claim).collect()
}

fn with(lab: &Lab, mut entries: Vec<VolumeEntry>, shape: fn(&mut VolumeEntry)) -> Vec<VolumeEntry> {
    entries.extend(claims(lab, shape));
    entries
}

fn owner_claim(entry: &mut VolumeEntry) {
    entry.phase = Some(Phase::Serving);
    entry.serving = Some(Serving::Serving);
    entry.served = Some(MOST);
}

fn hold_claim(entry: &mut VolumeEntry) {
    entry.tenure = None;
    entry.role = Some(RecordedRole::Unrecorded);
    entry.phase = Some(Phase::Held);
    entry.hold = Some(Hold::Held);
}

fn standby_claim(entry: &mut VolumeEntry) {
    entry.tenure = None;
    entry.role = Some(RecordedRole::Standby);
    entry.phase = Some(Phase::Standby);
    entry.named = Some(true);
}

fn exits(entry: &mut VolumeEntry) {
    if entry.role == Some(RecordedRole::Owner) {
        entry.exit = Some(Exit {
            operation: ExitOperation::new([0xff; 16]).unwrap(),
            status: ExitStatus::Draining,
        });
        entry.roll_active = Some(true);
    }
}

fn owned(entry: &VolumeEntry) -> bool {
    entry.role == Some(RecordedRole::Owner)
}

fn withheld(entry: &mut VolumeEntry) {
    entry.withheld = owned(entry);
}

fn quarantined(entry: &mut VolumeEntry) {
    entry.quarantine = owned(entry);
}

fn flipping(entry: &mut VolumeEntry) {
    entry.flip = owned(entry);
}

fn spent(entry: &mut VolumeEntry) {
    entry.spent = owned(entry);
}

fn ages(entry: &mut VolumeEntry) {
    entry.report_age_us = Some(MOST);
    entry.checkpoint_age_us = Some(MOST);
}

fn recovered(entry: &mut VolumeEntry) {
    entry.recovery = Recovery {
        kind: Some(RecoveryKind::Restart),
        outcome: Some(RecoveryOutcome::Completed),
        attempts: Some(u32::MAX),
        age_us: Some(MOST),
        ..entry.recovery
    };
}

fn timed(entry: &mut VolumeEntry) {
    entry.times = RecoveryTimes {
        loaded_us: Some(MOST),
        live_us: Some(MOST),
        first_hit_us: Some(MOST),
        retained_us: Some(MOST),
        fill_us: Some(MOST),
    };
}

fn counts(entry: &mut VolumeEntry) {
    entry.served = Some(MOST);
    entry.own_records = Some(u32::MAX);
    entry.read_defects = Some(MOST);
    entry.captures.refused = Some(MOST);
    entry.captures.abandoned = Some(MOST);
    entry.store.unknown = Some(MOST);
    entry.store.unavailable = Some(MOST);
    entry.store.refused = Some(MOST);
    entry.store.log = Some(MOST);
    (entry.invalidations, entry.attaches) = (full(), full());
    (entry.coverage.saturated, entry.coverage.largest) = (full(), full());
    (entry.suffix.blocks, entry.suffix.flush_lag_us) = (full(), Some(MOST));
    (entry.recovery_io.peak, entry.recovery_io.saturated) = (full(), Some(MOST));
    entry.pressure.frontier = full();
    entry.pressure.ancestry = full();
    entry.pressure.quarantine = full();
    entry.pressure.full = Gauge::known(3, 3);
}

fn unserved(entry: &mut VolumeEntry) {
    entry.served = Some(0);
}

fn retained(entry: &mut VolumeEntry) {
    entry.retention = Some(Retention {
        first_damage: None,
        installed: MOST,
        omitted: MOST,
        held_units: MOST,
        failed_units: 0,
        unread_units: 0,
        suffix_damage: u32::MAX,
        suffix_tails: u32::MAX,
        suffix_dropped: MOST,
        suffix_unread: MOST,
        slot_superseded: MOST,
        slot_withheld: MOST,
    });
}

fn far(entry: &mut VolumeEntry) {
    let generation = ShardGeneration::new(u64::from(u32::MAX)).unwrap();
    let epoch = ActivatedEpoch::new(ActivatedEpoch::MAX).unwrap();
    if entry.tenure.is_some() {
        entry.tenure = Some((generation, epoch));
    }
}

const TRUTH: Twist = |_, state, entries| (state, entries);

const TWISTS: [(&str, Twist); 29] = [
    (
        "every gauge empty of the largest limit",
        |_, state, entries| {
            let headroom = all(most());
            (HostState { headroom, ..state }, entries)
        },
    ),
    (
        "every gauge full at the largest limit",
        |_, state, entries| {
            let headroom = all(full());
            (HostState { headroom, ..state }, entries)
        },
    ),
    ("every gauge empty of a limit of 1", |_, state, entries| {
        let headroom = all(Gauge::known(0, 1));
        (HostState { headroom, ..state }, entries)
    }),
    ("era 0", |_, mut state, entries| {
        state.build.era = 0;
        (state, entries)
    }),
    ("the largest era", |_, mut state, entries| {
        state.build.era = u32::MAX;
        (state, entries)
    }),
    ("a build digest of ones", |_, mut state, entries| {
        state.build.digest = Some([0xff; 32]);
        (state, entries)
    }),
    (
        "self-suspicion at the largest dwell",
        |_, mut state, entries| {
            state.detector.self_suspect_us = Some(MOST);
            (state, entries)
        },
    ),
    ("self-suspicion of 1", |_, mut state, entries| {
        state.detector.self_suspect_us = Some(1);
        (state, entries)
    }),
    (
        "the largest count of nominations",
        |_, mut state, entries| {
            state.detector.nominations = Some(MOST);
            (state, entries)
        },
    ),
    (
        "peers and missing producers at the largest count",
        |_, mut state, entries| {
            let members = Members::Known {
                used: MOST,
                limit: MOST,
            };
            (state.detector.peers, state.producer_missing) = (members, members);
            (state, entries)
        },
    ),
    ("an unhealthy host", |_, mut state, entries| {
        state.health = Some(Health::Unhealthy);
        (state, entries)
    }),
    (
        "recovery I/O full at the largest limit",
        |_, mut state, entries| {
            state.recovery_io = full();
            (state, entries)
        },
    ),
    (
        "every count of an entry at its largest",
        |_, state, entries| (state, each(entries, counts)),
    ),
    ("a served count of 0", |_, state, entries| {
        (state, each(entries, unserved))
    }),
    (
        "the report's and the checkpoint's age at their largest",
        |_, state, entries| (state, each(entries, ages)),
    ),
    (
        "a completed restart of the largest count and age",
        |_, state, entries| (state, each(entries, recovered)),
    ),
    ("every recovery time at its largest", |_, state, entries| {
        (state, each(entries, timed))
    }),
    ("a retention account at its largest", |_, state, entries| {
        (state, each(entries, retained))
    }),
    (
        "every tenure at the largest generation and epoch",
        |_, state, entries| (state, each(entries, far)),
    ),
    ("each owner's entry withheld", |_, state, entries| {
        (state, each(entries, withheld))
    }),
    ("each owner's entry in quarantine", |_, state, entries| {
        (state, each(entries, quarantined))
    }),
    ("each owner's entry asks for a flip", |_, state, entries| {
        (state, each(entries, flipping))
    }),
    ("each owner's entry spent", |_, state, entries| {
        (state, each(entries, spent))
    }),
    (
        "an exit in progress and a roll on each owned shard",
        |_, state, entries| (state, each(entries, exits)),
    ),
    (
        "an owner's entry for each shard of another host",
        |lab, state, entries| (state, with(lab, entries, owner_claim)),
    ),
    (
        "a held entry for each shard of another host",
        |lab, state, entries| (state, with(lab, entries, hold_claim)),
    ),
    (
        "a named standby's entry for each shard of another host",
        |lab, state, entries| (state, with(lab, entries, standby_claim)),
    ),
    ("no entry at all", |_, state, _| (state, Vec::new())),
    ("the truth", TRUTH),
];

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Trace {
    rows: Vec<Vec<(u32, String)>>,
    steps: Vec<Vec<String>>,
    ends: Vec<String>,
    touched: Vec<u32>,
    unsealed: Vec<String>,
    bare: Vec<usize>,
    drawn: usize,
    dropped: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Quiet,
    Loss,
    Chosen,
}

fn settled(kind: Kind) -> Lab {
    let mut lab = zone(SIZE, WRONG, Maker::Fixture);
    if kind == Kind::Chosen {
        lab.fill();
    }
    (lab.product, lab.parts) = (true, true);
    lab = lab.run(200);
    assert_eq!(lab.figures.bare.last(), Some(&0), "the bring-up settles");
    lab.roles = lab.roles();
    if kind == Kind::Chosen {
        lab.full = false;
        lab.cell.fixture.world.faults.full.clear();
    }
    if kind != Kind::Quiet {
        lab.lose(match kind {
            Kind::Chosen => 1,
            _ => LOST,
        });
    }
    lab.restart_counts();
    lab
}

fn shard_of(step: &str) -> Option<u32> {
    let from = step.find("shard: Shard(")? + "shard: Shard(".len();
    let digits: String = step[from..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn traced(kind: Kind, twist: Option<Twist>, stamp: Option<u64>, ticks: usize) -> Trace {
    let mut lab = settled(kind);
    (lab.twist, lab.stamp) = (twist, stamp);
    let own = host(WRONG);
    let mut trace = Trace::default();
    let (owned, stood) = lab.roles.get(&WRONG).cloned().unwrap_or_default();
    let mut touched: BTreeMap<u32, ()> = owned.into_iter().chain(stood).map(|n| (n, ())).collect();
    for _ in 0..ticks {
        let (survey, outcomes) = lab.round();
        trace.dropped += survey.observation().dropped;
        trace.rows.push(lab.rows.clone());
        let steps = outcomes.iter();
        trace.steps.push(
            steps
                .map(|outcome| format!("{:?} -> {:?}", outcome.step, outcome.verdict))
                .collect(),
        );
        for number in 1..=lab.cell.fixture.shards {
            let record = lab.cell.shard(number);
            let held = lab.cell.volume(number).live(own).is_some();
            if held || record.owner == own || record.standby == Some(own) {
                touched.insert(number, ());
            }
        }
        for number in lab.named() {
            touched.insert(number, ());
        }
    }
    for number in 1..=lab.cell.fixture.shards {
        let record = lab.cell.shard(number);
        trace.ends.push(format!(
            "{:?} {} {} {:?} {:?} covered {}",
            record.owner,
            record.generation.get(),
            record.attempts,
            record.active,
            record.standby,
            lab.covered(number)
        ));
    }
    trace.touched = touched.into_keys().collect();
    trace.unsealed = lab.unsealed.clone();
    trace.bare = lab.figures.bare.clone();
    trace.drawn = lab.figures.drawn.len();
    trace
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Differs {
    strange: usize,
    own: usize,
    first: Option<String>,
}

fn differs(twin: &Trace, run: &Trace) -> Differs {
    let mut out = Differs::default();
    let mut note = |strange: bool, line: String| match strange {
        true => {
            out.strange += 1;
            out.first.get_or_insert(line);
        }
        false => out.own += 1,
    };
    let strange = |number: u32| !run.touched.contains(&number);
    for (tick, (was, is)) in twin.rows.iter().zip(&run.rows).enumerate() {
        for (a, b) in was.iter().zip(is).filter(|(a, b)| a != b) {
            note(strange(b.0), format!("tick {tick}: row {a:?} reads {b:?}"));
        }
    }
    for (tick, (was, is)) in twin.steps.iter().zip(&run.steps).enumerate() {
        let gone = was.iter().filter(|step| !is.contains(step));
        let come = is.iter().filter(|step| !was.contains(step));
        for (kind, step) in gone.map(|s| ("no", s)).chain(come.map(|s| ("a new", s))) {
            let number = shard_of(step);
            let far = number.is_none_or(strange);
            note(far, format!("tick {tick}: {kind} step {step}"));
        }
    }
    for (number, (a, b)) in twin.ends.iter().zip(&run.ends).enumerate() {
        if a != b {
            let number = number as u32 + 1;
            note(
                strange(number),
                format!("at the end: shard {number} {a} reads {b}"),
            );
        }
    }
    out
}

struct Row {
    name: &'static str,
    refusal: Option<String>,
    panic: Option<String>,
    differs: Differs,
    touched: usize,
    bare_at_end: usize,
    last_bare: Option<usize>,
    drawn: usize,
    dropped: usize,
}

fn row(name: &'static str, twin: &Trace, run: Result<Trace, String>) -> Row {
    let (panic, run) = match run {
        Ok(run) => (None, run),
        Err(panic) => (Some(panic), Trace::default()),
    };
    Row {
        name,
        refusal: run.unsealed.first().cloned(),
        panic,
        differs: differs(twin, &run),
        touched: run.touched.len(),
        bare_at_end: run.bare.last().copied().unwrap_or(0),
        last_bare: run.bare.iter().rposition(|bare| *bare > 0),
        drawn: run.drawn,
        dropped: run.dropped,
    }
}

fn swept(kind: Kind, ticks: usize) -> Vec<Row> {
    let twin = traced(kind, None, None, ticks);
    println!(
        "   the twin: {} shards touched by host {WRONG}, {} drawn, {} bare at the end, last bare tick {:?}",
        twin.touched.len(),
        twin.drawn,
        twin.bare.last().copied().unwrap_or(0),
        twin.bare.iter().rposition(|bare| *bare > 0)
    );
    let mut rows = Vec::new();
    let runs = TWISTS
        .iter()
        .map(|(name, twist)| (*name, Some(*twist), None));
    let stamped: (&str, Option<Twist>, Option<u64>) = ("the largest seal time", None, Some(MOST));
    for (name, twist, stamp) in runs.chain([stamped]) {
        let twist = twist.or(Some(TRUTH));
        let run = catch_unwind(AssertUnwindSafe(|| traced(kind, twist, stamp, ticks)));
        let run = run.map_err(|payload| {
            let text = payload.downcast_ref::<String>().cloned();
            text.or_else(|| {
                payload
                    .downcast_ref::<&str>()
                    .map(|text| (*text).to_string())
            })
            .unwrap_or_else(|| "a panic with no text".to_string())
        });
        let row = row(name, &twin, run);
        println!(
            "   {:<56} sealed {:<5} | panic {:<5} | rows and steps that differ on shards of other hosts {:>4}, on its own {:>4} | touched {:>2}, drawn {:>2}, refused reads {:>3} | bare at the end {:>2}, last bare tick {:?}{}",
            row.name,
            row.refusal.is_none(),
            row.panic.is_some(),
            row.differs.strange,
            row.differs.own,
            row.touched,
            row.drawn,
            row.dropped,
            row.bare_at_end,
            row.last_bare,
            match (&row.refusal, &row.panic, &row.differs.first) {
                (Some(refusal), _, _) => format!(" | the seal refuses {refusal}"),
                (_, Some(panic), _) => format!(" | {panic}"),
                (_, _, Some(first)) => format!(" | first: {first}"),
                _ => String::new(),
            }
        );
        rows.push(row);
    }
    rows
}

const REFUSED: [&str; 5] = [
    "the report's and the checkpoint's age at their largest",
    "each owner's entry withheld",
    "each owner's entry in quarantine",
    "each owner's entry asks for a flip",
    "each owner's entry spent",
];

fn names(rows: &[Row], of: impl Fn(&Row) -> bool) -> Vec<&'static str> {
    let rows = rows.iter().filter(|row| of(row));
    rows.map(|row| row.name).collect()
}

#[test]
fn a_settled_zone_beside_a_report_whose_numbers_stand_at_their_ends() {
    println!("== a settled zone of {SIZE:?}, host {WRONG} sends each report for {TICKS} ticks");
    let rows = swept(Kind::Quiet, TICKS);
    let stopped = names(&rows, |row| row.panic.is_some());
    let reached = names(&rows, |row| row.differs.strange > 0);
    let changed = names(&rows, |row| row.refusal.is_none() && row.differs.own > 0);
    println!(
        "   stopped the tick: {stopped:?}; reached a shard of another host: {reached:?}; changed a row of its own: {changed:?}"
    );
    assert_eq!((stopped.len(), reached.len(), changed.len()), (0, 0, 0));
    assert_eq!(names(&rows, |row| row.refusal.is_some()), REFUSED);
    assert!(rows.iter().all(|row| row.dropped == 0));
}

#[test]
fn the_loss_of_another_host_beside_such_a_report() {
    println!(
        "== the same zone, host {LOST} ends at tick 0, host {WRONG} sends each report for 300 ticks"
    );
    let rows = swept(Kind::Loss, 300);
    let stopped = names(&rows, |row| row.panic.is_some());
    let reached = names(&rows, |row| row.differs.strange > 0);
    let unsettled = names(&rows, |row| row.bare_at_end > 0 || row.last_bare != Some(8));
    println!(
        "   stopped the tick: {stopped:?}; reached a shard of another host: {reached:?}; settled later than the twin: {unsettled:?}"
    );
    assert_eq!((stopped.len(), reached.len(), unsettled.len()), (0, 0, 0));
    assert_eq!(names(&rows, |row| row.refusal.is_some()), REFUSED);
}

#[test]
fn a_host_the_plan_chooses_first_sends_such_a_report() {
    println!(
        "== the same zone, host {WRONG} holds no standby role and has room, host 1 ends at tick 0, 300 ticks"
    );
    let rows = swept(Kind::Chosen, 300);
    let stopped = names(&rows, |row| row.panic.is_some());
    let unsettled = names(&rows, |row| row.bare_at_end > 0 || row.last_bare != Some(8));
    let fewer: Vec<(&str, usize)> = rows
        .iter()
        .filter(|row| row.refusal.is_none() && row.drawn != 3)
        .map(|row| (row.name, row.drawn))
        .collect();
    println!(
        "   stopped the tick: {stopped:?}; settled later than the twin: {unsettled:?}; drew fewer slots than the twin's 3: {fewer:?}"
    );
    assert_eq!((stopped.len(), unsettled.len()), (0, 0));
    let passed_over = [
        ("every gauge full at the largest limit", 0),
        ("every gauge empty of a limit of 1", 2),
        ("era 0", 0),
        ("an owner's entry for each shard of another host", 0),
        ("a held entry for each shard of another host", 0),
    ];
    assert_eq!(fewer, passed_over);
    let unsealed = rows.iter().filter(|row| row.refusal.is_some());
    assert!(unsealed.clone().all(|row| row.drawn == 0));
    assert_eq!(unsealed.map(|row| row.name).collect::<Vec<_>>(), REFUSED);
}
