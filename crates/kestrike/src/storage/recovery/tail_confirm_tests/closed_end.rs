use super::super::checkpoint::*;
use super::super::checkpoint_tests::{SESSION, canonical, loaded, settle};
use super::super::confirm_read_tests::{chain_decode, misread};
use super::super::delta::BlockHole;
use super::{GuardedLoad, Journal, Rest, Unwritten, Whole, holes};
use crate::failover::records::Suffix;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Successor {
    OtherSession,
    SameSession,
    NoSuffix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Issue {
    AtRest,
    WrongBytes,
    FailedCommand,
}

const END: u64 = 1;
const BLOCKS: [Rest; 3] = [Whole, Whole, Unwritten];
const ONE_BLOCK_A_READ: [(u64, u64); 3] = [(0, 1), (1, 1), (2, 1)];
const BELOW_THE_END_AND_THE_FOLLOWER: [(u64, u64); 2] = [(0, 1), (2, 1)];

#[derive(Debug, PartialEq, Eq)]
struct Seen {
    installs: bool,
    /// The guard's load of the final entries in canonical order: warm, or cold with the verdict's refusal.
    load: GuardedLoad,
    /// The slot entries and the suffix entries the load withheld.
    withheld: (u64, usize),
    damage: Vec<u64>,
    tails: Vec<u64>,
    closed: Vec<u64>,
    unread: Vec<u64>,
    disputed: Vec<u64>,
    removed: Vec<usize>,
    issues: Vec<usize>,
}

fn load(
    successor: Successor,
    reads: &[(u64, u64)],
    issue: impl Fn((u64, u64), usize) -> Issue,
) -> Seen {
    let journal = Journal::of(&BLOCKS);
    let predecessor = Suffix {
        session: SESSION,
        start: 0,
        certified: END,
        end: 2,
    };
    let session = match successor {
        Successor::OtherSession => SESSION + 2,
        Successor::SameSession | Successor::NoSuffix => SESSION,
    };
    let follower = Suffix {
        session,
        start: 2,
        certified: 2,
        end: 3,
    };
    let ancestry = match successor {
        Successor::NoSuffix => vec![predecessor],
        Successor::OtherSession | Successor::SameSession => vec![predecessor, follower],
    };
    let recorded = ancestry.last().map_or(0, |last| last.end);
    let reads: Vec<(u64, u64)> = reads
        .iter()
        .copied()
        .filter(|read| read.0 < recorded)
        .collect();
    let mut decode = chain_decode(&journal.units, &ancestry);
    let bytes = |(lsn, count): (u64, u64), at: usize| -> Vec<u8> {
        let rest = (lsn..lsn + count).flat_map(|lsn| journal.rest[lsn as usize].clone());
        let rest: Vec<u8> = rest.collect();
        match issue((lsn, count), at) {
            Issue::AtRest => rest,
            Issue::WrongBytes => misread(&rest),
            Issue::FailedCommand => Vec::new(),
        }
    };
    for &(lsn, count) in &reads {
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
    assert!(
        decode.done(),
        "the decode is done behind the reads of the case"
    );
    let load = decode.finish().expect("no helper failed");
    assert_eq!(load.damage, None, "the slot decodes whole");
    let report = load.suffix.clone();
    let stops = report.tails.iter();
    let stops = stops.filter(|hole| hole.cause == BlockHole::Closed);
    let closed: Vec<u64> = stops.map(|hole| hole.lsn).collect();
    let installs = load.installable();
    let withheld = (load.slot_withheld, load.suffix.withheld as usize);
    let load = load.load();
    let kept = loaded(load.clone());
    let entries = journal.entries.iter().enumerate();
    let removed = entries.filter(|(_, entry)| !kept.contains(entry));
    Seen {
        installs,
        load,
        withheld,
        damage: holes(&report.damage),
        tails: holes(&report.tails),
        closed,
        unread: report.unread.clone(),
        disputed: report.disputed.clone(),
        removed: removed.map(|(at, _)| at).collect(),
        issues,
    }
}

/// The warm load of the journal's entries less the rows at `gone`, each the row a block's REMOVE names.
fn warm_without(gone: &[usize]) -> GuardedLoad {
    let entries = Journal::of(&BLOCKS).entries.into_iter().enumerate();
    let kept = entries.filter(|(at, _)| !gone.contains(at));
    GuardedLoad::Warm(canonical(kept.map(|(_, entry)| entry).collect()))
}

/// What the load shows where the block at the end does not count: the record of block 0 alone applies.
fn opens_without_the_block(issues: &[usize]) -> Seen {
    Seen {
        installs: true,
        load: warm_without(&[0]),
        withheld: (0, 0),
        damage: vec![],
        tails: vec![1, 2],
        closed: vec![1],
        unread: vec![],
        disputed: vec![],
        removed: vec![0],
        issues: issues.to_vec(),
    }
}

fn at_the_end(first: Issue) -> impl Fn((u64, u64), usize) -> Issue {
    move |read, at| match (read, at) {
        ((1, 1), 0) => first,
        _ => Issue::AtRest,
    }
}

fn below_the_end(first: Issue) -> impl Fn((u64, u64), usize) -> Issue {
    move |read, at| match (read, at) {
        ((0, 1), 0) => first,
        _ => Issue::AtRest,
    }
}

#[test]
fn the_decode_of_a_closed_suffix_counts_the_removal_of_the_whole_block_at_its_end_by_one_read() {
    let seen = load(Successor::OtherSession, &ONE_BLOCK_A_READ, |_, _| {
        Issue::AtRest
    });
    let counted = Seen {
        load: warm_without(&[0, 1]),
        removed: vec![0, 1],
        ..opens_without_the_block(&[1, 1, 2])
    };
    assert_eq!(
        seen, counted,
        "the decode asks once for the block at the end, counts its REMOVE beside the record below the end, keeps \
         the stop at the end and installs"
    );
}

#[test]
fn a_block_at_a_closed_end_that_no_read_returns_or_that_reads_wrong_is_read_once_and_holds_no_load()
{
    for first in [Issue::FailedCommand, Issue::WrongBytes] {
        let seen = load(
            Successor::OtherSession,
            &ONE_BLOCK_A_READ,
            at_the_end(first),
        );
        assert_eq!(
            seen,
            opens_without_the_block(&[1, 1, 2]),
            "{first:?}: the block is the suffix's unwritten end: it is read once, stands in no count and the load \
             installs without its record"
        );
    }
}

#[test]
fn a_block_just_below_a_closed_end_holds_unreadable_or_disputed_with_its_cause() {
    let reads = ONE_BLOCK_A_READ;
    let failed = load(
        Successor::OtherSession,
        &reads,
        below_the_end(Issue::FailedCommand),
    );
    assert_eq!(
        (
            failed.installs,
            &failed.damage,
            &failed.unread,
            &failed.disputed,
            &failed.closed
        ),
        (false, &vec![0], &vec![0], &vec![], &vec![]),
        "an unreadable block below the end is unread damage and holds the load: {failed:?}"
    );
    let disputed = load(
        Successor::OtherSession,
        &reads,
        below_the_end(Issue::WrongBytes),
    );
    assert_eq!(
        (
            disputed.installs,
            &disputed.damage,
            &disputed.unread,
            &disputed.disputed,
            disputed.issues[0]
        ),
        (false, &vec![0], &vec![0], &vec![0], 2),
        "a block below the end that fails once keeps its confirming read, and the two images hold the load: \
         {disputed:?}"
    );
}

#[test]
fn a_block_at_the_end_keeps_the_open_tails_rule_with_no_successor_of_another_session() {
    for successor in [Successor::SameSession, Successor::NoSuffix] {
        let whole = load(successor, &ONE_BLOCK_A_READ, |_, _| Issue::AtRest);
        assert_eq!(
            (whole.installs, &whole.removed, &whole.closed),
            (true, &vec![0, 1], &vec![]),
            "{successor:?}: a whole block at the end applies its record: {whole:?}"
        );
        assert_eq!(
            (&whole.load, whole.withheld),
            (&warm_without(&[0, 1]), (0, 0)),
            "{successor:?}: the guard admits the entries both blocks leave and the load withholds none"
        );
        let failed = load(
            successor,
            &ONE_BLOCK_A_READ,
            at_the_end(Issue::FailedCommand),
        );
        assert_eq!(
            (failed.installs, &failed.unread, &failed.closed),
            (false, &vec![1], &vec![]),
            "{successor:?}: an unreadable block at the end is unread and holds the load: {failed:?}"
        );
        let disputed = load(successor, &ONE_BLOCK_A_READ, at_the_end(Issue::WrongBytes));
        assert_eq!(
            (
                disputed.installs,
                &disputed.unread,
                &disputed.disputed,
                disputed.issues[1]
            ),
            (false, &vec![1], &vec![1], 2),
            "{successor:?}: a block at the end that fails once is read again, and the two images hold the \
             load: {disputed:?}"
        );
    }
}

#[test]
fn the_decode_of_a_closed_suffix_waits_on_the_block_at_its_end() {
    let without = || {
        let reads = BELOW_THE_END_AND_THE_FOLLOWER;
        _ = load(Successor::OtherSession, &reads, |_, _| Issue::AtRest);
    };
    let failed = crate::sim::unwind::caught(without);
    let failed = failed.expect_err("the decode is done with no read of the block at the end");
    assert!(
        failed.contains("the decode is done behind the reads of the case"),
        "the decode waits on the block at the end, which no read of the case holds: {failed}"
    );
}
