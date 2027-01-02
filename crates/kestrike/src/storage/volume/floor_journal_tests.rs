//! The root of a warm tenure beside its journal (FLOOR-BEFORE-JOURNAL), at the volume: what a root that the device
//! refuses or never ends, or that no slot takes, leaves of the tenure's first suffix block.

use super::*;
use crate::storage::device::DeviceStatus;
use crate::storage::device::sim::Fault;
use crate::storage::recovery::suffix::SuffixRefusal;
use crate::storage::volume::metadata::{JOURNAL, ROOT};

/// The arenas this case builds hold the four maintenance buffers under which a warm tenure owes a root.
fn with_spare_buffers() {
    crate::storage::volume_fixture::MAINTENANCE_COUNT.set(4);
}

/// How the device ends the writes of one prefix unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// Each one as failed.
    Failed,
    /// None of them: the device holds the first for good.
    Never,
}

/// What a warm successor's first journal commands left where the device ends the writes of one unit as [`Ends`] says.
#[derive(Debug, PartialEq, Eq)]
struct Blocked {
    outcome: MetadataOutcome,
    /// The writes of the root's unit and of the block's.
    tries: [usize; 2],
    write_errors: u64,
    /// Whether the log takes a further record past its stall bound, and then one ahead of it.
    further: [Result<(), SuffixRefusal>; 2],
}

/// A warm successor owes its root, slot A's unit 0, and holds one sealed block. The device ends the writes of the
/// root (`unit` 0) or of the block (`unit` 1) as `ends` says.
fn blocked(unit: usize, ends: Ends) -> Blocked {
    blocked_behind(unit, ends, |_| {})
}

/// Opens the log of `dev`'s tenure on `storage` with one sealed block of one insert, its unit the first of the region.
fn seal_one(storage: &Storage<TestPlatform>, dev: &Device<'_, '_>) {
    let (shard, session) = dev.pair();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: BOUNDS.step,
    };
    let sealed = storage.with_suffix(|log| {
        let layout = (BOUNDS.limits, &layout());
        let opened = log.open((Crc32c::detect(), shard), layout, own, 0);
        let recorded = log.append(0, &insert(0)).is_ok();
        log.seal_cut();
        opened && recorded && log.pending()
    });
    assert_eq!(sealed, Ok(true), "premise: the open log holds one block");
}

fn insert(n: usize) -> Record {
    Record::Insert(entry(60 + n, 2, 480 + 2 * n as u64))
}

/// [`blocked`] over a tenure that `prepared` changed ahead of its first tick.
fn blocked_behind(unit: usize, ends: Ends, prepared: impl FnOnce(&mut Device<'_, '_>)) -> Blocked {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let History { mut dev, .. } = history(Attach::Warm, &storage, &buffers);
    let loaded = four_unit_layout();
    seal_one(&storage, &dev);
    assert_eq!(
        dev.volume.metadata.retries, 2,
        "premise: a write has 3 tries"
    );
    prepared(&mut dev);
    let units = [0, loaded.units - blocks(&loaded)];
    let writes = |dev: &Device<'_, '_>, unit: usize| -> Vec<_> {
        let capture = dev.control.capture();
        let at = units[unit] * IO_UNIT as u64;
        let writes = submitted_in(&capture, Operation::Write);
        writes.filter(|&(_, start)| start == at).collect()
    };
    dev.control.clear_capture();
    let mut met = 0;
    for _ in 0..TICKS {
        tick(&mut dev.volume, &dev.control);
        let sent = writes(&dev, unit);
        for &(token, _) in &sent[met..] {
            match ends {
                Ends::Failed => (dev.control).fault(token, Fault::Status(DeviceStatus::Kernel(-5))),
                Ends::Never => dev.control.hold(token),
            }
        }
        met = sent.len();
    }
    let further = [BOUNDS.limits.oldest_ns + 1, 0].map(|now| {
        let record = insert(1 + usize::from(now > 0));
        let appended = storage.with_suffix(|log| log.append(now, &record).map(drop));
        appended.expect("the capture mutex is free")
    });
    Blocked {
        outcome: dev.volume.metadata_outcome(),
        tries: [0, 1].map(|unit| writes(&dev, unit).len()),
        write_errors: dev.volume.report().write_errors,
        further,
    }
}

/// A warm tenure whose root the device refuses at each of its three tries sends its block behind them and stays
/// `Open`, with the three counted as write errors; its block refused as often ends the metadata, which a root's
/// refusals do not hasten. A block that never ends leaves the tenure `Open`, with a further record admitted ahead of the
/// log's stall bound and refused `Stalled` past it.
#[test]
fn a_refused_root_lets_the_first_block_go_and_its_refusals_count_apart_from_the_block_s() {
    with_spare_buffers();
    let refused = blocked(0, Ends::Failed);
    assert_eq!(
        (refused.outcome, refused.tries, refused.write_errors),
        (MetadataOutcome::Open, [3, 1], 3)
    );
    assert_eq!(refused.further, [Ok(()); 2]);
    let block = blocked(1, Ends::Failed);
    assert_eq!(
        (block.outcome, block.tries, block.write_errors),
        (MetadataOutcome::MetadataFailed, [1, 3], 3)
    );
    let stalled = Blocked {
        outcome: MetadataOutcome::Open,
        tries: [1, 1],
        write_errors: 0,
        further: [Err(SuffixRefusal::Stalled), Ok(())],
    };
    assert_eq!(blocked(1, Ends::Never), stalled);
}

/// The device never ends the root's write and ends every other. The first block waits one second from the root's first
/// try and then goes out beside it, durable, with a later block behind it. The root's write is tried once and keeps its
/// command to its end, which comes late, whole or refused, and changes nothing of the tenure.
#[test]
fn a_root_with_no_end_holds_the_first_block_for_one_second_and_no_longer() {
    with_spare_buffers();
    const SECOND: u64 = 1_000_000_000;
    /// The instant of the root's first try.
    const FIRST: u64 = 7 * SECOND;
    for refused in [false, true] {
        let (storage, buffers) = (storage(1), arena_with(4, 9));
        let History { mut dev, .. } = history(Attach::Warm, &storage, &buffers);
        let at = |now: u64| storage.platform.ticks(&[Some(now)]);
        at(FIRST);
        seal_one(&storage, &dev);
        dev.control.clear_capture();
        let writes = |dev: &Device<'_, '_>| prefix_units(&dev.control.capture(), Operation::Write);
        for _ in 0..TICKS {
            if writes(&dev).is_empty() {
                tick(&mut dev.volume, &dev.control);
                for (token, _) in submitted_in(&dev.control.capture(), Operation::Write) {
                    dev.control.hold(token);
                }
            }
        }
        let held = submitted_in(&dev.control.capture(), Operation::Write).next();
        let (root, start) = held.expect("premise: the root's write is out");
        assert_eq!(start, 0, "premise: slot A");
        let durable = |dev: &mut Device<'_, '_>, now: u64| {
            at(now);
            for _ in 0..TICKS {
                tick(&mut dev.volume, &dev.control);
            }
            storage.with_suffix(|log| log.durable())
        };
        let inside = durable(&mut dev, FIRST + SECOND - 1);
        assert_eq!((inside, writes(&dev)), (Ok(0), vec![0]), "inside the wait");
        assert_eq!(durable(&mut dev, FIRST + SECOND), Ok(1), "behind the wait");
        let next = storage.with_suffix(|log| {
            let recorded = log.append(FIRST + SECOND, &insert(1)).is_ok();
            log.seal_cut();
            recorded
        });
        assert_eq!(next, Ok(true));
        assert_eq!(
            durable(&mut dev, FIRST + SECOND + 1),
            Ok(2),
            "the block behind it"
        );
        let first = four_unit_layout().units - blocks(&four_unit_layout());
        assert_eq!(writes(&dev), [0, first, first + 1]);
        assert_eq!(dev.control.pending(), 1, "the root's command stays out");

        if refused {
            dev.control
                .fault(root, Fault::Status(DeviceStatus::Kernel(-5)));
        }
        dev.control.release(root);
        assert_eq!(durable(&mut dev, FIRST + SECOND + 2), Ok(2));
        assert_eq!(dev.control.pending(), 0);
        assert_eq!(
            writes(&dev),
            [0, first, first + 1],
            "refused {refused}: no further try"
        );
        assert_eq!(dev.volume.metadata_outcome(), MetadataOutcome::Open);
    }
}

/// The root's write and the first block's are at the device together, behind the one second. Each then ends by itself, in
/// either order and the root whole or refused. The block is durable at its own end and not at the root's, the other
/// command stays out until its own, and no further write follows.
#[test]
fn a_root_and_a_block_that_are_out_together_each_keep_their_own_end() {
    with_spare_buffers();
    const SECOND: u64 = 1_000_000_000;
    for (refused, root_first) in [(false, true), (true, true), (false, false), (true, false)] {
        let case = format!("refused {refused}, the root first {root_first}");
        let (storage, buffers) = (storage(1), arena_with(4, 9));
        let History { mut dev, .. } = history(Attach::Warm, &storage, &buffers);
        seal_one(&storage, &dev);
        dev.control.clear_capture();
        let sent = |dev: &Device<'_, '_>| -> Vec<_> {
            submitted_in(&dev.control.capture(), Operation::Write).collect()
        };
        let mut held = 0;
        for now in [0, SECOND] {
            storage.platform.ticks(&[Some(now)]);
            for _ in 0..TICKS {
                tick(&mut dev.volume, &dev.control);
                let writes = sent(&dev);
                for &(token, _) in &writes[held..] {
                    dev.control.hold(token);
                }
                held = writes.len();
            }
        }
        let out = sent(&dev);
        let block = (four_unit_layout().units - blocks(&four_unit_layout())) * IO_UNIT as u64;
        let [(root, 0), (journal, at)] = out[..] else {
            panic!("{case}: premise: the root and one block are out: {out:?}")
        };
        assert_eq!(at, block, "{case}: premise: the region's first unit");
        if refused {
            (dev.control).fault(root, Fault::Status(DeviceStatus::Kernel(-5)));
        }
        let mut ended = |token| {
            dev.control.release(token);
            for _ in 0..TICKS {
                tick(&mut dev.volume, &dev.control);
            }
            let commands = &dev.volume.metadata.commands;
            let out = [ROOT, JOURNAL].map(|cell| commands[cell].is_some());
            (storage.with_suffix(|log| log.durable()), out)
        };
        let (first, second) = match root_first {
            true => ((root, 0, [false, true]), journal),
            false => ((journal, 1, [true, false]), root),
        };
        assert_eq!(ended(first.0), (Ok(first.1), first.2), "{case}: one end");
        assert_eq!(ended(second), (Ok(1), [false; 2]), "{case}: both ends");
        assert_eq!(sent(&dev), out, "{case}: no further write");
        assert_eq!(dev.volume.metadata_outcome(), MetadataOutcome::Open);
    }
}

/// A root with no end keeps its maintenance buffer for good, so an arena with fewer than four gives it none: the
/// tenure sends its block over a root address that never answers, and no root. Over four the root goes first.
#[test]
fn a_tenure_with_fewer_than_four_maintenance_buffers_sends_its_block_and_no_root() {
    for (buffers, tries) in [(1, [0, 1]), (3, [0, 1]), (4, [1, 0])] {
        crate::storage::volume_fixture::MAINTENANCE_COUNT.set(buffers);
        let left = blocked(0, Ends::Never);
        let expected = (MetadataOutcome::Open, tries);
        assert_eq!((left.outcome, left.tries), expected, "{buffers} buffers");
    }
}

/// The largest budget of tries that a configuration takes ends as each other does: a root one refusal short of it is
/// refused twice more, and then the block goes.
#[test]
fn a_root_that_reaches_the_largest_budget_of_tries_lets_the_block_go() {
    with_spare_buffers();
    let refused = blocked_behind(0, Ends::Failed, |dev| {
        let metadata = &mut dev.volume.metadata;
        metadata.retries = u32::MAX;
        let floor = metadata.floor.as_mut();
        floor.expect("premise: the tenure owes its root").failed = u32::MAX - 1;
    });
    assert_eq!(
        (refused.outcome, refused.tries),
        (MetadataOutcome::Open, [2, 1])
    );
}

/// A pair of roots that tie and differ tells a later cold start that the two contradict each other. The tenure of a
/// warm start over it journals its first change and writes no root, so the pair stays and the cold start refuses it.
#[test]
fn a_pair_that_ties_and_differs_outlasts_a_tenure_s_first_change() {
    with_spare_buffers();
    use crate::storage::recovery::{Layout as Area, Root, Slot, encode};
    use crate::storage::volume_fixture::decoded_roots;
    let loaded = four_unit_layout();
    let (records, medium, _) = first_tenure(3, First::default());
    let area = Area {
        unit: IO_UNIT as u32,
        metadata_units: loaded.units,
    };
    let [Some((format, root)), Some(_)] = decoded_roots(&medium, area) else {
        panic!("premise: both slots hold the first tenure's root")
    };
    let tied = Root {
        journal: 0..1,
        ..root
    };
    let mut block = vec![0; IO_UNIT];
    encode(Crc32c::detect(), area, format, &tied, Slot::B, &mut block);
    medium.borrow_mut()[IO_UNIT..2 * IO_UNIT].copy_from_slice(&block);
    let roots = medium.borrow()[..2 * IO_UNIT].to_vec();

    let (storage, buffers) = (storage(1), arena_with(4, 9));
    let (mut dev, _) = successor(&storage, &buffers, (&records, &medium));
    seal_one(&storage, &dev);
    for _ in 0..TICKS {
        tick(&mut dev.volume, &dev.control);
    }
    let durable = storage.with_suffix(|log| log.durable());
    assert_eq!(durable, Ok(1), "the tenure's first block");
    drop(dev);
    assert!(medium.borrow()[..2 * IO_UNIT] == roots, "both roots");
    let authority = ServingAuthority::fixture_under(session_at(1, 40));
    let later = crate::storage::volume::warm::sim_tests::storage(1);
    let (mut cold, control) = attach_under(&later, &buffers, &medium, authority).expect("attach");
    let refused = crate::storage::volume::bootstrap_tests::run(&mut cold, &control);
    assert_eq!(refused, MetadataOutcome::TiedRoots);
}

/// Within the room that the journal keeps for INVALIDATEs, a block of them alone rests past its flush time, so no time
/// wakes the delta writer. The tenure's root goes out all the same at the first of them, the block stays unsealed, and a
/// start behind a record from ahead of this tenure holds. The writer tries the log for neither an empty log that owes a
/// root nor a resting block behind it.
#[test]
fn a_root_goes_out_at_a_first_invalidate_whose_block_rests_and_holds_a_start_behind_the_restore() {
    with_spare_buffers();
    use crate::storage::recovery::delta::Cause;
    use crate::storage::recovery::delta_tests::remove;
    use crate::storage::volume::checkpoint::DELTA_TRIES;
    let _region = crate::storage::volume::warm::sim_tests::regioned(256);
    let loaded = four_unit_layout();
    let region = blocks(&loaded);
    let (records, medium, _) = first_tenure(3, First::default());
    let (storage, buffers) = (storage(1), arena_with(4, 9));
    let (mut dev, _) = successor(&storage, &buffers, (&records, &medium));
    let (shard, session) = dev.pair();
    let own = Suffix {
        session,
        start: region - 6,
        certified: region - 6,
        end: region,
    };
    let opened = storage
        .with_suffix(|log| log.open((Crc32c::detect(), shard), (BOUNDS.limits, &loaded), own, 0));
    assert_eq!(
        opened,
        Ok(true),
        "premise: the log opens six blocks short of its end"
    );
    dev.control.clear_capture();
    let tried = |dev: &mut Device<'_, '_>| {
        let before = DELTA_TRIES.get();
        for _ in 0..TICKS {
            tick(&mut dev.volume, &dev.control);
        }
        DELTA_TRIES.get() - before
    };
    assert_eq!(tried(&mut dev), 0, "an empty log");
    let removal = remove(&entry(1, 2, 8), Cause::Invalidate);
    let due = storage.with_suffix(|log| log.append(0, &removal).map(|_| log.due()));
    assert_eq!(due, Ok(Ok(Some(u64::MAX))), "premise: the block rests");
    assert!(tried(&mut dev) > 0);
    assert_eq!(prefix_units(&dev.control.capture(), Operation::Write), [0]);
    let rests = storage.with_suffix(|log| (log.head(), log.idle()));
    assert_eq!(rests, Ok((region - 6, false)), "the block stays open");
    assert_eq!(tried(&mut dev), 0, "a resting block behind the root");
    drop(dev);

    let (next, buffers) = (super::super::super::sim_tests::storage(1), arena_with(4, 9));
    let (mut dev, _) = attached(&next, &buffers, (&records, &medium));
    for _ in 0..TICKS {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(dev.volume.metadata_outcome(), MetadataOutcome::RecordBehind);
}
