//! A certifies block 0 of its suffix and is lost with every block whole on the media. The device answers each of
//! C's reads of a suffix block by the count of that block's reads ([`Returned`]), and block 1, which holds the
//! row's [`Removal`], returns wrong bytes on two issues. C's load opens and installs without that removal:
//!
//! - Two issues return the same failing bytes: the replay takes block 1 for the tail.
//! - The first issue fails and the second returns a whole block with the REMOVE of [`OTHER`]'s entry: the replay
//!   applies that record, and [`OTHER`] answers `Missing`.
//!
//! An acknowledged INVALIDATE keeps its effect through the coverage: the conversion omits the captured entry, the
//! key answers `Missing`, and C's fencing covers the version and refuses its FILL before and after the load. A
//! REPLACE or an eviction's REMOVE is undone: the key serves its first publication.

use super::{
    AT_REST, Answer, BYSTANDER, COUNT, History, LATER, NAMED, OTHER, Removal, Returned, START,
    Tail, content, recovered_under, second,
};
use crate::storage::MetadataOutcome;

struct Row {
    what: &'static str,
    history: History,
    /// `issues[n]` counts the reads of block `START + n`.
    issues: &'static [usize],
    tails: u32,
    /// `lost` holds whether the load installs without the removal of block 1.
    lost: bool,
}

fn twice(lsn: u64, issue: usize) -> Returned {
    match (lsn, issue) {
        (0, 0) | (1, 0 | 1) => Returned::Misread,
        _ => Returned::Rest,
    }
}

fn twice_alone(lsn: u64, issue: usize) -> Returned {
    match (lsn, issue) {
        (1, 0 | 1) => Returned::Misread,
        _ => Returned::Rest,
    }
}

fn another(lsn: u64, issue: usize) -> Returned {
    match (lsn, issue) {
        (1, 0) => Returned::Misread,
        (1, 1) => Returned::Other,
        _ => Returned::Rest,
    }
}

/// Maintenance buffers of two units put blocks 0 and 1 in one read.
const TWO_UNITS: u32 = 8192;

fn rows() -> Vec<Row> {
    let two = History {
        certified: Some(1),
        ..AT_REST
    };
    let three = History { later: true, ..two };
    let row = |what, history, issues, tails, lost| Row {
        what,
        history,
        issues,
        tails,
        lost,
    };
    let (alike, alone, other) = (
        History {
            returned: twice,
            ..two
        },
        History {
            returned: twice_alone,
            ..two
        },
        History {
            returned: another,
            ..three
        },
    );
    let wide = |history: History| History {
        buffer: TWO_UNITS,
        ..history
    };
    vec![
        row("alike twice, a read a block", alike, &[2, 2], 1, true),
        row("alike twice, block 0 right", alone, &[1, 2], 1, true),
        row("alike twice, one read", wide(alike), &[2, 2], 1, true),
        row(
            "alike twice, one read, block 0 right",
            wide(alone),
            &[2, 2],
            1,
            true,
        ),
        row("another record", other, &[1, 2, 1], 0, true),
        row(
            "another record, blocks 0 and 1 in one read",
            wide(other),
            &[2, 2, 1],
            0,
            true,
        ),
        row("control, two blocks", two, &[1, 1], 0, false),
        row("control, three blocks", three, &[1, 1, 1], 0, false),
    ]
}

#[test]
fn a_removal_in_a_block_read_wrong_twice_is_left_out_and_revives_no_invalidated_key() {
    let mut failures = Vec::new();
    for removal in [Removal::Invalidated, Removal::Replaced, Removal::Evicted] {
        for row in rows() {
            let what = format!("{removal:?}, {}", row.what);
            let seen = recovered_under(removal, Tail::Whole, row.history);
            let blocks = if row.history.later { 3 } else { 2 };
            let sealed: Vec<u64> = (START..START + blocks).collect();
            assert!(
                seen.reserved && seen.sealed == sealed && seen.certified == Some(START + 1),
                "premise, {what}: the owner certified block 0 of its sealed blocks: {seen:?}"
            );
            assert!(
                seen.holes == [None, None] && seen.fenced,
                "premise, {what}: block 1 is whole on the media before and after the load, and C fenced every \
                 page: {seen:?}"
            );
            let covers = removal == Removal::Invalidated;
            let named = match (removal, row.lost) {
                (Removal::Invalidated, _) | (Removal::Evicted, false) => Answer::Missing,
                (Removal::Evicted | Removal::Replaced, true) => Answer::Bytes(content(NAMED)),
                (Removal::Replaced, false) => Answer::Bytes(second()),
            };
            let other =
                (0..2).any(|issue| (row.history.returned)(START + 1, issue) == Returned::Other);
            let answers: Vec<_> = (1..=COUNT)
                .map(|n| match n {
                    NAMED => (n, named.clone()),
                    BYSTANDER => (n, Answer::Missing),
                    LATER if row.history.later => (n, Answer::Missing),
                    OTHER if other => (n, Answer::Missing),
                    _ => (n, Answer::Bytes(content(n))),
                })
                .collect();
            let served = answers
                .iter()
                .filter(|(_, answer)| *answer != Answer::Missing);
            let load = (
                seen.outcome,
                seen.live,
                (seen.damage, seen.tails, seen.unread),
                (seen.omitted, seen.installed),
            );
            let wanted = (
                MetadataOutcome::Open,
                true,
                (0, row.tails, 0),
                (u64::from(covers && row.lost), served.count() as u64),
            );
            let fencing = (seen.covers, seen.admits, seen.late);
            if (load, &seen.issues[..], fencing, &seen.answers)
                != (
                    wanted,
                    row.issues,
                    (covers, !covers, (covers, !covers)),
                    &answers,
                )
            {
                failures.push(format!("{what}: {seen:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
