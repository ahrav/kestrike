//! A load installs only where every block and every slot unit that it read more than once came back with the same
//! bytes each time. Two completed reads of a block or a unit that differ leave it unread, and the load holds: it
//! installs nothing. The load issues each read at most twice. Block `n` of a [`Journal`] holds the REMOVE of entry
//! `n`, so each case names the applied records by the entries the load leaves out.
//!
//! One limit stays: two reads that return the same failing bytes for a whole block at or above the certified end
//! class it the tail, and the load installs without its record. A whole block of another record that the device
//! returns on a block's one read installs as that block.

use super::super::checkpoint::*;
use super::super::checkpoint_tests::{checkpoint, damaged, entries, loaded, no_suffix};
use super::super::confirm_read_tests::{chunk_torn, decode_over, land};
use super::super::delta::{Cause, Record, identity_of};
use super::super::delta_tests::{block, packed_at};
use super::super::{CaptureEntry, LoadRefusal};
use super::{Damaged, Journal, Whole, holes, misread};
use crate::storage::record::Crc32c;

#[derive(Debug, PartialEq, Eq)]
struct Seen {
    installs: bool,
    damage: Vec<u64>,
    tails: Vec<u64>,
    unread: Vec<u64>,
    /// `removed` lists the indexes of the journal's entries absent from the load's entries.
    removed: Vec<usize>,
    /// `issues` counts each read's issues, in the reads' order.
    issues: Vec<usize>,
}

fn seen(journal: &Journal, (load, issues): (SlotLoad, Vec<usize>)) -> Seen {
    assert_eq!(load.damage, None, "the slot decodes whole");
    assert_eq!(load.verdict, Ok(()), "the guard admits the final set");
    let report = &load.suffix;
    let (damage, tails) = (holes(&report.damage), holes(&report.tails));
    let unread = report.unread.clone();
    let installs = load.installable();
    let kept = loaded(load.load());
    let entries = journal.entries.iter().enumerate();
    let removed = entries.filter(|(_, entry)| !kept.contains(entry));
    Seen {
        installs,
        damage,
        tails,
        unread,
        removed: removed.map(|(at, _)| at).collect(),
        issues,
    }
}

fn whole(removed: &[usize], issues: &[usize]) -> Seen {
    Seen {
        installs: true,
        damage: vec![],
        tails: vec![],
        unread: vec![],
        removed: removed.to_vec(),
        issues: issues.to_vec(),
    }
}

/// The load holds: it does not install, it lists each block of `differ` unread, and it issued each read at most
/// twice.
fn holds(seen: &Seen, differ: &[u64], what: &str) {
    assert!(!seen.installs, "{what}: the load installs: {seen:?}");
    let listed = differ.iter().all(|lsn| seen.unread.contains(lsn));
    assert!(listed, "{what}: the blocks {differ:?} are unread: {seen:?}");
    let twice = seen.issues.iter().all(|issues| *issues <= 2);
    assert!(twice, "{what}: no read is issued a third time: {seen:?}");
}

/// The REMOVE of entry `50 + lsn`, sealed as block `lsn` with the sequence number the block's own record has.
fn fitting(journal: &Journal, lsn: u64) -> Vec<u8> {
    let record = Record::Remove {
        identity: identity_of(&journal.entries[50 + lsn as usize]),
        cause: Cause::Evict,
    };
    packed_at(block(lsn), [(lsn, &record)])[0].to_vec()
}

/// Blocks 0 and 2 return wrong bytes on their first issue and their bytes at rest on the second, beside block 1
/// damaged at rest.
#[test]
fn a_damaged_block_between_two_blocks_misread_once_holds() {
    let reads = [(0, 2), (2, 1)];
    let journal = Journal::of(&[Whole, Damaged, Whole]);
    let once = |lsn: u64, issue: usize| issue == 0 && lsn != 1;
    let load = journal.load(journal.decode(1), &reads, once);
    holds(&seen(&journal, load), &[0], "blocks 0 and 2 misread once");

    let journal = Journal::of(&[Whole; 3]);
    let load = journal.load(journal.decode(1), &reads, |_, _| false);
    assert_eq!(
        seen(&journal, load),
        whole(&[0, 1, 2], &[1, 1]),
        "control: three whole blocks read right apply every record"
    );
}

/// Block 1 is whole at rest, stands at the certified end and returns the same failing bytes on both issues of its
/// read. Where block 0 returned wrong bytes on its first issue the load holds. Where both reads of block 0 return
/// its bytes at rest, block 1 takes the tail's class and the load installs without its record.
#[test]
fn a_whole_block_misread_alike_twice_is_the_tail_where_every_other_block_read_alike() {
    let journal = Journal::of(&[Whole, Whole]);
    for (what, reads, right) in [
        ("both blocks in one read", &[(0, 2)][..], &[2][..]),
        (
            "each block in its own read",
            &[(0, 1), (1, 1)][..],
            &[1, 2][..],
        ),
    ] {
        let both = |lsn: u64, issue: usize| issue == 0 || (lsn == 1 && issue == 1);
        let load = journal.load(journal.decode(1), reads, both);
        let what_once = format!("{what}: block 0 misread once");
        holds(&seen(&journal, load), &[0], &what_once);

        let alone = |lsn: u64, issue: usize| lsn == 1 && issue < 2;
        let load = journal.load(journal.decode(1), reads, alone);
        let tail = Seen {
            tails: vec![1],
            ..whole(&[0], right)
        };
        assert_eq!(seen(&journal, load), tail, "{what}: block 0 read right");

        let load = journal.load(journal.decode(2), reads, alone);
        let below = Seen {
            installs: false,
            damage: vec![1],
            ..whole(&[0], right)
        };
        assert_eq!(
            seen(&journal, load),
            below,
            "{what}: below the certified end the block is damage"
        );

        let load = journal.load(journal.decode(1), reads, |_, _| false);
        let once = vec![1; reads.len()];
        assert_eq!(
            seen(&journal, load),
            whole(&[0, 1], &once),
            "{what}: control"
        );
    }
}

/// The last block returns wrong bytes on its first issue and its bytes at rest on the second: the load holds, and
/// a load of the same journal whose every read returns the bytes at rest installs every record.
#[test]
fn a_last_block_misread_once_holds_and_the_next_load_installs_every_record() {
    let journal = Journal::of(&[Whole, Whole]);
    for reads in [&[(0, 2)][..], &[(0, 1), (1, 1)][..]] {
        let once = |lsn: u64, issue: usize| lsn == 1 && issue == 0;
        let load = journal.load(journal.decode(1), reads, once);
        holds(&seen(&journal, load), &[1], &format!("{reads:?}"));

        let load = journal.load(journal.decode(1), reads, |_, _| false);
        let issues = vec![1; reads.len()];
        assert_eq!(
            seen(&journal, load),
            whole(&[0, 1], &issues),
            "{reads:?}: the next load"
        );
    }
}

/// A whole block of block 1's LSN and sequence number that holds the REMOVE of entry 51 opens as block 1 does.
/// Where the load reads block 1 twice and one read returns that image, it holds, at each certified end:
///
/// - `second`: block 1 fails its checks on its first issue and returns the image on its second.
/// - `repeated`: block 1 fails on its first issue and returns the image on every later issue.
/// - `beside`: block 1 returns the image on its first issue beside block 2 misread once, and its bytes at rest on
///   its second.
///
/// Where every block's first issue opens, the load reads each block once and installs the image's record.
#[test]
fn a_block_read_twice_that_opens_with_another_record_on_one_read_holds() {
    let journal = Journal::of(&[Whole; 3]);
    let other = fitting(&journal, 1);
    let failed = |lsn: u64| misread(&journal.rest[lsn as usize]);
    let reads = [(0, 1), (1, 2)];
    type Shown<'a> = &'a dyn Fn(u64, usize) -> Option<Vec<u8>>;
    let second: Shown = &|lsn, issue| match (lsn, issue) {
        (1, 0) => Some(failed(1)),
        (1, 1) => Some(other.clone()),
        _ => None,
    };
    let repeated: Shown = &|lsn, issue| match (lsn, issue) {
        (1, 0) => Some(failed(1)),
        (1, _) => Some(other.clone()),
        _ => None,
    };
    let beside: Shown = &|lsn, issue| match (lsn, issue) {
        (1, 0) => Some(other.clone()),
        (2, 0) => Some(failed(2)),
        _ => None,
    };
    let first: Shown = &|lsn, issue| (lsn == 1 && issue == 0).then(|| other.clone());
    for certified in 0..=3 {
        for (what, image) in [
            ("second", second),
            ("repeated", repeated),
            ("beside", beside),
        ] {
            let load = journal.load_images(journal.decode(certified), &reads, image);
            let what = format!("{what}, certified {certified}");
            holds(&seen(&journal, load), &[1], &what);
        }
        let load = journal.load_images(journal.decode(certified), &reads, first);
        assert_eq!(
            seen(&journal, load),
            whole(&[0, 2, 51], &[1, 1]),
            "the image on the one read of block 1, certified {certified}"
        );
        let load = journal.load(journal.decode(certified), &reads, |_, _| false);
        assert_eq!(
            seen(&journal, load),
            whole(&[0, 1, 2], &[1, 1]),
            "certified {certified}: control"
        );
    }
}

/// Data unit 2 of a slot fails its chunk check on its first read and opens on its second, with its own rows and
/// with the rows of another capture of the same identity: the two reads differ, so the unit is unread and the load
/// holds.
#[test]
fn a_slot_unit_that_fails_its_check_and_opens_on_its_second_read_is_unread() {
    let entries = entries(100);
    let later: Vec<CaptureEntry> = (entries.iter())
        .map(|entry| CaptureEntry {
            lifetime_ms: entry.lifetime_ms + 1,
            ..entry.clone()
        })
        .collect();
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    let others = encode(Crc32c::detect(), checkpoint(5), &later, u32::MAX).unwrap();
    assert!(units.len() >= 4 && others.len() == units.len());
    assert_ne!(units[2], others[2], "premise: the other capture's unit 2");
    for (what, second) in [("its own rows", &units[2]), ("other rows", &others[2])] {
        let mut decode = decode_over(units.len(), no_suffix(), &[]);
        land(&mut decode, 0, &units[..2]);
        land(&mut decode, 3, &units[3..]);
        land(&mut decode, 2, &[chunk_torn(&units[2])]);
        let again = Reread::Units { first: 2, count: 1 };
        assert_eq!(decode.take_reread(|_, _| true), Some(again), "{what}");
        land(&mut decode, 2, std::slice::from_ref(second));
        assert_eq!(decode.take_reread(|_, _| true), None, "{what}");
        assert!(decode.done(), "{what}");
        let load = decode.finish().expect("no helper failed");
        assert!(!load.installable(), "{what}: the load installs");
        let (damage, _) = damaged(load);
        assert_eq!(
            (&damage.failed[..], &damage.unread[..], damage.alarm()),
            (&[][..], &[2][..], LoadRefusal::Unreadable),
            "{what}"
        );
    }
}

/// The four images a read returns for a block: its bytes at rest, those bytes with every byte changed, a whole
/// block of its LSN with another record, and its bytes at rest with the last byte changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Image {
    Right,
    Wrong,
    Fitting,
    Torn,
}

/// Over every split of three whole blocks into reads and every first and second image of each block: where the
/// load installs, each block it read twice returned one image twice, and its records are those the first images
/// hold up to the first image that fails; where a block's two reads differ, the load holds; and no read is issued a
/// third time.
#[test]
fn a_load_installs_the_first_reads_records_or_holds_over_every_pair_of_reads_of_three_blocks() {
    use Image::{Fitting, Right, Torn, Wrong};
    let splits: [&[(u64, u64)]; 4] = [
        &[(0, 3)],
        &[(0, 1), (1, 2)],
        &[(0, 2), (2, 1)],
        &[(0, 1), (1, 1), (2, 1)],
    ];
    let journal = Journal::of(&[Whole; 3]);
    let bytes = |image: Image, lsn: u64| match image {
        Right => journal.rest[lsn as usize].clone(),
        Wrong => misread(&journal.rest[lsn as usize]),
        Fitting => fitting(&journal, lsn),
        Torn => {
            let mut torn = journal.rest[lsn as usize].clone();
            torn[UNIT_LEN - 1] ^= 1;
            torn
        }
    };
    let images: Vec<Vec<Vec<u8>>> = (0..3)
        .map(|lsn| {
            [Right, Wrong, Fitting, Torn]
                .map(|image| bytes(image, lsn))
                .to_vec()
        })
        .collect();
    let pairs: Vec<(usize, usize)> = (0..4).flat_map(|a| (0..4).map(move |b| (a, b))).collect();
    let (mut installed, mut held) = (0, 0);
    for (&zero, &one, &two) in pairs
        .iter()
        .flat_map(|a| pairs.iter().map(move |b| (a, b)))
        .flat_map(|(a, b)| pairs.iter().map(move |c| (a, b, c)))
    {
        let chosen = [zero, one, two];
        for reads in splits {
            let image = |lsn: u64, issue: usize| {
                let (first, second) = chosen[lsn as usize];
                let at = if issue == 0 { first } else { second };
                Some(images[lsn as usize][at].clone())
            };
            let seen = seen(
                &journal,
                journal.load_images(journal.decode(1), reads, image),
            );
            let what = format!("{chosen:?} in {reads:?}: {seen:?}");
            assert!(seen.issues.iter().all(|issues| *issues <= 2), "{what}");
            let twice = |lsn: u64| {
                let read = reads
                    .iter()
                    .position(|(first, count)| (*first..first + count).contains(&lsn));
                seen.issues[read.expect("a read holds each block")] >= 2
            };
            let differs =
                (0..3).any(|lsn| twice(lsn) && chosen[lsn as usize].0 != chosen[lsn as usize].1);
            if differs {
                assert!(!seen.installs, "{what}");
            }
            if seen.installs {
                // Images 0 and 2 open: the block's own record and the fitting block's.
                let opened = (0..3).take_while(|lsn| chosen[*lsn].0 % 2 == 0);
                let mut records: Vec<usize> = opened
                    .map(|lsn| if chosen[lsn].0 == 0 { lsn } else { 50 + lsn })
                    .collect();
                records.sort_unstable();
                assert_eq!(seen.removed, records, "{what}");
                installed += 1;
            } else {
                held += 1;
            }
        }
    }
    assert_eq!(installed + held, 4096 * 4);
    assert!(
        installed > 0 && held > 0,
        "{installed} loads install and {held} hold"
    );
}
