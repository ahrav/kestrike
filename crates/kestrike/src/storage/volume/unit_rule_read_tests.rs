use std::collections::BTreeMap;

use super::super::super::sim_tests::checkpoint_entries;
use super::*;
use crate::host::fallback::{Account, Verdict, decide};
use crate::storage::device::{CommandToken, DeviceStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Failed,
    Short,
    Changed,
    Above,
    Below,
}

const KINDS: [Kind; 5] = [
    Kind::Failed,
    Kind::Short,
    Kind::Changed,
    Kind::Above,
    Kind::Below,
];

const LYING: [Kind; 3] = [Kind::Changed, Kind::Above, Kind::Below];

impl Kind {
    fn fault(self, start: u32) -> Option<Fault> {
        let at = u64::from(start) * crate::storage::IO_UNIT as u64;
        match self {
            Self::Failed => Some(Fault::Status(DeviceStatus::Kernel(-5))),
            Self::Short => Some(Fault::Short { units: 0 }),
            Self::Changed => Some(Fault::CorruptSuccess),
            Self::Above => Some(Fault::MisdirectedRead { source: at + 4096 }),
            Self::Below => at
                .checked_sub(4096)
                .map(|source| Fault::MisdirectedRead { source }),
        }
    }
}

struct World {
    records: Shared,
    medium: Media,
    readings: [(u64, u64); 2],
    served: Vec<u8>,
    e: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct End {
    outcome: MetadataOutcome,
    cause: Option<LoadCause>,
    counts: (u64, u64, u64),
    unread: (u32, u64),
    disputed: (u32, u64),
    damage: (u32, u32, u64),
    cold_root: bool,
    droppable: bool,
    verdict: Verdict,
    lost: Vec<u8>,
    writes: usize,
    reads: Vec<(u32, u32)>,
    planted: Vec<(u32, u32, Kind)>,
    refused_plants: usize,
    unchanged: bool,
}

fn world(kind: Omitted) -> World {
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let storage = reserved_storage();
    let (before, plan) = match kind {
        Omitted::AbsentRow | Omitted::Expired | Omitted::Widened { .. } => (3, First::default()),
        Omitted::AbsentInsert => {
            let plan = First {
                hole: true,
                after: 1,
                ..First::default()
            };
            (2, plan)
        }
    };
    let absent = matches!(kind, Omitted::AbsentRow | Omitted::AbsentInsert);
    UNTRUSTED.with(|untrusted| untrusted.set(absent));
    let (records, medium, filled) = first_tenure_on(&storage, before, plan);
    UNTRUSTED.with(|untrusted| untrusted.set(false));
    assert_eq!(filled, [1, 2, 3], "premise: the first tenure's three fills");
    let record = restart_tests::shard_now(&records);
    let named = record.checkpoint.expect("premise: a named checkpoint");
    let rows = checkpoint_entries(&storage, &medium, (shard(), named));
    let inserts = landed_suffix(&storage, (&record, &medium));
    let inserts = inserts.into_iter().filter_map(|record| match record {
        Record::Insert(entry) => Some(entry),
        _ => None,
    });
    let entries: Vec<_> = rows.iter().cloned().chain(inserts).collect();
    let last = (entries.iter().map(|entry| entry.deadline_ns))
        .max()
        .unwrap_or_default();
    let past = TEST_EARLIEST + PAST_EVERY_DEADLINE;
    let readings = match kind {
        Omitted::AbsentRow | Omitted::AbsentInsert => [FIXTURE_READING; 2],
        Omitted::Expired => [(past, past + 2_000_000); 2],
        Omitted::Widened { .. } => [
            (last, last + 2_000_000),
            (last.saturating_sub(1), last + 3_000_000),
        ],
    };
    READING.with(|reading| reading.set(readings[0]));
    let storage = reserved_storage();
    let over = matches!(kind, Omitted::Widened { over: true });
    let plan = Warm {
        fill: NEW.filter(|_| !over),
        alone: Some(WIDE_KEY),
        ..Warm::default()
    };
    let second = warm_tenure_on(&storage, (&records, &medium), (4, &[]), &[], plan);
    READING.with(|reading| reading.set(FIXTURE_READING));
    assert_eq!(
        (second.outcome, second.published),
        (MetadataOutcome::Open, true),
        "premise: the second tenure opens and its last fill is acknowledged"
    );
    let served: Vec<u8> = (plan.fill.map(|(new, _)| new).into_iter())
        .chain([WIDE_KEY])
        .collect();
    World {
        records,
        medium,
        readings,
        served,
        e: 5,
    }
}

fn load(world: &mut World, reading: (u64, u64), plan: &[(usize, Kind)]) -> End {
    let storage = reserved_storage();
    let mut host = client(&world.records);
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    host.bump(&read).expect("premise: the bump of E");
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    let coverage = fenced(&[]);
    let mut authority = ServingAuthority::fixture_under(session_at(3, world.e));
    world.e += 1;
    authority.warm =
        WarmSource::new(read.value(), layout(), authority.session(), &coverage).map(Box::new);
    assert!(
        authority.warm.is_some(),
        "premise: the record mints a warm source"
    );
    let buffers = arena_with(4, 9);
    let (clock, readings) = ScriptedClock::with_script();
    readings.trusted(reading.0, reading.1);
    let before = world.medium.borrow().clone();
    let (mut volume, control) =
        attach_under_clock(&storage, &buffers, &world.medium, authority, clock)
            .expect("premise: the warm attach");
    let mut seen: Vec<CommandToken> = Vec::new();
    let (mut reads, mut planted, mut refused_plants) = (Vec::new(), Vec::new(), 0);
    for _ in 0..1024 {
        if !volume.readiness().initializing() {
            break;
        }
        let ready = control.ready(Stage::Execute);
        for (candidate, token) in control.candidates(Stage::Execute).iter().zip(ready) {
            let bytes = candidate.0;
            if bytes[10] != 0 || seen.contains(&token) {
                continue;
            }
            let units = u32::from(u16::from_be_bytes([bytes[11], bytes[12]])) / 8;
            let start = u32::from_be_bytes([0, bytes[13], bytes[14], bytes[15]]);
            let number = seen.len();
            seen.push(token);
            reads.push((start, units));
            for &(_, kind) in plan.iter().filter(|(at, _)| *at == number) {
                match kind.fault(start) {
                    Some(fault) if control.try_fault(token, fault).is_ok() => {
                        planted.push((start, units, kind));
                    }
                    _ => refused_plants += 1,
                }
            }
        }
        tick(&mut volume, &control);
    }
    let outcome = volume.metadata_outcome();
    let report = volume.recovery_report().warm;
    let droppable = volume.recovery.warm_droppable();
    let account = Account {
        outcome,
        cause: report.cause,
        unread_units: report.unread_units,
        unread_blocks: report.suffix_missed,
        authority: crate::failover::serving::State::Recovering,
        identity: true,
        covered: true,
        cold_root: report.cold_root,
        spent: false,
    };
    let verdict = decide(&account);
    let writes = control.accepted(crate::storage::device::Operation::Write);
    let mut lost = Vec::new();
    if outcome == MetadataOutcome::Open {
        live(&storage, &mut volume);
        let mut reader = storage.register().expect("premise: a reader registers");
        for &n in &world.served {
            let expected: Vec<u8> = key(n)[..4].iter().chain(&body(n)).copied().collect();
            let served = match lookup(&mut reader, &key(n), 4) {
                Ok(lease) => {
                    let delivered = read_back(&mut volume, &control, &lease);
                    (delivered.status == ReadStatus::Complete).then_some(delivered.bytes)
                }
                Err(_) => None,
            };
            if served != Some(expected) {
                lost.push(n);
            }
        }
        drop(reader);
    } else {
        lost.clone_from(&world.served);
    }
    drop(volume);
    if !plan.is_empty() && std::env::var("OAR12_PLANT").is_ok_and(|plant| plant == "touch") {
        world.medium.borrow_mut()[10 * 4096 + 100] ^= 0xFF;
    }
    let unchanged = *world.medium.borrow() == before;
    End {
        outcome,
        cause: report.cause,
        counts: (report.installed, report.omitted, report.slot_superseded),
        unread: (report.unread_units, report.suffix_missed),
        disputed: (report.disputed_units, report.disputed_blocks),
        damage: (
            report.failed_units,
            report.suffix_damage,
            report.suffix_dropped,
        ),
        cold_root: report.cold_root,
        droppable,
        verdict,
        lost,
        writes,
        reads,
        planted,
        refused_plants,
        unchanged,
    }
}

fn same_end(a: &End, b: &End) -> bool {
    (
        a.outcome,
        a.cause,
        a.counts,
        &a.lost,
        a.verdict,
        a.unchanged,
    ) == (
        b.outcome,
        b.cause,
        b.counts,
        &b.lost,
        b.verdict,
        b.unchanged,
    )
}

fn sweep(kind: Omitted, name: &str) {
    let started = std::time::Instant::now();
    if std::env::var("OAR12_PLANT").is_ok_and(|plant| plant == "keep-disputed") {
        crate::storage::recovery::checkpoint::KEEP_DISPUTED.with(|plant| plant.set(true));
    }
    let mut world = world(kind);
    let reading = world.readings[1];
    let clean = load(&mut world, reading, &[]);
    println!("OAR12 U {name} clean {clean:?}");
    assert!(
        clean.outcome == MetadataOutcome::Open && clean.lost.is_empty() && clean.unchanged,
        "premise: the clean third load opens and serves: {clean:?}"
    );
    let n = clean.reads.len();
    let mut plans: Vec<Vec<(usize, Kind)>> = Vec::new();
    for at in 0..n + 3 {
        for kind in KINDS {
            plans.push(vec![(at, kind)]);
        }
    }
    for first in 0..n + 3 {
        for second in first + 1..n + 4 {
            for kind in LYING {
                plans.push(vec![(first, kind), (second, kind)]);
            }
        }
    }
    let mut rows = BTreeMap::<String, u64>::new();
    let (mut breaks, mut loads) = (Vec::new(), 1u64);
    for plan in &plans {
        let end = load(&mut world, reading, plan);
        let after = load(&mut world, reading, &[]);
        loads += 2;
        let open = end.outcome == MetadataOutcome::Open;
        let agree = end.planted.len() == 2 && end.planted[0] == end.planted[1];
        let set = match (end.planted.len(), agree) {
            (0, _) => "unmet",
            (1, _) if plan.len() == 1 => "one",
            (1, _) => "one-of-two",
            (_, true) => "two-agree",
            (_, false) => "two",
        };
        let kinds: Vec<Kind> = end.planted.iter().map(|planted| planted.2).collect();
        let short = open && (end.counts != clean.counts || !end.lost.is_empty());
        let blocks: Vec<u32> = end.planted.iter().map(|planted| planted.0).collect();
        let named = if agree {
            format!(" block {}", blocks[0])
        } else {
            String::new()
        };
        let row = format!(
            "{set} {kinds:?}{named} -> {:?} cause {:?} verdict {:?} droppable {} cold_root {} short {short}",
            end.outcome, end.cause, end.verdict, end.droppable, end.cold_root
        );
        *rows.entry(row).or_default() += 1;
        let mut broken = Vec::new();
        let drops = end.verdict == Verdict::Drop && clean.verdict != Verdict::Drop;
        if !open && (drops || end.droppable && !clean.droppable) && !agree {
            broken.push("1 a drop");
        }
        if short && !agree {
            broken.push("2 another open");
        }
        if end.writes != 0 || !end.unchanged {
            broken.push("3 a write");
        }
        if !same_end(&after, &clean) {
            broken.push("4 a trace");
        }
        if !broken.is_empty() {
            breaks.push(format!(
                "{broken:?} plan {plan:?} end {end:?} after {after:?}"
            ));
        }
    }
    for (row, count) in &rows {
        println!("OAR12 U {name} row {count} {row}");
    }
    for broken in &breaks {
        println!("OAR12 U {name} BREAK {broken}");
    }
    println!(
        "OAR12 U {name} done plans {} loads {loads} reads {n} breaks {} seconds {:.1}",
        plans.len(),
        breaks.len(),
        started.elapsed().as_secs_f64()
    );
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    let strict = std::env::var("OAR12_STRICT").is_ok_and(|strict| strict == "1");
    assert!(
        breaks.is_empty() || !strict,
        "{name}: {} breaks",
        breaks.len()
    );
}

#[test]
fn oar12_u_a_row_of_an_absent_pair() {
    sweep(Omitted::AbsentRow, "absent-row");
}

#[test]
fn oar12_u_an_insert_of_an_absent_pair() {
    sweep(Omitted::AbsentInsert, "absent-insert");
}

#[test]
fn oar12_u_a_row_of_an_expired_pair() {
    sweep(Omitted::Expired, "expired");
}

#[test]
fn oar12_u_a_fill_over_the_omitted_units_under_a_wider_reading() {
    sweep(Omitted::Widened { over: true }, "widened-over");
}
