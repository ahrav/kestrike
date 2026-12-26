//! A certifies block 0 of its suffix and is lost with every block whole on the media. The device answers each of
//! C's reads of a suffix block by the count of that block's reads ([`Returned`]). Block 1 holds the row's
//! [`Removal`].
//!
//! - Where a block that C's load read twice returned two different images, the load holds: the attach ends
//!   `Unloadable(Unreadable)`, nothing installs, the record's manifest stays, and no block is read a third time.
//! - Where block 1 returns the same failing bytes twice and every other block read alike, the replay takes it for
//!   the tail and the load installs without the removal. An acknowledged INVALIDATE keeps its effect through the
//!   coverage: the conversion omits the captured entry, the key answers `Missing`, and C's fencing covers the
//!   version and refuses its FILL before and after the load. A REPLACE or an eviction's REMOVE is undone: the key
//!   serves its first publication.
//! - Where block 1's one read returns a whole block with the REMOVE of [`OTHER`]'s entry, the replay applies that
//!   record, and [`OTHER`] answers `Missing`.

use super::{
    AT_REST, Answer, BYSTANDER, COUNT, History, LATER, NAMED, OTHER, Removal, Returned, START,
    Seen, Tail, content, recovered_under, second,
};
use crate::storage::{LoadRefusal, MetadataOutcome};

/// How a row's load ends.
#[derive(Clone, Copy)]
enum End {
    /// The load holds.
    Held,
    /// The load opens with `tails` tails; `lost` holds whether it installs without the removal of block 1.
    Opens { tails: u32, lost: bool },
}

struct Row {
    what: &'static str,
    history: History,
    /// `issues[n]` counts the reads of block `START + n` of a load that opens.
    issues: &'static [usize],
    end: End,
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

fn once(lsn: u64, issue: usize) -> Returned {
    match (lsn, issue) {
        (1, 0) => Returned::Misread,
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

fn another_repeated(lsn: u64, issue: usize) -> Returned {
    match (lsn, issue) {
        (1, 0) => Returned::Misread,
        (1, _) => Returned::Other,
        _ => Returned::Rest,
    }
}

fn another_beside(lsn: u64, issue: usize) -> Returned {
    match (lsn, issue) {
        (0, 0) => Returned::Misread,
        (1, 0) => Returned::Other,
        _ => Returned::Rest,
    }
}

fn another_first(lsn: u64, issue: usize) -> Returned {
    match (lsn, issue) {
        (1, 0) => Returned::Other,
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
    let of = |history: History, returned: fn(u64, usize) -> Returned, buffer: u32| History {
        returned,
        buffer,
        ..history
    };
    let row = |what, history, issues, end| Row {
        what,
        history,
        issues,
        end,
    };
    let tail = End::Opens {
        tails: 1,
        lost: true,
    };
    let other = End::Opens {
        tails: 0,
        lost: true,
    };
    let whole = End::Opens {
        tails: 0,
        lost: false,
    };
    vec![
        row(
            "alike twice, block 0 misread once",
            of(two, twice, 0),
            &[],
            End::Held,
        ),
        row(
            "alike twice, block 0 right",
            of(two, twice_alone, 0),
            &[1, 2],
            tail,
        ),
        row(
            "alike twice, one read, block 0 misread once",
            of(two, twice, TWO_UNITS),
            &[],
            End::Held,
        ),
        row(
            "alike twice, one read, block 0 right",
            of(two, twice_alone, TWO_UNITS),
            &[2, 2],
            tail,
        ),
        row(
            "the last block misread once",
            of(two, once, 0),
            &[],
            End::Held,
        ),
        row(
            "another record on the second read",
            of(three, another, 0),
            &[],
            End::Held,
        ),
        row(
            "another record on every later read",
            of(three, another_repeated, 0),
            &[],
            End::Held,
        ),
        row(
            "another record on the second read, one read",
            of(three, another, TWO_UNITS),
            &[],
            End::Held,
        ),
        row(
            "another record beside a block misread once",
            of(three, another_beside, TWO_UNITS),
            &[],
            End::Held,
        ),
        row(
            "another record on the one read",
            of(three, another_first, 0),
            &[1, 1, 1],
            other,
        ),
        row("control, two blocks", two, &[1, 1], whole),
        row("control, three blocks", three, &[1, 1, 1], whole),
    ]
}

#[test]
fn a_block_read_twice_with_two_images_holds_and_a_block_misread_alike_revives_no_invalidated_key() {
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
            let fencing = (seen.covers, seen.admits, seen.late);
            let fenced = fencing == (covers, !covers, (covers, !covers));
            let twice = seen.issues.iter().all(|issues| *issues <= 2);
            // The answers of a load that opened, and the entries it installed: `lost` holds whether it installed
            // without the removal of block 1, and `other` whether it applied the REMOVE of `OTHER`'s entry.
            let answers = |lost: bool, other: bool| {
                let named = match (removal, lost) {
                    (Removal::Invalidated, _) | (Removal::Evicted, false) => Answer::Missing,
                    (Removal::Evicted | Removal::Replaced, true) => Answer::Bytes(content(NAMED)),
                    (Removal::Replaced, false) => Answer::Bytes(second()),
                };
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
                let installed = served.count() as u64;
                (answers, installed)
            };
            let opened = |seen: &Seen, tails: u32, (lost, other): (bool, bool)| {
                let (answers, installed) = answers(lost, other);
                let load = (
                    seen.outcome,
                    seen.live,
                    (seen.damage, seen.tails, seen.unread),
                    (seen.omitted, seen.installed),
                );
                let wanted = (
                    MetadataOutcome::Open,
                    true,
                    (0, tails, 0),
                    (u64::from(covers && lost), installed),
                );
                load == wanted && seen.answers == answers && seen.next.is_none()
            };
            let passes = match row.end {
                End::Held => {
                    let held = seen.outcome == MetadataOutcome::Unloadable(LoadRefusal::Unreadable)
                        && !seen.live
                        && seen.answers.is_empty()
                        && seen.unread > 0
                        && (seen.omitted, seen.installed) == (0, 0);
                    let next = seen.next.as_deref();
                    let served = next.is_some_and(|next| {
                        opened(next, 0, (false, false))
                            && next.issues.iter().all(|issues| *issues == 1)
                    });
                    held && seen.named && twice && served
                }
                End::Opens { tails, lost } => {
                    let other = (row.history.returned)(START + 1, 0) == Returned::Other;
                    opened(&seen, tails, (lost, other)) && seen.issues == row.issues
                }
            };
            if !(passes && fenced) {
                failures.push(format!("{what}: {seen:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
