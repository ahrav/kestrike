//! The tests check that each storage preserves bytes outside its assigned range on the shared simulated medium.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use super::sim_tests::{
    SECOND, SUFFIX_LIMITS, checkpointed, fill, layout, named, predecessor_session, restarted_over,
    shard_store_with, storage, wall,
};
use super::tests::tick;
use crate::failover::records::{ACTIVATION_UNIT, FIRST_SLOT_UNIT, ROOT_UNITS, Suffix};
use crate::host::ranges::tests::{kept_name, owned, placed};
use crate::storage::device::Operation;
use crate::storage::device::sim::{
    Captured, Media, SimControl, SimDisk, Unwind, media, sim_attached_on,
};
use crate::storage::ledger::EngineBudget;
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::publication_tests::payload;
use crate::storage::publish_tests::key;
use crate::storage::readiness::State;
use crate::storage::record::Crc32c;
use crate::storage::seeded::SplitMix64;
use crate::storage::store_tests::shard;
use crate::storage::volume_fixture::{
    BUFFER, DEPTH, MEDIA, TICK, TestVolume, arena_with, config_for, facts_for, fixture_format,
    read_back,
};
use crate::storage::{IO_UNIT, MetadataOutcome, ReadStatus, ServingAuthority, Volume};

const RANGES: u64 = 2;
const REST: u64 = 4 * IO_UNIT as u64;
const DRIVE: u64 = RANGES * MEDIA + REST;
const OBJECTS: u8 = 4;
const SEEDS: u64 = 48;
const START: u64 = 2000 * SECOND;
const BESIDE: u8 = 0xA5;

fn objects(range: u64) -> impl Iterator<Item = u8> {
    let first = 10 * (range as u8 + 1);
    (1..=OBJECTS).map(move |index| first + index)
}

fn removed_object(range: u64) -> u8 {
    10 * (range as u8 + 1) + OBJECTS + 1
}

fn device(store: &Media, base: u64) -> (SimDisk, SimControl) {
    let facts = facts_for(store.borrow().len() as u64, BUFFER);
    sim_attached_on(config_for(7), Rc::clone(store), facts, base)
}

fn region(byte: u64) -> &'static str {
    let (unit, layout) = (byte / IO_UNIT as u64, layout());
    let slots_end = FIRST_SLOT_UNIT + u64::from(layout.slots) * u64::from(layout.slot_units);
    match unit {
        unit if unit < ROOT_UNITS => "root",
        ACTIVATION_UNIT => "activation",
        unit if unit < slots_end => "checkpoint",
        unit if unit < layout.units => "journal",
        _ => "fill",
    }
}

/// `alone` fills every medium byte outside `range` with [`BESIDE`], runs `act`, and restores the bytes it replaced.
///
/// # Panics
///
/// `alone` panics if a byte outside `range` differs from [`BESIDE`] after `act` returns.
fn alone<R>(store: &Media, range: u64, what: &str, act: impl FnOnce() -> R) -> R {
    let own = (range * MEDIA) as usize..((range + 1) * MEDIA) as usize;
    let kept = store.borrow().clone();
    {
        let mut bytes = store.borrow_mut();
        bytes[..own.start].fill(BESIDE);
        bytes[own.end..].fill(BESIDE);
    }
    let ran = act();
    let mut bytes = store.borrow_mut();
    let changed = (0..bytes.len()).find(|at| !own.contains(at) && bytes[*at] != BESIDE);
    assert_eq!(
        changed, None,
        "{what}: range {range} changed a byte of the medium outside itself"
    );
    bytes[..own.start].copy_from_slice(&kept[..own.start]);
    bytes[own.end..].copy_from_slice(&kept[own.end..]);
    ran
}

fn opened(volume: &mut TestVolume<'_, '_>, control: &SimControl) {
    let mut out = Vec::with_capacity(16);
    for _ in 0..256 {
        match volume.metadata_outcome() {
            MetadataOutcome::Open => {
                let feed = volume.storage().feed;
                let begun = volume.begin_replay(feed, 0);
                assert_eq!(volume.readiness(), State::Live, "{begun:?}");
                return;
            }
            MetadataOutcome::Unformatted => volume
                .format_from(fixture_format)
                .expect("fresh media formats"),
            MetadataOutcome::Bootstrapping => {}
            outcome => panic!("the bootstrap ended {outcome:?}\n{}", control.describe()),
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    panic!("the bootstrap never opened\n{}", control.describe());
}

struct Left {
    acked: Vec<u8>,
    removed: Vec<u8>,
    suffix: Suffix,
}

type Submits = Vec<(Operation, u64, u64)>;

struct Ran {
    left: Left,
    submits: Submits,
    queries: Vec<(usize, usize)>,
    landed: usize,
}

/// With `cut = Some((skips, seed))`, `tenure` unwinds at loss query `skips` and the device runs `cut(seed)`.
/// With `None`, the tenure formats the range, publishes each object behind a suffix record that lands, stages a checkpoint in the slot the store's record leaves free, and records the accepted commands and pending count at each loss query.
fn tenure(store: &Media, range: u64, cut: Option<(usize, u64)>) -> Ran {
    tenure_that(store, (range, range * MEDIA), cut, true)
}

fn tenure_that(
    store: &Media,
    (range, base): (u64, u64),
    cut: Option<(usize, u64)>,
    invalidates: bool,
) -> Ran {
    let storage = storage(1);
    storage.platform.ticks(&[Some(1)]);
    let buffers = arena_with(4, 9);
    let (disk, control) = device(store, base);
    let queries = Rc::new(RefCell::new(Vec::new()));
    match cut {
        Some((skips, _)) => control.unwind_after(skips, Some(Unwind::LossQuery)),
        None => {
            let (probe, queries) = (control.clone(), Rc::clone(&queries));
            control.at_loss_query(Some(Rc::new(move || {
                let accepted = probe.accepted(Operation::Read) + probe.accepted(Operation::Write);
                queries.borrow_mut().push((accepted, probe.pending()));
            })));
        }
    }
    let session = predecessor_session().get();
    let left = RefCell::new(Left {
        acked: Vec::new(),
        removed: Vec::new(),
        suffix: Suffix {
            session,
            start: 0,
            certified: 0,
            end: 8,
        },
    });
    let mut attached = None;
    let ran = crate::sim::unwind::caught(|| {
        let authority = ServingAuthority::fixture_under(predecessor_session()).laid_out(layout());
        let volume = Volume::attach(
            &storage,
            &buffers,
            disk,
            wall(START + 1, (0, 0)),
            authority,
            DEPTH,
            TICK,
            &mut EngineBudget::new(1 << 25),
        )
        .map_err(|(error, _)| error)
        .expect("attach");
        let volume = attached.insert(volume);
        opened(volume, &control);
        let open = (SUFFIX_LIMITS, &layout());
        let own = left.borrow().suffix;
        let begun = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0));
        assert_eq!(begun, Ok(true), "the tenure's suffix opens");
        for n in objects(range) {
            fill(&storage, volume, &control, &key(n), &[n; 40], u64::MAX)
                .expect("the tenure publishes the object");
            let rested = (0..256).any(|_| {
                let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false)
                    && volume.metadata.delta.is_none();
                if !idle {
                    tick(volume, &control);
                }
                idle
            });
            assert!(rested, "every record of object {n} lands");
            let recorded = {
                let live = storage.live_pool().unwrap();
                let capture = live.capture_membership_guard().unwrap();
                capture.suffix.recorded()
            };
            let mut left = left.borrow_mut();
            left.acked.push(n);
            (left.suffix.certified, left.suffix.end) = (recorded.certified, recorded.end);
        }
        let gone = removed_object(range);
        fill(
            &storage,
            volume,
            &control,
            &key(gone),
            &[gone; 40],
            u64::MAX,
        )
        .expect("the tenure publishes the object it removes");
        for step in ["published", "invalidated"] {
            if step == "invalidated" && invalidates {
                crate::storage::owner_fixture::invalidate(&storage, &key(gone))
                    .expect("the tenure invalidates its object");
            }
            let rested = (0..256).any(|_| {
                let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false)
                    && volume.metadata.delta.is_none();
                if !idle {
                    tick(volume, &control);
                }
                idle
            });
            assert!(
                rested,
                "every record of object {gone} lands once it is {step}"
            );
        }
        let recorded = {
            let live = storage.live_pool().unwrap();
            let capture = live.capture_membership_guard().unwrap();
            capture.suffix.recorded()
        };
        {
            let mut left = left.borrow_mut();
            left.removed.push(gone);
            (left.suffix.certified, left.suffix.end) = (recorded.certified, recorded.end);
        }
        let known = Some(named());
        let (_, entries, _) = checkpointed(&storage, volume, &control, shard(), known, Some(9));
        assert_eq!(
            entries.len(),
            usize::from(OBJECTS) + usize::from(!invalidates),
            "the staged checkpoint holds each object"
        );
    });
    let capture = control.capture();
    assert!(
        !capture.overflow,
        "premise: the capture holds every command"
    );
    let submits: Submits = (capture.events.iter())
        .filter_map(|event| match event {
            Captured::Submitted {
                operation, device, ..
            } => Some((*operation, device.start(), device.end())),
            _ => None,
        })
        .collect();
    let fired = control.scripted_unwind().0.is_none();
    let landed = match (cut, ran) {
        (Some((_, seed)), Err(_)) if fired => control.cut(seed).sectors.len(),
        (None, Ok(())) => 0,
        (_, ran) => panic!("range {range}: the tenure under the cut {cut:?} ended {ran:?}"),
    };
    control.at_loss_query(None);
    drop(attached);
    Ran {
        left: left.into_inner(),
        submits,
        queries: queries.take(),
        landed,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Got {
    Bytes(Vec<u8>),
    Missing,
    Other(String),
}

fn restart(
    store: &Media,
    (range, base): (u64, u64),
    left: &Left,
    mono: u64,
) -> Result<Vec<(u8, Got)>, MetadataOutcome> {
    let records = shard_store_with(named(), true, 4, (0, &[left.suffix]));
    let clock = (wall(START + 10 * SECOND, (0, 0)), mono);
    restarted_over(
        &records,
        device(store, base),
        clock,
        |storage, volume, control| {
            objects(range)
                .chain([removed_object(range)])
                .map(|n| {
                    let mut reader = storage.register().unwrap();
                    let got = match lookup(&mut reader, &key(n), 4) {
                        Ok(lease) => {
                            let delivered = read_back(volume, control, &lease);
                            match delivered.status {
                                ReadStatus::Complete => Got::Bytes(delivered.bytes),
                                other => Got::Other(format!("{other:?}")),
                            }
                        }
                        Err(LookupError::Missing) => Got::Missing,
                        Err(other) => Got::Other(format!("{other:?}")),
                    };
                    (n, got)
                })
                .collect()
        },
    )
}

fn judge(what: &str, left: &Left, served: Result<Vec<(u8, Got)>, MetadataOutcome>) {
    let served = match served {
        Ok(served) => served,
        Err(outcome) => {
            assert_eq!(
                left.acked, [0u8; 0],
                "{what}: the restart behind acknowledged objects ended {outcome:?}"
            );
            return;
        }
    };
    for (n, got) in served {
        let own = Got::Bytes(payload(&key(n), &[n; 40]));
        if left.removed.contains(&n) {
            assert_eq!(
                got,
                Got::Missing,
                "{what}: object {n}, whose invalidation the tenure acknowledged"
            );
        } else if left.acked.contains(&n) {
            assert_eq!(got, own, "{what}: acknowledged object {n}");
        } else {
            assert!(
                got == own || got == Got::Missing,
                "{what}: unacknowledged object {n} reads {got:?}"
            );
        }
    }
}

/// For each seed, the test cuts power at a loss query with pending work in each range's tenure.
/// Both ranges then restart twice on the store record their tenure last reached.
/// Each restart must serve every acknowledged object's exact bytes and serve an unacknowledged object as missing or as its exact bytes.
/// After each tenure, cut, and restart, [`alone`] checks that every byte outside the operation's range still equals [`BESIDE`].
#[test]
fn two_storages_on_one_medium_each_restart_warm_behind_a_cut_and_serve_what_they_acknowledged() {
    let rehearsed: Vec<Ran> = (0..RANGES)
        .map(|range| {
            let ran = tenure(&media(DRIVE), range, None);
            assert_eq!(ran.left.acked, objects(range).collect::<Vec<_>>());
            assert_eq!(ran.left.removed, [removed_object(range)]);
            assert!(
                ran.submits.iter().all(|&(_, _, end)| end <= MEDIA),
                "range {range}: each command ends inside the range's length"
            );
            ran
        })
        .collect();
    let mut hit = BTreeSet::new();
    let (mut warm, mut landed, mut kept, mut removed) = (0, 0, 0, 0);
    for seed in 0..SEEDS {
        let store = media(DRIVE);
        let mut lefts = Vec::new();
        for range in 0..RANGES {
            let Ran {
                submits, queries, ..
            } = &rehearsed[range as usize];
            let writes: Vec<usize> = (0..submits.len())
                .filter(|&at| submits[at].0 == Operation::Write)
                .collect();
            let drawn = SplitMix64::new(seed * RANGES + range).below(writes.len() as u64);
            let drawn = writes[drawn as usize];
            let what = format!("seed {seed}, range {range}, the tenure cut at command {drawn}");
            let behind = (queries.iter()).position(|&(accepted, _)| accepted == drawn + 1);
            let behind = behind.expect("premise: a loss query follows each accepted command");
            assert_eq!(
                queries[behind].1, 1,
                "premise: the drawn write waits at the device, {what}"
            );
            let cut = Some((behind, seed));
            let ran = alone(&store, range, &what, || tenure(&store, range, cut));
            assert_eq!(ran.submits[..], submits[..=drawn], "{what}");
            hit.insert((range, region(submits[drawn].1)));
            landed += usize::from(ran.landed > 0);
            kept += usize::from(ran.landed == 0);
            removed += ran.left.removed.len();
            lefts.push(ran.left);
        }
        for round in 0..2 {
            for (range, left) in (0..RANGES).zip(&lefts) {
                let what = format!("seed {seed}, range {range}, restart {round}");
                let mono = (100 + round) * SECOND;
                let served = alone(&store, range, &what, || {
                    restart(&store, (range, range * MEDIA), left, mono)
                });
                warm += usize::from(served.is_ok() && !left.acked.is_empty());
                judge(&what, left, served);
            }
        }
    }
    for range in 0..RANGES {
        for region in ["root", "checkpoint", "journal", "fill"] {
            assert!(
                hit.contains(&(range, region)),
                "premise: a cut of range {range} falls into a {region} write: {hit:?}"
            );
        }
    }
    assert!(warm > 0, "premise: a restart serves acknowledged objects");
    assert!(
        removed > 0 && (removed as u64) < SEEDS * RANGES,
        "premise: {removed} cuts fell behind the acknowledged invalidation, and others ahead of it"
    );
    assert!(
        landed > 0 && kept > 0,
        "premise: {landed} cuts landed their drawn write and {kept} left its bytes as they were"
    );
}

#[test]
#[should_panic(expected = "whose invalidation the tenure acknowledged")]
fn control_a_restart_that_serves_an_object_behind_its_recorded_invalidation_is_read() {
    let store = media(DRIVE);
    let ran = tenure_that(&store, (0, 0), None, false);
    let served = restart(&store, (0, 0), &ran.left, 100 * SECOND);
    judge("control", &ran.left, served);
}

#[test]
fn each_range_restarts_warm_at_the_place_that_the_name_in_its_stored_record_gives() {
    const GIB: u64 = 1 << 30;
    let store = media(RANGES * GIB);
    let mut ranges = Vec::new();
    for range in 0..RANGES {
        let (name, base) = owned(range as u8, RANGES * GIB);
        assert_eq!(base, range * GIB, "owner {range}'s plan places its range");
        let ran = tenure_that(&store, (range, base), None, true);
        ranges.push((kept_name(&name), ran.left));
    }
    for (range, (name, left)) in (0..RANGES).zip(&ranges) {
        let base = placed(name, RANGES * GIB);
        let served = restart(&store, (range, base), left, 100 * SECOND)
            .unwrap_or_else(|outcome| panic!("the restart under {name} ended {outcome:?}"));
        let whole = (left.acked.iter()).map(|&n| (n, Got::Bytes(payload(&key(n), &[n; 40]))));
        let gone = left.removed.iter().map(|&n| (n, Got::Missing));
        assert_eq!(served, whole.chain(gone).collect::<Vec<_>>(), "{name}");
    }
    let (sibling, left) = (&ranges[1].0, &ranges[0].1);
    let base = placed(sibling, RANGES * GIB);
    let crossed = restart(&store, (0, base), left, 200 * SECOND);
    let hit = |(_, got): &(u8, Got)| matches!(got, Got::Bytes(_));
    assert!(
        crossed.is_err() || crossed.is_ok_and(|served| !served.iter().any(hit)),
        "the first range's records serve nothing at the place of {sibling}"
    );
}
