use std::sync::atomic::Ordering;

use super::{
    Lands, content, fill_then_publish, gets_over, policy, shard_record, staged_over,
    staged_over_on, warm_volume_certified,
};
use crate::failover::records::{ShardRecord, Suffix};
use crate::host::fallback::reach_tests::Host;
use crate::host::fallback::tests::accounting;
use crate::host::fallback::{Fallback, fall_back};
use crate::host::incarnation::Fell;
use crate::host::link::Link;
use crate::host::recover_tests::{Identity, own_holds};
use crate::host::serve::loop_tests::staged_unsettled_as;
use crate::host::{Exit, HostGate};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::IO_UNIT;
use crate::storage::device::sim::Media;
use crate::storage::owner_fixture::residents;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::client;
use crate::storage::warm_sim::{
    block_unit, object_key, past_limits, region, removal_of, row_unit, shard_store_with, storage,
    suffix_block, tenure_replacing,
};

const CAPTURED: u8 = 44;

fn refused_volume() -> (Shared, Media, Vec<u32>, Vec<u32>) {
    let capturing = crate::storage::session_at(3, 0);
    let before = capturing.get();
    let replacement = Some((2, content(2, 0xee)));
    let (a, replace) = tenure_replacing(capturing, CAPTURED, |n| content(n, n), replacement);
    let replace = replace.expect("the replacement's record");
    assert_eq!(a.named.units, 3, "the slot holds two data units");
    let entry = |n: u8| {
        let held = a.entries.iter().find(|entry| entry.key == object_key(n));
        held.expect("the checkpoint holds the object")
    };
    let records = [
        removal_of(entry(1)),
        removal_of(entry(3)),
        past_limits(replace, &a.entries, false),
    ];
    let lap = region();
    let end = lap + records.len() as u64;
    let recorded = [Suffix {
        session: before,
        start: lap,
        certified: end,
        end,
    }];
    let store = shard_store_with(a.named, false, 4, (lap, &recorded));
    let blocks: Vec<u32> = (lap..end).map(block_unit).collect();
    for ((lsn, record), unit) in (lap..).zip(records).zip(&blocks) {
        let block = suffix_block(before, lsn, &[record]);
        let at = *unit as usize * IO_UNIT;
        a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&block);
    }
    let first = row_unit(a.named, 0) - 1;
    let slot = (first..first + a.named.units).collect();
    (store, a.media, slot, blocks)
}

fn unit_bytes(media: &Media, unit: u32) -> Vec<u8> {
    let at = unit as usize * IO_UNIT;
    media.borrow()[at..at + IO_UNIT].to_vec()
}

#[test]
fn a_third_incarnation_loads_warm_exactly_the_cold_tenures_publication_beside_units_of_the_dropped_checkpoint()
 {
    let gate = HostGate::qualified();
    let (store, media, slot, blocks) = refused_volume();
    let registry = own_holds();
    let before = shard_record(&store);
    let dropped = before.checkpoint.expect("the record names a checkpoint");
    let old: Vec<(u32, Vec<u8>)> = (slot.iter().chain(&blocks))
        .map(|&unit| (unit, unit_bytes(&media, unit)))
        .collect();
    let volume = storage(1);
    let fallen = Host::over((&store, &registry, &media), &volume).run(|brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the load reached Live");
        };
        fall_back(&gate, unbrought, &mut client(&store), given)
    });
    assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
    let cleared = shard_record(&store);
    assert_eq!(
        (cleared.checkpoint, cleared.cut, cleared.ancestry),
        (None, 0, accounting("LoadRefusal::StaleWrite cause=Saved"))
    );

    // The dropped checkpoint holds object 9 with the body `content(9, 9)`, so the cold tenure publishes another.
    let nine = content(9, 0x99);
    assert_ne!(nine, content(9, 9), "the cold tenure's body is its own");
    let filled = staged_over((store.clone(), media.clone()), |mut stage| {
        let owner = stage.owner.as_ref().expect("the cold tenure's owner");
        assert_eq!(owner.recovery_report().warm.installed, 0);
        assert_eq!(residents(stage.storage), 0, "the cold tenure opens empty");
        fill_then_publish(&mut stage, (9, &nine, false), policy(), Lands::ColdCut)
    });
    assert_eq!(filled.fill, Some(Ok(())));
    let published: ShardRecord = shard_record(&store);
    let named = published.checkpoint.expect("the cold tenure's checkpoint");
    assert_eq!(published.generation, before.generation);
    assert_ne!(named.session, dropped.session);
    let kept = |units: &[u32]| -> Vec<u32> {
        let same = |unit: &&u32| {
            let held = old.iter().find(|(at, _)| at == *unit);
            let held = &held.expect("a sampled unit").1;
            *held == unit_bytes(&media, **unit) && held.iter().any(|&byte| byte != 0)
        };
        units.iter().filter(same).copied().collect()
    };
    let (slot_kept, blocks_kept) = (kept(&slot), kept(&blocks));
    assert!(
        !slot_kept.is_empty() && !blocks_kept.is_empty(),
        "units of the dropped checkpoint on the device: slot {slot_kept:?}, blocks {blocks_kept:?}"
    );

    let keys = [9, 1, 2, 3, 4, CAPTURED];
    let third = (filled.volume, filled.registry);
    let (installed, resident, served) = staged_over_on(
        third.0,
        third.1,
        || storage(1),
        |mut stage| {
            let owner = stage.owner.as_ref().expect("the third incarnation's owner");
            let installed = owner.recovery_report().warm.installed;
            let resident = residents(stage.storage);
            let mut gets: Vec<(u8, RequestId, Vec<u8>)> = Vec::new();
            let mut done = Vec::new();
            let served = stage.serve(
                |rounds, _, stop| {
                    let active = rounds.client.borrow().state() == SessionState::Active;
                    if active && gets.len() == done.len() && done.len() < keys.len() {
                        let n = keys[done.len()];
                        gets.push((n, rounds.get(n), Vec::new()));
                    }
                    if let Some((n, id, bytes)) = gets.get_mut(done.len())
                        && let Some(outcome) = rounds.fetched(*id, bytes)
                    {
                        done.push((*n, outcome, std::mem::take(bytes)));
                    }
                    if done.len() == keys.len() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |_, _| {},
            );
            assert_eq!(served.exit, Exit::Stopped);
            (installed, resident, done)
        },
    );
    assert_eq!((installed, resident), (1, 1), "one entry restored");
    let expected: Vec<(u8, Fetched, Vec<u8>)> = keys
        .into_iter()
        .map(|n| match n {
            9 => (n, Fetched::Complete, nine.clone()),
            _ => (n, Fetched::Missing, Vec::new()),
        })
        .collect();
    assert_eq!(served, expected);
    let after = shard_record(&store);
    assert_eq!(
        after.checkpoint.map(|named| named.session),
        Some(named.session)
    );
}

/// What a cold open behind a committed fallback clear gives up: the entries of the refused checkpoint, and those that
/// only the journal suffixes of its replay ancestry would recover. Object 1 is an entry of the checkpoint that the
/// serving tenure loads. The entry of the test's fill of object 9 lands in that tenure's suffix, and the tenure
/// publishes nothing, so no checkpoint holds it. A warm restart hits both. One byte of the checkpoint's data unit
/// then changes on the media. The next load is refused, and its settlement clears the record's checkpoint, cut and
/// ancestry. The byte is set back, and the media then holds the bytes that the serving tenure left; the record holds the
/// clear, and counts one attempt more. The restart behind it installs nothing and misses both.
#[test]
fn a_cold_open_behind_the_clear_misses_an_entry_of_the_checkpoint_and_one_that_its_suffixes_alone_held()
 {
    let nine = content(9, 0x99);
    let volume = warm_volume_certified(1);
    let loaded = shard_record(&volume.0).checkpoint;
    let filled = staged_over(volume, |mut stage| {
        let object = (9, nine.as_slice(), false);
        fill_then_publish(&mut stage, object, policy(), Lands::SuffixOverLoaded)
    });
    assert_eq!(
        (filled.fill, filled.published),
        (Some(Ok(())), 0),
        "the fill lands in the suffix, and the tenure publishes no checkpoint"
    );
    let (store, media) = filled.volume;
    let whole = media.borrow().clone();
    let restarted = || {
        let volume = (store.clone(), media.clone());
        let registry = filled.registry.clone();
        staged_over_on(
            volume,
            registry,
            || storage(1),
            |mut stage| {
                let owner = stage.owner.as_ref().expect("the restart's owner");
                let installed = owner.recovery_report().warm.installed;
                (installed, gets_over(&mut stage, &[1, 9], || ()).0)
            },
        )
    };
    let hits = vec![
        (1, Fetched::Complete, content(1, 1)),
        (9, Fetched::Complete, nine),
    ];
    assert_eq!(
        restarted(),
        (5, hits),
        "the warm restart ahead of the clear"
    );
    let before = shard_record(&store);
    let named = before.checkpoint.expect("the record names a checkpoint");
    assert_eq!(
        (
            before.checkpoint,
            named.units,
            before.ancestry.as_slice().len()
        ),
        (loaded, 2, 2),
        "the record names the loaded checkpoint, of a header and one data unit, and two suffixes"
    );

    let flip = || media.borrow_mut()[row_unit(named, 0) as usize * IO_UNIT + IO_UNIT / 2] ^= 0xff;
    flip();
    let link = Link::default();
    let over = ((store.clone(), media.clone()), filled.registry.clone());
    let settled = staged_unsettled_as(Identity::owner(), over, &link, |staged| {
        let settled = staged.err()?.settled(&link, &store);
        Some((settled.cause.to_string(), settled.fallback))
    });
    let (cause, fallback) = settled.expect("the load over the changed unit ends short of Live");
    assert_eq!(cause, "LoadRefusal::StaleWrite cause=Saved");
    assert!(
        matches!(fallback, Fell::Back(Fallback::Dropped(_))),
        "{fallback:?}"
    );
    let cleared = shard_record(&store);
    assert_eq!(
        (cleared.checkpoint, cleared.cut, cleared.ancestry),
        (None, 0, accounting("LoadRefusal::StaleWrite cause=Saved"))
    );
    assert_eq!(cleared.attempts, before.attempts + 1);
    flip();
    assert!(
        *media.borrow() == whole,
        "the refused start and its settlement left the media as it was"
    );
    let misses = [1, 9].map(|n| (n, Fetched::Missing, Vec::new())).to_vec();
    assert_eq!(restarted(), (0, misses), "the cold open behind the clear");
}

/// The write that names a shard's next checkpoint ends the account of the drop ahead of it, and no report has to carry
/// it first. A load with a limit's refusal is dropped, the cold tenure publishes a checkpoint, one byte of which then
/// changes, and the load of that checkpoint is dropped for damage. The two loads differ in refusal and in cause. No
/// report is sealed anywhere. The record holds the account of the second load alone, and the next cold open reports it.
#[test]
fn a_second_drop_behind_the_cold_tenure_s_checkpoint_is_reported_in_the_place_of_the_first() {
    use crate::failover::report::RecoveryStatus;
    use crate::host::fallback::handover_tests::live_entry;
    use crate::storage::{LoadCause, LoadRefusal};
    let gate = HostGate::qualified();
    let (make, limited) = crate::host::fallback::tests::LIMIT_ROWS[1];
    let (store, media) = make();
    let drops = |registry: &crate::storage::gate_fixture::Control, reason: &str| {
        let volume = storage(1);
        let fallen = Host::over((&store, registry, &media), &volume).run(|brought, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("{reason}: the load reached Live");
            };
            let refused = crate::host::fallback::tests::owner(unbrought);
            assert_eq!(refused.open_reason().to_string(), reason);
            fall_back(&gate, unbrought, &mut client(&store), given)
        });
        assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
        let cleared = shard_record(&store);
        assert_eq!(
            (cleared.checkpoint, cleared.ancestry),
            (None, accounting(reason))
        );
    };
    assert_eq!(limited, "LoadRefusal::Unrestorable cause=Limit");
    drops(&own_holds(), limited);
    let nine = content(9, 0x99);
    let filled = staged_over((store.clone(), media.clone()), |mut stage| {
        fill_then_publish(&mut stage, (9, &nine, false), policy(), Lands::ColdCut)
    });
    let published = shard_record(&store);
    let named = published.checkpoint.expect("the cold tenure's checkpoint");
    assert_eq!(published.ancestry.account(), None);
    media.borrow_mut()[row_unit(named, 0) as usize * IO_UNIT + IO_UNIT / 2] ^= 0xff;
    drops(&filled.registry, "LoadRefusal::StaleWrite cause=Saved");
    let world = (&store, &filled.registry, &media);
    let (entry, installed) = live_entry(world, RecoveryStatus::NO_ATTEMPT);
    assert_eq!(installed, 0, "premise: the next start opens cold");
    assert_eq!(
        (entry.load_refusal, entry.load_cause),
        (Some(LoadRefusal::StaleWrite), Some(LoadCause::Saved))
    );
}
