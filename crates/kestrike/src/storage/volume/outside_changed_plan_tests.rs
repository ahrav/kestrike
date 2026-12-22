//! A second storage attempts a warm open of a 40-object pool under a changed plan. Each row records the open outcome, readback counts for the writer's keys, and fill results.

use super::*;
use crate::storage::recovery::LoadCause;
use crate::storage::{StorageConfig, work_bound};

const ROW_VARIABLE: &str = "OUTSIDE_PLAN_ROW";

/// `OBJECTS` counts the keys the writer publishes; each object takes one payload unit.
const OBJECTS: u8 = 40;

/// `PAYLOAD` and `SLOTS` are the payload units and the object slots of the fixture plan.
const PAYLOAD: u64 = 65;
const SLOTS: usize = 64;

type Change = fn(&mut StorageConfig);

#[derive(Debug, Clone, Copy)]
enum Plan {
    Changed(Change),
    /// The fixture plan with this many object slots and these key limits on its two index shards.
    Sized(usize, [usize; 2]),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Read {
    /// `unbuilt` holds the builder's refusal of the changed plan.
    unbuilt: Option<String>,
    attached: bool,
    outcome: Option<MetadataOutcome>,
    refusal: String,
    cause: Option<LoadCause>,
    installed: u64,
    omitted: u64,
    residents: usize,
    /// `whole`, `missing`, `failed` and `wrong` count the writer's keys by their first readback.
    whole: u32,
    missing: u32,
    failed: u32,
    wrong: u32,
    first_failure: String,
    /// `filled` counts the new keys published out of `offered`.
    filled: u32,
    offered: u32,
    first_refusal: String,
    /// `whole_after` counts the writer's keys that read back whole after the fills.
    whole_after: u32,
    /// `residents_after` counts resident slots after the post-fill reads.
    residents_after: usize,
    /// `free` holds the free and the placeable payload units at `Live`.
    free: (u64, u64),
}

fn content(n: u8) -> Vec<u8> {
    [&key(n)[..4], &[n; 40][..]].concat()
}

fn text_of(payload: Box<dyn std::any::Any + Send>) -> String {
    let text = (payload.downcast_ref::<String>().map(String::as_str))
        .or_else(|| payload.downcast_ref::<&str>().copied());
    text.unwrap_or("a panic with no text")
        .chars()
        .take(160)
        .collect()
}

fn built(plan: Plan) -> Result<Storage<TestPlatform>, String> {
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match plan {
        Plan::Changed(change) => storage_changed(change),
        Plan::Sized(slots, shards) => storage_of(slots, shards),
    }));
    made.map_err(text_of)
}

fn units_of_plan(config: &mut StorageConfig, payload: u64, slots: usize) {
    let total = usize::try_from(payload.saturating_add(PREFIX)).expect("the plan's units");
    config.volume.raw_bytes = total.checked_mul(IO_UNIT).expect("the plan's bytes");
    config.volume.slot_count = slots;
    config.volume.alloc_search_words = work_bound(payload, slots, 1);
}

/// The four counts are, in order: read whole, read `Missing`, ended short of `Complete`, and read other bytes.
fn reads<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    first_failure: &mut String,
) -> [u32; 4] {
    let mut reader = storage.register().expect("a reader");
    let mut counts = [0; 4];
    for n in 1..=OBJECTS {
        let at = match lookup(&mut reader, &key(n), 4) {
            Ok(lease) => {
                let delivered = read_back(&mut dev.volume, &dev.control, &lease);
                match (delivered.status, delivered.bytes == content(n)) {
                    (ReadStatus::Complete, true) => 0,
                    (ReadStatus::Complete, false) => 3,
                    (status, _) => {
                        if first_failure.is_empty() {
                            *first_failure = format!("key {n}: {status:?}");
                        }
                        2
                    }
                }
            }
            Err(LookupError::Missing) => 1,
            Err(refused) => {
                if first_failure.is_empty() {
                    *first_failure = format!("key {n}: lookup {refused:?}");
                }
                2
            }
        };
        counts[at] += 1;
    }
    counts
}

fn fill<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    n: u8,
) -> Result<(), String> {
    use crate::storage::publication_tests::DEADLINE;
    let payload = content(n);
    for shard in 0..2 {
        let mut budget = WorkBudget::new(1 << 20);
        let serviced = storage.service_fills(crate::index::ShardIndex(shard), 8, &mut budget);
        serviced.map_err(|refused| format!("{refused:?}"))?;
    }
    let mut writable =
        reserved(storage, &key(n), &payload[4..]).map_err(|refused| format!("{refused:?}"))?;
    dev.fill(&mut writable, &payload);
    let published = writable.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget());
    drop(published.map_err(|refused| format!("{refused:?}"))?);
    for shard in 0..2 {
        let mut budget = WorkBudget::new(1 << 20);
        let serviced = storage.service_fills(crate::index::ShardIndex(shard), 8, &mut budget);
        serviced.map_err(|refused| format!("{refused:?}"))?;
    }
    Ok(())
}

fn opened(plan: Plan, offered: std::ops::RangeInclusive<u8>) -> Read {
    let _restarted = crate::storage::restart_sessions();
    let a = tenure_a_with(OBJECTS, content);
    let mut read = Read::default();
    let storage = match built(plan) {
        Ok(storage) => storage,
        Err(refusal) => {
            read.unbuilt = Some(refusal);
            return read;
        }
    };
    let session = session_at(3, 4);
    let record = ShardRecord {
        shard: session.shard(),
        generation: session.generation(),
        checkpoint: Some(a.named),
        ..crate::storage::store_tests::record()
    };
    let buffers = arena_with(4, 9);
    let named = (&record, layout(), session);
    let Some(mut dev) = warm_device(&storage, &buffers, &a.media, named, None, None) else {
        return read;
    };
    read.attached = true;
    let warm = dev.volume.recovery_report().warm;
    read.outcome = Some(dev.volume.metadata_outcome());
    read.refusal = dev.volume.open_reason().to_string();
    (read.cause, read.installed, read.omitted) = (warm.cause, warm.installed, warm.omitted);
    if read.outcome != Some(MetadataOutcome::Open) {
        return read;
    }
    read.residents = crate::storage::owner_fixture::residents(&storage);
    read.free = units(&storage);
    let counts = reads(&storage, &mut dev, &mut read.first_failure);
    [read.whole, read.missing, read.failed, read.wrong] = counts;
    for n in offered {
        read.offered += 1;
        let attempt =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fill(&storage, &mut dev, n)));
        let Ok(attempt) = attempt.map_err(text_of).inspect_err(|text| {
            read.first_refusal = format!("key {n}: the fixture panicked: {text}");
        }) else {
            return read;
        };
        match attempt {
            Ok(()) => read.filled += 1,
            Err(refusal) if read.first_refusal.is_empty() => {
                read.first_refusal = format!("key {n}: {refusal}");
            }
            Err(_) => {}
        }
    }
    let mut after = String::new();
    read.whole_after = reads(&storage, &mut dev, &mut after)[0];
    read.residents_after = crate::storage::owner_fixture::residents(&storage);
    read
}

const ROWS: &[(&str, Plan)] = &[
    ("the fixture plan", Plan::Changed(|_| {})),
    (
        "slots 64 to 128",
        Plan::Changed(|config| units_of_plan(config, PAYLOAD, 128)),
    ),
    ("slots 64 to 63", Plan::Sized(63, [32, 31])),
    (
        "slots 64 to 48, index shards 24 and 24",
        Plan::Sized(48, [24, 24]),
    ),
    (
        "slots 64 to 40, index shards 20 and 20",
        Plan::Sized(40, [20, 20]),
    ),
    (
        "payload 65 to 129 units",
        Plan::Changed(|config| units_of_plan(config, 129, SLOTS)),
    ),
    (
        "payload 65 to 49 units",
        Plan::Changed(|config| units_of_plan(config, 49, SLOTS)),
    ),
    (
        "payload 65 to 41 units",
        Plan::Changed(|config| units_of_plan(config, 41, SLOTS)),
    ),
    (
        "payload 65 to 40 units",
        Plan::Changed(|config| units_of_plan(config, 40, SLOTS)),
    ),
    (
        "payload 65 to 33 units",
        Plan::Changed(|config| units_of_plan(config, 33, SLOTS)),
    ),
    (
        "reserve 1 to 25 units",
        Plan::Changed(|config| config.volume.reserve_units = 25),
    ),
    (
        "reserve 1 to 26 units",
        Plan::Changed(|config| config.volume.reserve_units = 26),
    ),
    (
        "body cap 200 to 30",
        Plan::Changed(|config| config.body_cap = 30),
    ),
    (
        "body cap 200 to 4096",
        Plan::Changed(|config| config.body_cap = 4096),
    ),
    (
        "metadata cap 16 to 2",
        Plan::Changed(|config| config.metadata_cap = Some(2)),
    ),
    (
        "chunk 8192 to 4096",
        Plan::Changed(|config| config.volume.record.chunk_len = 4096),
    ),
    (
        "chunk 8192 to 16384",
        Plan::Changed(|config| config.volume.record.chunk_len = 16384),
    ),
    (
        "clock uncertainty doubled",
        Plan::Changed(|config| config.volume.clock.max_uncertainty_ns *= 2),
    ),
    (
        "clock uncertainty halved",
        Plan::Changed(|config| config.volume.clock.max_uncertainty_ns /= 2),
    ),
    (
        "clock rate error 0 to 100",
        Plan::Changed(|config| config.volume.clock.rate_error_ppb = 100),
    ),
    (
        "clock provenance 1 to 2",
        Plan::Changed(|config| config.volume.clock.provenance = 2),
    ),
    (
        "feed contract 1 to 2",
        Plan::Changed(|config| config.volume.feed.contract = 2),
    ),
    (
        "feed authority changed",
        Plan::Changed(|config| config.volume.feed.authority = [0xFD; 16]),
    ),
    (
        "block roots 0 to 1",
        Plan::Changed(|config| config.volume.block_roots = 1),
    ),
    (
        "read ops and commands 4 to 2",
        Plan::Changed(|config| {
            (config.volume.read_ops, config.volume.read_commands) = (2, 2);
        }),
    ),
    (
        "lease limit 16 to 32",
        Plan::Changed(|config| config.lease_limit = 32),
    ),
    (
        "object rights 8 to 16",
        Plan::Changed(|config| config.object_rights = 16),
    ),
    (
        "index shards 32 and 32 to 20 and 20",
        Plan::Sized(SLOTS, [20, 20]),
    ),
    (
        "index shards 32 and 32 to 30 and 30",
        Plan::Sized(SLOTS, [30, 30]),
    ),
];

fn named(variable: &str) -> Option<String> {
    match std::env::var(variable) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => panic!("{variable}: {error}"),
    }
}

#[test]
fn outside_probe_prints_what_a_pool_reads_under_one_changed_member_of_a_plan() {
    let Some(row) = named(ROW_VARIABLE) else {
        println!("rows {}", ROWS.len());
        return;
    };
    let row: usize = row.parse().expect("a row number");
    let (name, plan) = ROWS.get(row).expect("a row of the table");
    println!("row {row} | {name} | {:?}", opened(*plan, 41..=50));
}

fn row(name: &str) -> Read {
    let found = ROWS.iter().find(|(row, _)| *row == name);
    let (_, plan) = found.unwrap_or_else(|| panic!("no row {name}"));
    #[allow(clippy::reversed_empty_ranges)]
    let none = 1..=0;
    opened(*plan, none)
}

const KEYS: u32 = OBJECTS as u32;

#[test]
fn a_pool_opened_under_another_chunk_length_installs_every_entry_and_reads_none() {
    let mismatch = "key 1: HeaderMismatch(ChunkParameters { chunk_len: 8192, chunk_count: 1 })";
    for name in ["chunk 8192 to 4096", "chunk 8192 to 16384"] {
        let read = row(name);
        assert_eq!(read.outcome, Some(MetadataOutcome::Open), "{name}");
        assert_eq!(
            (read.installed, read.omitted, read.cause),
            (40, 0, None),
            "{name}"
        );
        let counts = [read.whole, read.missing, read.failed, read.wrong];
        assert_eq!(counts, [0, 0, KEYS, 0], "{name}");
        assert_eq!(read.first_failure, mismatch, "{name}");
        assert_eq!((read.whole_after, read.residents_after), (0, 40), "{name}");
    }
    let control = row("the fixture plan");
    let counts = [
        control.whole,
        control.missing,
        control.failed,
        control.wrong,
    ];
    assert_eq!(counts, [KEYS, 0, 0, 0]);
    assert_eq!((control.whole_after, control.residents_after), (KEYS, 40));
}

#[test]
fn a_plan_one_step_below_the_pool_is_refused_for_a_limit_and_a_plan_at_it_opens_whole() {
    let refused = [
        ("slots 64 to 48, index shards 24 and 24", LoadRefusal::Slot),
        ("slots 64 to 40, index shards 20 and 20", LoadRefusal::Slot),
        ("payload 65 to 40 units", LoadRefusal::Units),
        ("payload 65 to 33 units", LoadRefusal::Bounds),
        ("reserve 1 to 26 units", LoadRefusal::Units),
    ];
    for (name, refusal) in refused {
        let read = row(name);
        let outcome = Some(MetadataOutcome::Unloadable(refusal));
        let ended = (read.outcome, read.cause, read.installed);
        assert_eq!(ended, (outcome, Some(LoadCause::Limit), 0), "{name}");
    }
    let opens = [
        ("slots 64 to 63", (25, 25)),
        ("slots 64 to 128", (25, 25)),
        ("payload 65 to 41 units", (1, 1)),
        ("payload 65 to 129 units", (89, 89)),
        ("reserve 1 to 25 units", (25, 25)),
    ];
    for (name, free) in opens {
        let read = row(name);
        assert_eq!(read.outcome, Some(MetadataOutcome::Open), "{name}");
        assert_eq!(
            (read.installed, read.whole, read.free),
            (40, KEYS, free),
            "{name}"
        );
    }
}
