use std::sync::atomic::Ordering;

use super::{Lands, content, fill_then_publish, policy, shard_record, staged_over, staged_over_on};
use crate::failover::records::{Ancestry, ShardRecord, Suffix};
use crate::host::fallback::reach_tests::Host;
use crate::host::fallback::{Fallback, fall_back};
use crate::host::recover_tests::own_holds;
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
        fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        })
    });
    assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
    let cleared = shard_record(&store);
    assert_eq!(
        (cleared.checkpoint, cleared.cut, cleared.ancestry),
        (None, 0, Ancestry::default())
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
        !slot_kept.is_empty() && blocks_kept.is_empty(),
        "the dropped checkpoint's slot units stand on the device and the cold tenure's RESET cleared its \
         suffix blocks: slot {slot_kept:?}, blocks {blocks_kept:?}"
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
