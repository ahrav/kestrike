//! The confirm rule holds a load's report to the bytes at rest while each block returns wrong bytes on at most one
//! issue. Past that bound, two reads that return the same failing bytes give the block its class, and a block loads
//! from the latest read that opens it. Block `n` of a [`Journal`] holds the REMOVE of entry `n`, so each case names
//! the applied records by the entries the load leaves out.

use super::super::checkpoint::*;
use super::super::checkpoint_tests::loaded;
use super::super::delta::{Cause, Record, identity_of};
use super::super::delta_tests::{block, packed_at};
use super::{Damaged, Journal, Whole, holes, misread};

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

/// Each block returns wrong bytes on at most one issue, so the report matches the bytes at rest: block 1 is damage
/// because block 2 passes its checks on its second read.
#[test]
fn a_damaged_block_between_two_blocks_misread_once_is_damage_and_the_load_does_not_install() {
    let reads = [(0, 2), (2, 1)];
    let journal = Journal::of(&[Whole, Damaged, Whole]);
    let once = |lsn: u64, issue: usize| issue == 0 && lsn != 1;
    let load = journal.load(journal.decode(1), &reads, once);
    let damaged = Seen {
        installs: false,
        damage: vec![1],
        issues: vec![2, 2],
        ..whole(&[0, 2], &[])
    };
    assert_eq!(seen(&journal, load), damaged);

    let journal = Journal::of(&[Whole; 3]);
    let load = journal.load(journal.decode(1), &reads, |_, _| false);
    assert_eq!(
        seen(&journal, load),
        whole(&[0, 1, 2], &[1, 1]),
        "control: three whole blocks read right apply every record"
    );
}

/// Block 1 is whole at rest and stands at the certified end. Both issues of its read return the same failing
/// bytes, so the block takes the tail's class and the load installs without its record.
#[test]
fn a_whole_block_at_the_certified_end_misread_alike_twice_is_the_tail_and_its_record_is_left_out() {
    let journal = Journal::of(&[Whole, Whole]);
    for (what, reads, right) in [
        ("both blocks in one read", &[(0, 2)][..], &[2][..]),
        (
            "each block in its own read",
            &[(0, 1), (1, 1)][..],
            &[1, 2][..],
        ),
    ] {
        let twice = vec![2; reads.len()];
        let tail = |issues: &[usize]| Seen {
            tails: vec![1],
            ..whole(&[0], issues)
        };
        let both = |lsn: u64, issue: usize| issue == 0 || (lsn == 1 && issue == 1);
        let load = journal.load(journal.decode(1), reads, both);
        assert_eq!(
            seen(&journal, load),
            tail(&twice),
            "{what}: block 0 misread once"
        );

        let alone = |lsn: u64, issue: usize| lsn == 1 && issue < 2;
        let load = journal.load(journal.decode(1), reads, alone);
        assert_eq!(
            seen(&journal, load),
            tail(right),
            "{what}: block 0 read right"
        );

        let load = journal.load(journal.decode(2), reads, both);
        let below = Seen {
            installs: false,
            damage: vec![1],
            ..whole(&[0], &twice)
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

/// A whole block of block 1's LSN and sequence number that holds the REMOVE of entry 50 opens as block 1 does. The
/// load installs that record and keeps entry 1, at each certified end, in each history:
///
/// - `second`: block 1 fails its checks on its first issue and returns the image on its second.
/// - `repeated`: block 1 fails on its first issue and returns the image on every later issue.
/// - `first`: block 1 returns the image on its first issue, and the load reads each block once.
#[test]
fn a_read_that_opens_a_block_with_another_record_of_its_place_installs_that_record() {
    let journal = Journal::of(&[Whole; 3]);
    let record = Record::Remove {
        identity: identity_of(&journal.entries[50]),
        cause: Cause::Evict,
    };
    let other = packed_at(block(1), [(1, &record)])[0].to_vec();
    let failed = misread(&journal.rest[1]);
    let reads = [(0, 1), (1, 2)];
    type Image<'a> = &'a dyn Fn(usize) -> Option<Vec<u8>>;
    let second: Image = &|issue| {
        [Some(failed.clone()), Some(other.clone())]
            .into_iter()
            .nth(issue)?
    };
    let repeated: Image = &|issue| {
        Some(if issue == 0 {
            failed.clone()
        } else {
            other.clone()
        })
    };
    let first: Image = &|issue| (issue == 0).then(|| other.clone());
    for certified in 0..=3 {
        for (what, image, issues) in [
            ("second", second, [1, 2]),
            ("repeated", repeated, [1, 2]),
            ("first", first, [1, 1]),
        ] {
            let image = |lsn: u64, issue: usize| image(issue).filter(|_| lsn == 1);
            let load = journal.load_images(journal.decode(certified), &reads, image);
            assert_eq!(
                seen(&journal, load),
                whole(&[0, 2, 50], &issues),
                "{what}, certified {certified}"
            );
        }
        let load = journal.load(journal.decode(certified), &reads, |_, _| false);
        assert_eq!(
            seen(&journal, load),
            whole(&[0, 1, 2], &[1, 1]),
            "certified {certified}: control"
        );
    }
}
