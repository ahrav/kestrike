//! The fixture writes the warm pool with a 40-unit metadata prefix. Each case restarts it with a 48-unit prefix and
//! records the bring-up and fallback outcomes, whether the shard record still names its checkpoint, and the outcome
//! of a restart under the fixture plan.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;
use crate::host::serve::tests::{SuffixEncoder, warm_volume_from};
use crate::storage::device::BlockWrite;
use crate::storage::volume_fixture::OneBlock;
use crate::storage::warm_sim::{PREFIX, sealed_suffix_block, storage_changed};
use crate::storage::{IO_UNIT, StorageConfig, work_bound};

const PAYLOAD: u64 = 65;
const SLOTS: usize = 64;
const MOVED: u64 = 48;

const WHOLE: &str = "Live installed 4 residents 4";
const EMPTY: &str = "Live installed 0 residents 0";

#[derive(Debug, Clone, Copy)]
enum Plan {
    Moved,
    /// `Relaid(n)` uses the moved plan and sets the volume record's metadata prefix to `n` units.
    Relaid(u64),
    /// `Cold(n)` applies `Relaid(n)`'s layout changes and clears the shard record's checkpoint so bring-up starts cold.
    Cold(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ended {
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
        cause: Option<LoadCause>,
        fallen: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Met {
    ended: Ended,
    named: bool,
    first_plan: String,
    restored: Option<String>,
}

fn text_of(payload: Box<dyn std::any::Any + Send>) -> String {
    let text = (payload.downcast_ref::<String>().map(String::as_str))
        .or_else(|| payload.downcast_ref::<&str>().copied());
    text.unwrap_or("a panic with no text").to_owned()
}

fn moved(config: &mut StorageConfig) {
    let total = usize::try_from(PAYLOAD + MOVED).expect("the plan's units");
    config.volume.raw_bytes = total.checked_mul(IO_UNIT).expect("the plan's bytes");
    config.volume.metadata_units = MOVED;
    config.volume.slot_count = SLOTS;
    config.volume.alloc_search_words = work_bound(PAYLOAD, SLOTS, 1);
}

fn built() -> Result<Storage<TestPlatform>, String> {
    catch_unwind(AssertUnwindSafe(|| storage_changed(moved))).map_err(text_of)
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

fn meets_on(plan: Plan, area: BlockWrite) -> Met {
    let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
    let (store, media) = match area {
        BlockWrite::Atomic => warm_volume(),
        BlockWrite::Sealed => {
            let sealed = warm_volume_from(1, &[sealed_suffix_block as SuffixEncoder]);
            (sealed.0, sealed.1)
        }
    };
    if let Plan::Relaid(units) | Plan::Cold(units) = plan {
        relaid(&store, units);
    }
    if let Plan::Cold(_) = plan {
        rewrite(&store, |record| ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..record
        });
    }
    let registry = own_holds();
    let world = (&store, &registry, &media);
    let ended = match built() {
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
                    let (custody, outcome, cause) = match &unbrought.custody {
                        Custody::Owner(owner) => (
                            "owner",
                            Some(owner.volume_metadata_outcome()),
                            owner.recovery_report().warm.cause,
                        ),
                        Custody::Driver { .. } => ("driver", None, None),
                        Custody::Volume { .. } => ("volume", None, None),
                    };
                    let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                        crate::failover::report::RecoveryStatus::NO_ATTEMPT
                    });
                    Ended::Short {
                        exit,
                        custody,
                        outcome,
                        cause,
                        fallen: fallen_word(&fallen),
                    }
                }
            })
        }
    };
    let named = shard_now(&store).checkpoint.is_some();
    let first_plan = first_plan_again(world);
    let restored = matches!(plan, Plan::Relaid(_) | Plan::Cold(_)).then(|| {
        relaid(&store, PREFIX);
        first_plan_again(world)
    });
    Met {
        ended,
        named,
        first_plan,
        restored,
    }
}

#[test]
fn a_start_under_a_moved_metadata_prefix_is_refused_and_the_fixture_plan_then_opens_the_pool_whole()
{
    for area in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let alone = meets_on(Plan::Moved, area);
        let attach = "Fault(\"volume attach: NamedSlot { units: 40, metadata_units: 48 }\")";
        let refused = Ended::Short {
            exit: attach.to_owned(),
            custody: "driver",
            outcome: None,
            cause: None,
            fallen: "Kept".to_owned(),
        };
        assert_eq!(
            (alone.ended, alone.named, alone.first_plan.as_str()),
            (refused, true, WHOLE),
            "{area:?}: the plan alone moved"
        );

        let both = meets_on(Plan::Relaid(MOVED), area);
        let Ended::Short {
            custody,
            outcome,
            cause,
            fallen,
            ..
        } = &both.ended
        else {
            panic!("{area:?}: {both:?}");
        };
        let stale = Some(MetadataOutcome::Unloadable(LoadRefusal::StaleWrite));
        assert_eq!(
            (*custody, *outcome, *cause, fallen.as_str()),
            ("owner", stale, Some(LoadCause::Saved), "Held(Root)"),
            "{area:?}: the plan and the volume record moved"
        );
        assert_eq!(
            (both.named, both.restored.as_deref()),
            (true, Some(WHOLE)),
            "{area:?}: the record put back"
        );

        for (name, units) in [
            (
                "a cold bring-up, the plan and the volume record moved",
                MOVED,
            ),
            ("a cold bring-up, the plan alone moved", PREFIX),
        ] {
            let met = meets_on(Plan::Cold(units), area);
            let Ended::Short {
                custody,
                outcome,
                fallen,
                ..
            } = &met.ended
            else {
                panic!("{area:?}: {name}: {met:?}");
            };
            assert_eq!(
                (*custody, *outcome, fallen.as_str()),
                ("owner", Some(MetadataOutcome::FormatMismatch), "Kept"),
                "{area:?}: {name}"
            );
            assert_eq!(
                (met.first_plan.as_str(), met.restored.as_deref()),
                (EMPTY, Some(EMPTY)),
                "{area:?}: {name}: the fixture plan again"
            );
        }
    }
}
