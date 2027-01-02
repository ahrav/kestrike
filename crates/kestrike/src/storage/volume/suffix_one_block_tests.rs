//! One journal block a command, at the volume: the owner's one writer never has a second block in flight, and a
//! removal whose block landed whole stays counted at the start behind its owner and at the start behind that one.

use super::*;
use crate::bind::DeviceKind::{self, Ebs, Hdd, Nvme};

/// Four sealed blocks wait, and the device holds each write until the case lets it end. The first attempt of the second
/// block alone fails, or that of each block. A writer that puts two blocks into one command, or that sends the next
/// block beside the one in flight, shows another list of commands at the first hold.
#[test]
fn an_owner_on_every_kind_has_one_journal_block_in_flight_and_sends_the_next_behind_its_durable_end()
 {
    const BLOCKS: u64 = 4;
    let attempts = |failed: &[u64]| {
        let ends = |lsn: u64| match failed.contains(&lsn) {
            true => vec![(lsn, true), (lsn, false)],
            false => vec![(lsn, false)],
        };
        (0..BLOCKS).flat_map(ends).collect::<Vec<_>>()
    };
    for (kind, failed) in
        ([Ebs, Nvme, Hdd].into_iter()).flat_map(|kind| [(kind, &[1][..]), (kind, &[0, 1, 2, 3])])
    {
        let _kind = of_kind(kind);
        let storage = storage(1);
        let buffers = arena_with(4, 9);
        let mut dev = tenure(&storage, &buffers, 16);
        open_flushing(&storage);
        storage.platform.ticks(&[Some(1)]);
        for slot in 0..BLOCKS as usize {
            sealed_removal(&storage, slot);
        }
        let mut sent = Vec::new();
        for (lsn, fails) in attempts(failed) {
            let token = first_write(&mut dev, lsn)
                .unwrap_or_else(|| panic!("{kind}: the block of LSN {lsn} goes: {sent:?}"));
            dev.control.hold(token);
            sent.push((DELTA + lsn, 1));
            for _ in 0..8 {
                tick(&mut dev.volume, &dev.control);
            }
            assert_eq!(
                delta_commands(&dev.control),
                sent,
                "{kind}: the block of LSN {lsn} is alone in its command and alone at the device"
            );
            assert_eq!(log_ends(&storage), (BLOCKS, lsn), "{kind}");
            if fails {
                let failed = Fault::Status(DeviceStatus::Kernel(-5));
                dev.control.fault(token, failed);
            }
            dev.control.release(token);
        }
        settle(&storage, &mut dev.volume, &dev.control);
        assert_eq!(delta_commands(&dev.control), sent, "{kind}");
        assert_eq!(log_ends(&storage), (BLOCKS, BLOCKS), "{kind}");
        for lsn in 0..BLOCKS {
            let removal = removal(lsn as usize);
            assert_eq!(block_records(&dev.control, lsn), [removal], "{kind}: {lsn}");
        }
        sealed_removal(&storage, BLOCKS as usize);
        settle(&storage, &mut dev.volume, &dev.control);
        assert_eq!(
            log_ends(&storage),
            (BLOCKS + 1, BLOCKS + 1),
            "{kind}: the tenure goes on"
        );
    }
}

/// The record of [`sealed_removal`].
fn removal(slot: usize) -> Record {
    use crate::storage::recovery::delta_tests::{remove, wide};
    remove(&wide(slot, 8 * slot as u64, 1), Cause::Evict)
}

/// The device holds the first write of a full queue for 20 ms. A record past the queue is refused with the log as it
/// was, and an upload that asks waits. On a drive the held write lends room for both (LATE-WRITE). Each write then ends,
/// and the queue drains one block a command until an upload waits for nothing.
#[test]
fn a_queue_that_stands_full_behind_a_held_write_refuses_ahead_of_any_change_and_drains_on_every_kind()
 {
    use crate::storage::{AttachShape, SuffixRefusal};
    for kind in [Ebs, Nvme, Hdd] {
        let _kind = of_kind(kind);
        let storage = storage(1);
        let buffers = arena_with(4, 9);
        let mut dev = tenure(&storage, &buffers, 16);
        let limits = SuffixLimits {
            flush_ns: 10,
            queue_blocks: AttachShape::suffix_queue(kind),
            ..SUFFIX_LIMITS
        };
        open_under(&storage, limits);
        storage.platform.ticks(&[Some(1)]);
        let full = limits.queue_blocks as u64;
        for slot in 0..full as usize {
            sealed_removal(&storage, slot);
        }
        let held = first_write(&mut dev, 0).expect("the first block goes");
        dev.control.hold(held);
        tick(&mut dev.volume, &dev.control);
        let refused = storage.with_suffix(|log| log.append(1, &removal(full as usize)));
        assert_eq!(refused, Ok(Err(SuffixRefusal::Queue)), "{kind}");
        assert_eq!(log_ends(&storage), (full, 0), "{kind}");
        assert!(
            matches!(storage.suffix_short(), Some(Some(_))),
            "{kind}: an upload waits"
        );

        storage.platform.ticks(&[Some(20_000_001)]);
        tick(&mut dev.volume, &dev.control);
        let waits = storage.suffix_short() != Some(None);
        assert_eq!(waits, kind != Nvme, "{kind}: behind 20 ms of one write");

        dev.control.release(held);
        for lsn in 1..full {
            let token = first_write(&mut dev, lsn).expect("the next block goes");
            dev.control.hold(token);
            tick(&mut dev.volume, &dev.control);
            let sent: Vec<_> = (0..=lsn).map(|lsn| (DELTA + lsn, 1)).collect();
            assert_eq!(delta_commands(&dev.control), sent, "{kind}");
            dev.control.release(token);
        }
        settle(&storage, &mut dev.volume, &dev.control);
        assert_eq!(log_ends(&storage), (full, full), "{kind}");
        assert_eq!(storage.suffix_short(), Some(None), "{kind}");
    }
}

/// How the member's first publication left the cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    Evicted,
    Replaced,
}

/// Which of the tenure's last two blocks the device lost: the one ahead of the member's removal, whose write had
/// ended durably, or the one behind it, as an ordinary tear leaves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lost {
    AheadOfTheRemoval,
    BehindTheRemoval,
}

/// A start's end and the bytes the member's key served behind it, `None` where it missed or nothing serves.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Started {
    outcome: MetadataOutcome,
    member: Option<Vec<u8>>,
}

/// A tenure on `kind` publishes the member and a checkpoint that holds it. Above the cut it writes two blocks: the
/// INSERT of another object and the removal of the member's first publication, in the order of `lost`, sealed
/// together and both durable. The device then loses the block that `lost` names. A successor starts, serves and
/// records its own suffix where its load opened, and a third host starts behind it.
fn two_starts(kind: DeviceKind, left: Left, lost: Lost) -> [Started; 2] {
    use crate::storage::publication_tests::{DEADLINE, filled};
    use crate::storage::publish_tests::{TRIES, budget};
    let _kind = of_kind(kind);
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[own]));
    drop(publish(&storage, &mut dev, &key(REPLACED), &[REPLACED; 40]).unwrap());
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    let published = published_pass(
        &storage,
        (&mut dev.volume, &dev.control),
        (&records, &mut possible),
    );
    let cut = published.cut;

    // Each payload is written ahead of the first record, so no tick runs between the two seals.
    let other = filled(&storage, &mut dev, &key(LATE), &[LATE; 40]);
    let replacement =
        (left == Left::Replaced).then(|| filled(&storage, &mut dev, &key(REPLACED), &REPLACEMENT));
    let seal = || storage.with_suffix(|log| log.seal()).unwrap();
    let (mut other, mut replacement) = (Some(other), replacement);
    let order = match lost {
        Lost::AheadOfTheRemoval => [false, true],
        Lost::BehindTheRemoval => [true, false],
    };
    for removal in order {
        let fill = match removal {
            true => replacement.take(),
            false => other.take(),
        };
        match fill {
            Some(fill) => drop(
                fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())
                    .expect("premise: the fill is acknowledged"),
            ),
            None => drop(evicted(&storage)),
        }
        seal();
    }
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(
        log_ends(&storage),
        (cut + 2, cut + 2),
        "premise: both blocks are durable"
    );
    let (gone, whole) = match lost {
        Lost::AheadOfTheRemoval => (cut, cut + 1),
        Lost::BehindTheRemoval => (cut + 1, cut),
    };
    let removal = block_records(&dev.control, whole);
    assert!(
        matches!((left, &removal[..]),
            (Left::Evicted, [Record::Remove { identity: old, cause: Cause::Evict }])
            | (Left::Replaced, [Record::Replace { old, .. }]) if old.key == key(REPLACED)),
        "premise: the member's removal stands whole at LSN {whole}: {removal:?}"
    );
    drop(dev);
    let at = (DELTA + gone) as usize * IO_UNIT;
    media.borrow_mut()[at..at + IO_UNIT].fill(0);

    let reservation = a_holds_c_registered();
    let mut card = Card::new(c_pair(), &reservation);
    let first = takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            let outcome = volume.metadata_outcome();
            let mut member = None;
            if outcome == MetadataOutcome::Open {
                live(storage, volume);
                member = served(storage, volume, control, &key(REPLACED));
                follow_on(storage, volume, &records);
            }
            Started { outcome, member }
        },
    );
    let second = later_load(&records, &media, &reservation);
    let member = match second.member {
        Some(Ok((ReadStatus::Complete, bytes))) => Some(bytes),
        Some(Err(LookupError::Missing)) | None => None,
        other => panic!("the third host's read of the member ends: {other:?}"),
    };
    let outcome = second.outcome;
    [first, Started { outcome, member }]
}

/// The lost block's write had ended durably ahead of the removal's, so the whole removal behind it shows damage. A
/// writer that sends the two blocks in one command leaves the loss reading as an ordinary tear: both starts open and
/// serve the member's first publication, which an acknowledged upload replaced or an eviction took out.
#[test]
fn behind_a_block_lost_ahead_of_a_whole_removal_neither_of_two_starts_in_a_row_brings_the_removed_entry_back()
 {
    for kind in [Ebs, Nvme, Hdd] {
        for left in [Left::Evicted, Left::Replaced] {
            let starts = two_starts(kind, left, Lost::AheadOfTheRemoval);
            for (start, at) in starts.iter().zip(1..) {
                assert_eq!(
                    start.member, None,
                    "{kind}, {left:?}: start {at} serves no publication of the member: {starts:?}"
                );
                assert!(
                    matches!(start.outcome, MetadataOutcome::Unloadable(_)),
                    "{kind}, {left:?}: start {at} installs nothing: {starts:?}"
                );
            }
        }
    }
}

/// An ordinary tear leaves no checked block behind the torn one, so both starts open by themselves, and the whole
/// removal ahead of the tear counts at each.
#[test]
fn behind_a_torn_last_block_two_starts_in_a_row_open_and_the_removal_ahead_of_it_counts_at_both() {
    for kind in [Ebs, Nvme, Hdd] {
        for left in [Left::Evicted, Left::Replaced] {
            let starts = two_starts(kind, left, Lost::BehindTheRemoval);
            let served = (left == Left::Replaced).then(|| bytes(&key(REPLACED), &REPLACEMENT));
            let started = Started {
                outcome: MetadataOutcome::Open,
                member: served,
            };
            assert_eq!(starts, [started.clone(), started], "{kind}, {left:?}");
        }
    }
}

/// The owner's own host starts again over a journal whose first block was lost behind its ended write. The
/// replacement behind it stands whole, so the start holds: it installs nothing and writes nothing.
#[test]
fn an_owner_s_own_restart_over_a_block_lost_ahead_of_a_whole_replacement_holds_and_writes_nothing()
{
    use crate::failover::restart::tests::shard_now;
    use crate::host::Exit;
    use crate::host::serve::tests::{restart_over, warm_volume_holding};
    use crate::storage::LoadRefusal;
    use crate::storage::warm_sim::{block_unit, region, suffix_block};
    let mut whole = None;
    let (store, media, _) = warm_volume_holding((0, 2), true, |replace, _| {
        whole = Some(replace.clone());
        vec![replace]
    });
    let session = shard_now(&store).ancestry.as_slice()[0].session;
    let lsn = region() + 1;
    let block = suffix_block(session, lsn, &[whole.unwrap()]);
    let at = block_unit(lsn) as usize * IO_UNIT;
    media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&block);
    let before = media.borrow().clone();
    let (exit, target, outcome, writes) = restart_over(&store, &media);
    assert_eq!(
        outcome,
        Some(MetadataOutcome::Unloadable(LoadRefusal::StaleWrite)),
        "the whole block behind the lost one shows damage"
    );
    assert_eq!(exit, Exit::Held { recovery: target });
    assert_eq!(writes, 0, "the start writes nothing");
    assert!(*media.borrow() == before, "the media is unchanged");
}
