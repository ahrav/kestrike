//! A suffix's first hole at or above the certified end is the tail only when two reads of each later block of the
//! suffix return the same failing bytes.

use super::checkpoint::*;
use super::checkpoint_tests::{SESSION, canonical, settle, whole};
use super::confirm_read_tests::{Unit, chain_decode, chunk_torn, misread, removals, suffix_decode};
use super::delta_replay::Hole;
use super::{CaptureEntry, GuardedLoad};
use crate::failover::records::Suffix;

mod pair_histories;

/// The device's content of one block at rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rest {
    Whole,
    Damaged,
    Unwritten,
}

use Rest::{Damaged, Unwritten, Whole};

/// A suffix from LSN 0. Each written block holds the REMOVE of the entry its LSN indexes.
struct Journal {
    entries: Vec<CaptureEntry>,
    units: Vec<Unit>,
    rest: Vec<Vec<u8>>,
}

impl Journal {
    fn of(blocks: &[Rest]) -> Self {
        let (entries, units, written) = removals(blocks.len());
        let rest = blocks.iter().zip(&written).map(|(rest, unit)| match rest {
            Whole => unit.to_vec(),
            Damaged => chunk_torn(unit).to_vec(),
            Unwritten => vec![0; UNIT_LEN],
        });
        let rest = rest.collect();
        Self {
            entries,
            units,
            rest,
        }
    }

    /// `load` supplies all initial `(first LSN, block count)` reads before handling rereads and returns the load with
    /// issue counts in `reads` order. A block returns wrong bytes on each zero-based issue where `wrong(lsn, issue)`
    /// holds.
    fn load(
        &self,
        decode: SlotDecode,
        reads: &[(u64, u64)],
        wrong: impl Fn(u64, usize) -> bool,
    ) -> (SlotLoad, Vec<usize>) {
        let image =
            |lsn: u64, issue: usize| wrong(lsn, issue).then(|| misread(&self.rest[lsn as usize]));
        self.load_images(decode, reads, image)
    }

    /// [`load`](Self::load) where a block returns `image(lsn, issue)` on each zero-based issue that names bytes and
    /// its bytes at rest on every other issue.
    fn load_images(
        &self,
        mut decode: SlotDecode,
        reads: &[(u64, u64)],
        image: impl Fn(u64, usize) -> Option<Vec<u8>>,
    ) -> (SlotLoad, Vec<usize>) {
        let bytes = |(lsn, count): (u64, u64), issue: usize| -> Vec<u8> {
            let rest = |lsn: u64| self.rest[lsn as usize].clone();
            let blocks =
                (lsn..lsn + count).map(|lsn| image(lsn, issue).unwrap_or_else(|| rest(lsn)));
            blocks.flatten().collect()
        };
        for &(lsn, count) in reads {
            decode.blocks(lsn, count, bytes((lsn, count), 0));
        }
        settle(&mut decode, None);
        let mut issues = vec![1; reads.len()];
        while let Some(again) = decode.take_reread(|_, _| true) {
            let Reread::Blocks { lsn, count } = again else {
                panic!("the slot's units all open on their first read: {again:?}");
            };
            let at = reads.iter().position(|read| *read == (lsn, count));
            let at = at.unwrap_or_else(|| panic!("{again:?} is no read of the case"));
            decode.blocks(lsn, count, bytes((lsn, count), issues[at]));
            issues[at] += 1;
            settle(&mut decode, None);
        }
        assert!(decode.done());
        (decode.finish().expect("no helper failed"), issues)
    }

    fn decode(&self, certified: u64) -> SlotDecode {
        suffix_decode(&self.units, (certified, self.rest.len() as u64))
    }
}

fn holes(holes: &[Hole]) -> Vec<u64> {
    holes.iter().map(|hole| hole.lsn).collect()
}

fn holds(blocks: &[Rest], certified: u64, reads: &[(u64, u64)], once: &[u64], hole: u64) {
    let what = format!("{blocks:?} in {reads:?}, certified {certified}");
    let journal = Journal::of(blocks);
    let wrong = |lsn: u64, issue: usize| issue == 0 && once.contains(&lsn);
    let (load, issues) = journal.load(journal.decode(certified), reads, wrong);
    let report = &load.suffix;
    assert!(
        !load.installable(),
        "{what}: the load installs without a later whole block's REMOVE: {report:?}, issues {issues:?}"
    );
    assert_eq!(
        (&report.unread[..], &report.disputed[..], report.missed),
        (once, once, once.len() as u64),
        "{what}"
    );
    assert!(issues.iter().all(|&count| count <= 2), "{what}: {issues:?}");

    let (next, _) = journal.load(journal.decode(certified), reads, |_, _| false);
    let report = &next.suffix;
    assert_eq!(
        (holes(&report.damage), holes(&report.tails), &report.unread),
        (vec![hole], vec![], &vec![]),
        "{what}: the next load reads each block right"
    );
}

#[test]
fn a_damaged_last_block_of_a_read_holds_where_the_next_read_misreads_its_whole_block_once() {
    let blocks = [Whole, Damaged, Whole, Unwritten];
    for certified in [0, 1] {
        holds(&blocks, certified, &[(0, 2), (2, 2)], &[2], 1);
    }
}

#[test]
fn two_damaged_blocks_at_a_read_s_end_hold_where_the_next_read_misreads_its_whole_block_once() {
    let blocks = [Whole, Damaged, Damaged, Whole, Unwritten];
    for certified in [0, 1] {
        holds(&blocks, certified, &[(0, 3), (3, 2)], &[3], 1);
    }
}

#[test]
fn a_damaged_block_ahead_of_a_wholly_damaged_read_holds_where_the_read_behind_misreads_once() {
    let blocks = [Whole, Damaged, Damaged, Damaged, Whole, Unwritten];
    for certified in [0, 1] {
        holds(&blocks, certified, &[(0, 2), (2, 2), (4, 2)], &[4], 1);
    }
}

#[test]
fn an_acknowledged_block_at_the_suffix_s_recorded_end_misread_once_holds_the_load() {
    let blocks = [Whole, Damaged, Damaged, Damaged, Damaged, Whole];
    for certified in [0, 1] {
        holds(&blocks, certified, &[(0, 2), (2, 2), (4, 2)], &[5], 1);
    }
}

fn installs(journal: &Journal, load: SlotLoad, tails: &[u64], gone: &[u64], what: &str) {
    let report = &load.suffix;
    assert_eq!(
        (holes(&report.damage), holes(&report.tails)),
        (vec![], tails.to_vec()),
        "{what}"
    );
    assert!(load.installable(), "{what}: {report:?}");
    let entries = journal.entries.iter().enumerate();
    let kept = entries.filter(|(at, _)| !gone.contains(&(*at as u64)));
    let kept = kept.map(|(_, entry)| entry.clone()).collect();
    assert_eq!(
        whole(load),
        GuardedLoad::Warm(canonical(kept)),
        "{what}: each written block's REMOVE applies"
    );
}

#[test]
fn an_undamaged_journal_reads_the_tail_s_read_and_each_later_read_twice_over_one_replay() {
    let reads = [(0, 4), (4, 4), (8, 4)];
    for (what, written, expected) in [
        ("the tail in the middle of a read", 6, [1, 2, 2]),
        ("the tail on the last block of a read", 7, [1, 2, 2]),
        ("the tail on the first block of a read", 4, [1, 2, 2]),
        ("the tail in the suffix's last read", 9, [1, 1, 2]),
        ("the tail on the suffix's last block", 11, [1, 1, 2]),
        ("no tail", 12, [1, 1, 1]),
    ] {
        let blocks: Vec<Rest> = (0..12)
            .map(|lsn| if lsn < written { Whole } else { Unwritten })
            .collect();
        let journal = Journal::of(&blocks);
        REPLAYS.with(|replays| replays.set(0));
        let (load, issues) = journal.load(journal.decode(0), &reads, |_, _| false);
        assert_eq!(issues, expected, "{what}");
        assert_eq!(REPLAYS.with(std::cell::Cell::get), 1, "{what}");
        let tail: Vec<u64> = (written < 12).then_some(written).into_iter().collect();
        let gone: Vec<u64> = (0..written).collect();
        installs(&journal, load, &tail, &gone, what);
    }
}

#[test]
fn each_suffix_s_tail_asks_for_the_later_reads_of_its_own_suffix() {
    let suffix = |start: u64, certified: u64, end: u64| Suffix {
        session: SESSION,
        start,
        certified,
        end,
    };
    let ancestry = [suffix(0, 2, 4), suffix(4, 4, 10)];
    let reads = [(0, 2), (2, 2), (4, 2), (6, 2), (8, 2)];
    for (what, unwritten, expected, tails) in [
        (
            "the first suffix whole",
            vec![5, 6, 7, 8, 9],
            [1, 1, 2, 2, 2],
            vec![5],
        ),
        (
            "a tail in each suffix",
            vec![2, 3, 7, 8, 9],
            [1, 2, 1, 2, 2],
            vec![2, 7],
        ),
        (
            "a tail in the first suffix alone",
            vec![2, 3],
            [1, 2, 1, 1, 1],
            vec![2],
        ),
    ] {
        let rest = |lsn| {
            if unwritten.contains(&lsn) {
                Unwritten
            } else {
                Whole
            }
        };
        let journal = Journal::of(&(0..10).map(rest).collect::<Vec<_>>());
        let decode = chain_decode(&journal.units, &ancestry);
        let (load, issues) = journal.load(decode, &reads, |_, _| false);
        assert_eq!(issues, expected, "{what}");
        let gone: Vec<u64> = (0..10).filter(|lsn| !unwritten.contains(lsn)).collect();
        installs(&journal, load, &tails, &gone, what);
    }
}

fn choices<T: Copy>(values: &[T]) -> Vec<[T; 3]> {
    let pairs = values.iter().flat_map(|a| values.iter().map(|b| [*a, *b]));
    pairs
        .flat_map(|[a, b]| values.iter().map(move |c| [a, b, *c]))
        .collect()
}

fn reissued(reads: &[(u64, u64)], opens: &[bool], certified: u64) -> Vec<bool> {
    let hole = opens.iter().position(|opens| !opens);
    let shown = hole.and_then(|hole| (hole + 1..opens.len()).find(|&lsn| opens[lsn]));
    let above = hole.is_some_and(|hole| hole as u64 >= certified);
    let holds =
        |&(first, count): &(u64, u64), lsn: usize| (first..first + count).contains(&(lsn as u64));
    let again = |read: &(u64, u64)| match (hole, shown) {
        (None, _) => false,
        (Some(hole), Some(shown)) => holds(read, hole) || (above && holds(read, shown)),
        (Some(hole), None) => holds(read, hole) || (above && read.0 + read.1 > hole as u64 + 1),
    };
    reads.iter().map(again).collect()
}

#[test]
fn a_load_over_one_misread_a_block_installs_only_what_its_first_reads_give_over_every_split_of_three_blocks()
 {
    let splits: [&[(u64, u64)]; 4] = [
        &[(0, 3)],
        &[(0, 1), (1, 2)],
        &[(0, 2), (2, 1)],
        &[(0, 1), (1, 1), (2, 1)],
    ];
    let (mut rows, mut installed) = (0, 0);
    for blocks in choices(&[Whole, Damaged, Unwritten]) {
        let journal = Journal::of(&blocks);
        for wrong in choices(&[None, Some(0), Some(1)]) {
            for (certified, reads) in (0..=3).flat_map(|at| splits.map(|reads| (at, reads))) {
                let what =
                    format!("{blocks:?} in {reads:?}, wrong {wrong:?}, certified {certified}");
                let lie = |lsn: u64, issue: usize| wrong[lsn as usize] == Some(issue);
                let (load, issues) = journal.load(journal.decode(certified), reads, lie);
                let opens = |lsn: usize| blocks[lsn] == Whole && wrong[lsn] != Some(0);
                let twice = reissued(reads, &[opens(0), opens(1), opens(2)], certified);
                let expected: Vec<usize> =
                    twice.iter().map(|&again| 1 + usize::from(again)).collect();
                assert_eq!(issues, expected, "{what}: the issues of each read");
                let read = |lsn: usize| {
                    let held = |&(first, count): &(u64, u64)| {
                        (first..first + count).contains(&(lsn as u64))
                    };
                    reads.iter().position(held).expect("each block has a read")
                };
                let differs = |lsn: &usize| wrong[*lsn].is_some() && twice[read(*lsn)];
                let unread: Vec<u64> = (0..3).filter(differs).map(|lsn| lsn as u64).collect();
                let hole = (0..3).find(|&lsn| !opens(lsn));
                let damaged = hole.is_some_and(|at| (at as u64) < certified || (at..3).any(opens));
                let report = &load.suffix;
                assert_eq!(
                    (&report.unread, &report.disputed),
                    (&unread, &unread),
                    "{what}"
                );
                assert_eq!(load.installable(), unread.is_empty() && !damaged, "{what}");
                let hole: Vec<u64> = hole.map(|at| at as u64).into_iter().collect();
                let judged = match damaged {
                    true => (hole, vec![]),
                    false => (vec![], hole),
                };
                assert_eq!(
                    (holes(&report.damage), holes(&report.tails)),
                    judged,
                    "{what}: the first reads' judgment"
                );
                if load.installable() {
                    let gone: Vec<usize> = (0..3).filter(|&lsn| opens(lsn)).collect();
                    let kept = journal.entries.iter().enumerate();
                    let kept = kept.filter(|(at, _)| !gone.contains(at));
                    let kept = kept.map(|(_, entry)| entry.clone()).collect();
                    let warm = GuardedLoad::Warm(canonical(kept));
                    assert_eq!(whole(load), warm, "{what}: the records of the first reads");
                    installed += 1;
                }
                rows += 1;
            }
        }
    }
    assert_eq!(rows, 27 * 27 * 16);
    assert!(installed > 0, "some history installs");
}
