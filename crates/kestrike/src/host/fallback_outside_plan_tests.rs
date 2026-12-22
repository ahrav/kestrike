//! Each row changes one storage-plan member for a warm pool written under the fixture plan. It records the bring-up and fallback outcomes, the resulting shard record, and whether the fixture plan can still open the pool warm.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;
use crate::host::serve::tests::{SuffixEncoder, warm_volume_from};
use crate::storage::device::BlockWrite;
use crate::storage::volume_fixture::OneBlock;
use crate::storage::warm_sim::{PREFIX, sealed_suffix_block, storage_changed, storage_of};
use crate::storage::{IO_UNIT, StorageConfig, work_bound};

const ROW_VARIABLE: &str = "OUTSIDE_PLAN_ROW";
const AREA_VARIABLE: &str = "OUTSIDE_PLAN_AREA";

/// `PAYLOAD` and `SLOTS` are the payload units and the object slots of the fixture plan.
const PAYLOAD: u64 = 65;
const SLOTS: usize = 64;

/// `ENTRIES` counts the objects in the fixture's named checkpoint.
const ENTRIES: u64 = 4;

type Change = fn(&mut StorageConfig);

#[derive(Debug, Clone, Copy)]
enum Plan {
    Changed(Change),
    /// The fixture plan with this many object slots and these key limits on its two index shards.
    Sized(usize, [usize; 2]),
    /// The change, with the volume record's layout moved to a prefix of this many units.
    Relaid(Change, u64),
    /// `Cold` applies the same changes as `Relaid` and clears the shard record's checkpoint so bring-up starts cold.
    Cold(Change, u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ended {
    /// The builder refused the changed plan; the text is its refusal.
    Unbuilt(String),
    Live {
        installed: u64,
        omitted: u64,
        residents: usize,
    },
    Short {
        exit: String,
        custody: &'static str,
        outcome: Option<MetadataOutcome>,
        reason: String,
        cause: Option<LoadCause>,
        fallen: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Met {
    ended: Ended,
    /// `named` is true when the shard record names a checkpoint after the changed plan's bring-up and fallback.
    named: bool,
    /// `attempts` is the increase in the record's attempt count across the changed plan's restart.
    attempts: u32,
    /// `first_plan` describes the following restart under the fixture plan.
    first_plan: String,
    /// `restored` records the next fixture-plan restart result after `relaid` restores the volume record's prefix to `PREFIX`.
    restored: Option<String>,
}

fn text_of(payload: Box<dyn std::any::Any + Send>) -> String {
    let text = (payload.downcast_ref::<String>().map(String::as_str))
        .or_else(|| payload.downcast_ref::<&str>().copied());
    text.unwrap_or("a panic with no text").to_owned()
}

fn built(plan: Plan) -> Result<Storage<TestPlatform>, String> {
    let made = catch_unwind(AssertUnwindSafe(|| match plan {
        Plan::Changed(change) | Plan::Relaid(change, _) | Plan::Cold(change, _) => {
            storage_changed(change)
        }
        Plan::Sized(slots, shards) => storage_of(slots, shards),
    }));
    made.map_err(text_of)
}

fn short(text: String) -> String {
    text.chars().take(160).collect()
}

fn fallen_word(fallen: &Fallback) -> String {
    match fallen {
        Fallback::Dropped(_) => "Dropped".to_owned(),
        other => format!("{other:?}"),
    }
}

fn first_plan_again(world: (&Shared, &Control, &Media)) -> String {
    let first = storage(1);
    Host::over(world, &first).run(|brought, _, _, _| match brought {
        Ok(owner) => {
            let warm = owner.recovery_report().warm;
            let residents = crate::storage::owner_fixture::residents(&first);
            format!("Live installed {} residents {residents}", warm.installed)
        }
        Err(unbrought) => match &unbrought.custody {
            Custody::Owner(owner) => {
                format!("{:?} {:?}", unbrought.exit, owner.volume_metadata_outcome())
            }
            _ => short(format!("{:?}", unbrought.exit)),
        },
    })
}

/// `relaid` writes the volume record with its layout's prefix at `units`.
fn relaid(store: &Shared, units: u64) {
    use crate::failover::records::{Layout, Record, VolumeRecord};
    use crate::storage::store::{Outcome, Write};
    let key = Key::Volume(crate::failover::restart::tests::volume_id());
    let item = (store.0.borrow().current(&key).cloned()).expect("the volume record");
    let read = VolumeRecord::decode(&item.value).expect("a volume record");
    let layout = Layout {
        units,
        ..crate::storage::warm_sim::layout()
    };
    let write = Write::Exact {
        expect: item.version,
        value: VolumeRecord { layout, ..read }.encode(),
    };
    let mut raw = store.clone();
    let written = crate::storage::store::Store::write(&mut raw, &key, &write);
    assert!(
        matches!(written, Outcome::Committed(_)),
        "the volume record's write"
    );
}

fn meets(plan: Plan) -> Met {
    meets_on(plan, BlockWrite::Atomic)
}

fn meets_on(plan: Plan, area: BlockWrite) -> Met {
    let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
    let (store, media) = match area {
        BlockWrite::Atomic => warm_volume(),
        BlockWrite::Sealed => {
            let sealed = warm_volume_from(1, &[sealed_suffix_block as SuffixEncoder]);
            (sealed.0, sealed.1)
        }
    };
    if let Plan::Relaid(_, units) | Plan::Cold(_, units) = plan {
        relaid(&store, units);
    }
    if let Plan::Cold(..) = plan {
        rewrite(&store, |record| ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..record
        });
    }
    let registry = own_holds();
    let before = shard_now(&store);
    let world = (&store, &registry, &media);
    let ended = match built(plan) {
        Err(refusal) => Ended::Unbuilt(short(refusal)),
        Ok(changed) => {
            let gate = HostGate::qualified();
            Host::over(world, &changed).run(|brought, _, _, given| match brought {
                Ok(owner) => {
                    let warm = owner.recovery_report().warm;
                    Ended::Live {
                        installed: warm.installed,
                        omitted: warm.omitted,
                        residents: crate::storage::owner_fixture::residents(&changed),
                    }
                }
                Err(unbrought) => {
                    let exit = short(format!("{:?}", unbrought.exit));
                    let (custody, outcome, reason, cause) = match &unbrought.custody {
                        Custody::Owner(owner) => (
                            "owner",
                            Some(owner.volume_metadata_outcome()),
                            owner.open_reason().to_string(),
                            owner.recovery_report().warm.cause,
                        ),
                        Custody::Driver { .. } => ("driver", None, String::new(), None),
                        Custody::Volume { .. } => ("volume", None, String::new(), None),
                    };
                    let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                        crate::failover::report::RecoveryStatus::NO_ATTEMPT
                    });
                    Ended::Short {
                        exit,
                        custody,
                        outcome,
                        reason,
                        cause,
                        fallen: fallen_word(&fallen),
                    }
                }
            })
        }
    };
    let after = shard_now(&store);
    let first_plan = first_plan_again(world);
    let restored = matches!(plan, Plan::Relaid(..) | Plan::Cold(..)).then(|| {
        relaid(&store, PREFIX);
        first_plan_again(world)
    });
    Met {
        ended,
        named: after.checkpoint.is_some(),
        attempts: after.attempts.saturating_sub(before.attempts),
        first_plan,
        restored,
    }
}

fn units(config: &mut StorageConfig, payload: u64, prefix: u64, slots: usize) {
    let total = usize::try_from(payload.saturating_add(prefix)).expect("the plan's units");
    config.volume.raw_bytes = total.checked_mul(IO_UNIT).expect("the plan's bytes");
    config.volume.metadata_units = prefix;
    config.volume.slot_count = slots;
    config.volume.alloc_search_words = work_bound(payload, slots, 1);
}

const ROWS: &[(&str, Plan)] = &[
    ("the fixture plan", Plan::Changed(|_| {})),
    (
        "slots 64 to 128",
        Plan::Changed(|config| units(config, PAYLOAD, PREFIX, 128)),
    ),
    (
        "slots 64 to 32, index shards 16 and 16",
        Plan::Sized(32, [16, 16]),
    ),
    (
        "slots 64 to 5, index shards 2 and 3",
        Plan::Sized(5, [2, 3]),
    ),
    (
        "payload 65 to 129 units",
        Plan::Changed(|config| units(config, 129, PREFIX, SLOTS)),
    ),
    (
        "payload 65 to 33 units",
        Plan::Changed(|config| units(config, 33, PREFIX, SLOTS)),
    ),
    (
        "payload 65 to 9 units",
        Plan::Changed(|config| units(config, 9, PREFIX, SLOTS)),
    ),
    (
        "prefix 40 to 48 units",
        Plan::Changed(|config| units(config, PAYLOAD, 48, SLOTS)),
    ),
    (
        "prefix 40 to 32 units",
        Plan::Changed(|config| units(config, PAYLOAD, 32, SLOTS)),
    ),
    (
        "payload 65 to 3 units",
        Plan::Changed(|config| units(config, 3, PREFIX, SLOTS)),
    ),
    (
        "prefix 40 to 48 units, in the plan and in the volume record",
        Plan::Relaid(|config| units(config, PAYLOAD, 48, SLOTS), 48),
    ),
    (
        "prefix 40 to 32 units, in the plan and in the volume record",
        Plan::Relaid(|config| units(config, PAYLOAD, 32, SLOTS), 32),
    ),
    (
        "reserve 1 to 62 units",
        Plan::Changed(|config| config.volume.reserve_units = 62),
    ),
    (
        "a cold bring-up under the fixture plan",
        Plan::Cold(|_| {}, PREFIX),
    ),
    (
        "a cold bring-up, prefix 40 to 48 units in the plan and in the volume record",
        Plan::Cold(|config| units(config, PAYLOAD, 48, SLOTS), 48),
    ),
    (
        "a cold bring-up, prefix 40 to 48 units in the plan alone",
        Plan::Cold(|config| units(config, PAYLOAD, 48, SLOTS), PREFIX),
    ),
    (
        "a cold bring-up, payload 65 to 33 units",
        Plan::Cold(|config| units(config, 33, PREFIX, SLOTS), PREFIX),
    ),
    (
        "reserve 1 to 60 units",
        Plan::Changed(|config| config.volume.reserve_units = 60),
    ),
    (
        "reserve 1 to 8 units",
        Plan::Changed(|config| config.volume.reserve_units = 8),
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
        "metadata cap 16 to none",
        Plan::Changed(|config| config.metadata_cap = None),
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
        "clock rate error 0 to 100",
        Plan::Changed(|config| config.volume.clock.rate_error_ppb = 100),
    ),
    (
        "clock provenance 1 to 2",
        Plan::Changed(|config| config.volume.clock.provenance = 2),
    ),
    (
        "clock scale stepped",
        Plan::Changed(|config| {
            config.volume.clock.scale = crate::storage::portable::ClockScale::UtcStepped;
        }),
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
        "read ahead 0 to 1",
        Plan::Changed(|config| config.volume.read_ahead = 1),
    ),
    (
        "metadata commands 1 to 2",
        Plan::Changed(|config| config.volume.metadata_commands = 2),
    ),
    (
        "metadata retries 2 to 5",
        Plan::Changed(|config| config.volume.metadata_retries = 5),
    ),
    (
        "write join 0 to 16384",
        Plan::Changed(|config| config.volume.write_join = 16384),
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
        "reader limit 2 to 4",
        Plan::Changed(|config| config.reader_limit = 4),
    ),
    (
        "recovery jobs to 1",
        Plan::Changed(|config| {
            (config.volume.recovery.jobs, config.volume.recovery.adopt) = (1, 1);
        }),
    ),
    (
        "slots 64 to 128, index shards 64 and 64",
        Plan::Sized(128, [64, 64]),
    ),
    (
        "index shards 32 and 32 to 2 and 2",
        Plan::Sized(SLOTS, [2, 2]),
    ),
    (
        "index shards 32 and 32 to 1 and 32",
        Plan::Sized(SLOTS, [1, 32]),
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
fn outside_probe_prints_how_one_changed_member_of_a_plan_ends() {
    let Some(row) = named(ROW_VARIABLE) else {
        println!("rows {}", ROWS.len());
        return;
    };
    let row: usize = row.parse().expect("a row number");
    let (name, plan) = ROWS.get(row).expect("a row of the table");
    let area = match named(AREA_VARIABLE).as_deref() {
        None | Some("atomic") => BlockWrite::Atomic,
        Some("sealed") => BlockWrite::Sealed,
        Some(other) => panic!("{AREA_VARIABLE}: {other}"),
    };
    println!("row {row} | {name} | {:?}", meets_on(*plan, area));
}

const WHOLE: &str = "Live installed 4 residents 4";
const EMPTY: &str = "Live installed 0 residents 0";

fn row(name: &str) -> Met {
    row_on(name, BlockWrite::Atomic)
}

fn row_on(name: &str, area: BlockWrite) -> Met {
    let found = ROWS.iter().find(|(row, _)| *row == name);
    let (_, plan) = found.unwrap_or_else(|| panic!("no row {name}"));
    meets_on(*plan, area)
}

fn whole() -> Ended {
    Ended::Live {
        installed: ENTRIES,
        omitted: 0,
        residents: ENTRIES as usize,
    }
}

#[test]
fn a_plan_below_what_the_pool_holds_drops_the_checkpoint_and_the_first_plan_then_opens_empty() {
    for area in [BlockWrite::Atomic, BlockWrite::Sealed] {
        dropped_on(area);
    }
}

fn dropped_on(area: BlockWrite) {
    let rows = [
        ("slots 64 to 32, index shards 16 and 16", LoadRefusal::Slot),
        ("payload 65 to 3 units", LoadRefusal::Bounds),
        ("reserve 1 to 62 units", LoadRefusal::Units),
    ];
    for (name, refusal) in rows {
        let met = row_on(name, area);
        let Ended::Short {
            custody,
            outcome,
            cause,
            fallen,
            ..
        } = &met.ended
        else {
            panic!("{name}: {met:?}");
        };
        let refused = Some(MetadataOutcome::Unloadable(refusal));
        let read = (*custody, *outcome, *cause, fallen.as_str());
        assert_eq!(
            read,
            ("owner", refused, Some(LoadCause::Limit), "Dropped"),
            "{name}"
        );
        assert_eq!(
            (met.named, met.first_plan.as_str()),
            (false, EMPTY),
            "{name}"
        );
    }
    for name in [
        "the fixture plan",
        "slots 64 to 128",
        "payload 65 to 129 units",
    ] {
        let met = row_on(name, area);
        assert_eq!(met.ended, whole(), "{name}");
        assert_eq!(
            (met.named, met.first_plan.as_str()),
            (true, WHOLE),
            "{name}"
        );
    }
}

#[test]
fn an_index_limit_below_the_pool_holds_the_checkpoint_and_the_first_plan_opens_it_whole() {
    let met = row("index shards 32 and 32 to 1 and 32");
    let Ended::Short {
        custody,
        outcome,
        cause,
        fallen,
        ..
    } = &met.ended
    else {
        panic!("{met:?}");
    };
    let refused = Some(MetadataOutcome::Unloadable(LoadRefusal::Limits));
    let read = (*custody, *outcome, *cause, fallen.as_str());
    assert_eq!(read, ("owner", refused, None, "Held(Cause)"));
    assert_eq!((met.named, met.first_plan.as_str()), (true, WHOLE));
}

#[test]
fn a_moved_prefix_is_refused_at_the_attach_at_the_load_or_at_the_cold_root_and_the_pool_stands() {
    for area in [BlockWrite::Atomic, BlockWrite::Sealed] {
        moved_on(area);
    }
}

fn moved_on(area: BlockWrite) {
    let alone = row_on("prefix 40 to 48 units", area);
    let Ended::Short {
        exit,
        custody,
        outcome,
        fallen,
        ..
    } = &alone.ended
    else {
        panic!("{alone:?}");
    };
    let fault = "Fault(\"volume attach: NamedSlot { units: 40, metadata_units: 48 }\")";
    let read = (exit.as_str(), *custody, *outcome, fallen.as_str());
    assert_eq!(read, (fault, "driver", None, "Kept"));
    assert_eq!((alone.named, alone.first_plan.as_str()), (true, WHOLE));

    let both = row_on(
        "prefix 40 to 48 units, in the plan and in the volume record",
        area,
    );
    let Ended::Short {
        custody,
        outcome,
        cause,
        fallen,
        ..
    } = &both.ended
    else {
        panic!("{both:?}");
    };
    let refused = Some(MetadataOutcome::Unloadable(LoadRefusal::StaleWrite));
    let read = (*custody, *outcome, *cause, fallen.as_str());
    assert_eq!(
        read,
        ("owner", refused, Some(LoadCause::Saved), "Held(Root)")
    );
    assert_eq!((both.named, both.restored.as_deref()), (true, Some(WHOLE)));

    let cold = [
        "a cold bring-up, prefix 40 to 48 units in the plan and in the volume record",
        "a cold bring-up, prefix 40 to 48 units in the plan alone",
    ];
    for name in cold {
        let met = row_on(name, area);
        let Ended::Short {
            custody,
            outcome,
            fallen,
            ..
        } = &met.ended
        else {
            panic!("{name}: {met:?}");
        };
        let read = (*custody, *outcome, fallen.as_str());
        assert_eq!(
            read,
            ("owner", Some(MetadataOutcome::FormatMismatch), "Kept"),
            "{name}"
        );
    }
    let control = row_on("a cold bring-up under the fixture plan", area);
    let empty = Ended::Live {
        installed: 0,
        omitted: 0,
        residents: 0,
    };
    assert_eq!(control.ended, empty);
}

#[test]
fn a_changed_chunk_length_or_contract_reaches_live_with_every_entry_installed() {
    let rows = [
        "chunk 8192 to 4096",
        "chunk 8192 to 16384",
        "clock uncertainty doubled",
        "clock rate error 0 to 100",
        "clock provenance 1 to 2",
        "feed contract 1 to 2",
        "feed authority changed",
    ];
    for name in rows {
        let met = row(name);
        assert_eq!(met.ended, whole(), "{name}");
        assert_eq!(
            (met.named, met.first_plan.as_str()),
            (true, WHOLE),
            "{name}"
        );
    }
}
