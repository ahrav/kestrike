//! Each test drives `pending::walk` on one thread over a set whose members lie in summary groups
//! 0, 1, 5 and 6 of seven, so groups 2, 3 and 4 are consecutive empty summary words. The levels
//! are this file's `Reads`, which logs every summary and bitmap word the walk reads; the funds are
//! `pending::Counted`, which counts the probes it approves. Every test requires that
//! each approved probe covers one individual word read or up to `SCAN_WORDS` scanned words.

use std::ops::Range;

use super::pending::{Counted, Every, GROUP_SLOTS, Levels, SCAN_WORDS, Walked, walk};

/// Six summary groups and a partial seventh.
const SLOTS: usize = 6 * GROUP_SLOTS + 700;

/// The members, in order: four bitmap words of group 0, two of group 1, one of group 5 and one
/// of group 6. Groups 2, 3 and 4 hold none.
const MEMBERS: [usize; 10] = [
    3,
    4,
    63,
    64,
    200,
    GROUP_SLOTS - 1,
    GROUP_SLOTS,
    GROUP_SLOTS + 64 * 5 + 1,
    5 * GROUP_SLOTS + 130,
    6 * GROUP_SLOTS + 699,
];

const NEEDED: usize = 13;

const READ: usize = 15;

/// One word a walk read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    /// A summary word the walk read as it entered the group.
    Summary(usize),
    /// A summary word the scan after an empty summary word examined.
    Scanned(usize),
    /// A bitmap word.
    Word(usize),
}

/// The two levels of `MEMBERS` and every word a walk read from them, in order.
struct Reads {
    bits: Vec<u64>,
    summary: Vec<u64>,
    read: Vec<Read>,
}

impl Reads {
    fn new() -> Self {
        let mut bits = vec![0u64; SLOTS.div_ceil(64)];
        let mut summary = vec![0u64; bits.len().div_ceil(64)];
        for slot in MEMBERS {
            bits[slot / 64] |= 1 << (slot % 64);
            summary[slot / 64 / 64] |= 1 << (slot / 64 % 64);
        }
        Self {
            bits,
            summary,
            read: Vec::new(),
        }
    }
}

impl Levels for Reads {
    fn summary(&mut self, group: usize) -> u64 {
        self.read.push(Read::Summary(group));
        self.summary[group]
    }

    fn word(&mut self, word: usize) -> u64 {
        self.read.push(Read::Word(word));
        self.bits[word]
    }

    /// Reads the words of `groups` one at a time and stops on the first marked one, so the log
    /// holds exactly the words `Funds` has the walk charge.
    fn first_marked(&mut self, groups: Range<usize>) -> Option<(usize, u64)> {
        for group in groups {
            self.read.push(Read::Scanned(group));
            if self.summary[group] != 0 {
                return Some((group, self.summary[group]));
            }
        }
        None
    }
}

/// What one walk did.
#[derive(Debug)]
struct Seen {
    walked: Walked,
    /// The members the walk visited, in the order it visited them.
    visited: Vec<usize>,
    /// The words the walk read, in order.
    read: Vec<Read>,
    /// The probes the funds approved.
    approved: usize,
}

/// Walks `start..SLOTS` of a fresh copy of the levels with `funds`, visiting every member.
fn walked(start: usize, mut funds: Counted) -> Seen {
    let mut levels = Reads::new();
    let mut visited = Vec::new();
    let walked = walk(
        &mut Every {
            levels: &mut levels,
            funds: &mut funds,
            decide: |slot| {
                visited.push(slot);
                true
            },
        },
        start,
        SLOTS,
    );
    Seen {
        walked,
        visited,
        read: levels.read,
        approved: funds.probes,
    }
}

/// Each read the walk made is one the funds approved.
fn every_read_was_funded(seen: &Seen, when: &str) {
    let scanned = seen
        .read
        .iter()
        .filter(|read| matches!(read, Read::Scanned(_)))
        .count();
    let alone = seen.read.len() - scanned;
    assert!(
        alone + scanned.div_ceil(SCAN_WORDS) <= seen.approved,
        "{when}: the walk read {alone} words alone and {scanned} in scans of {SCAN_WORDS} words a probe on \
         {} approved probes: {:?}",
        seen.approved,
        seen.read
    );
}

/// Where a walk from slot 0 with `allowance` probes stops, worked out by hand from `MEMBERS`.
fn stop(allowance: usize) -> Walked {
    let g = GROUP_SLOTS;
    match allowance {
        // Summary 0 is unfunded, then bitmap word 0.
        0 | 1 => Walked::Short(0),
        // In front of bitmap words 1, 3 and 63 of group 0.
        2 => Walked::Short(64),
        3 => Walked::Short(3 * 64),
        4 => Walked::Short(63 * 64),
        // Summary 1 is unfunded, then bitmap word 64.
        5 | 6 => Walked::Short(g),
        // In front of bitmap word 69.
        7 => Walked::Short(g + 5 * 64),
        // Summary 2 is unfunded.
        8 => Walked::Short(2 * g),
        9 => Walked::Short(3 * g),
        10 => Walked::Short(5 * g + 2 * 64),
        11 => Walked::Short(6 * g),
        12 => Walked::Short(6 * g + 10 * 64),
        _ => Walked::Clear,
    }
}

/// The sibling without a refusal: funds that approve every probe. The walk visits every member
/// in order and reads fifteen words for thirteen probes: one probe covers summaries 3, 4, and 5.
#[test]
fn an_unbounded_walk_reads_only_words_its_funds_approved() {
    let seen = walked(0, Counted::unbounded());
    assert_eq!(seen.walked, Walked::Clear);
    assert_eq!(seen.visited, MEMBERS);
    assert_eq!(
        seen.read,
        [
            Read::Summary(0),
            Read::Word(0),
            Read::Word(1),
            Read::Word(3),
            Read::Word(63),
            Read::Summary(1),
            Read::Word(64),
            Read::Word(69),
            Read::Summary(2),
            Read::Scanned(3),
            Read::Scanned(4),
            Read::Scanned(5),
            Read::Word(5 * 64 + 2),
            Read::Summary(6),
            Read::Word(6 * 64 + 10),
        ],
        "premise: the reads of the unbounded walk are the ones counted by hand"
    );
    assert_eq!(seen.read.len(), READ);
    every_read_was_funded(&seen, "unbounded funds");
    assert_eq!(
        seen.approved, NEEDED,
        "twelve words read alone and one probe for the three scanned summaries 3, 4 and 5; the wrong form \
         charges each scanned word a probe and approves fifteen"
    );
}

/// Every allowance from zero up to the unbounded walk's probe count.
/// A walk the funds stop reports `Short(at)` with its whole allowance
/// charged and every member below `at` visited, and a second walk from `at` visits the members
/// the first did not, so the two together visit exactly the members of the unbounded walk, in
/// order.
#[test]
fn every_allowance_reads_within_its_probes_and_a_short_walk_resumes_where_it_stopped() {
    let unbounded = walked(0, Counted::unbounded());
    assert_eq!(
        (unbounded.walked, unbounded.read.len(), unbounded.approved),
        (Walked::Clear, READ, NEEDED),
        "premise: the unbounded walk makes the reads and the probes counted by hand"
    );
    assert_eq!(unbounded.visited, MEMBERS);

    for allowance in 0..=NEEDED {
        let first = walked(0, Counted::new(allowance));
        let when = format!("allowance {allowance}");
        every_read_was_funded(&first, &when);
        assert_eq!(first.walked, stop(allowance), "{when}: {first:?}");
        let Walked::Short(at) = first.walked else {
            assert_eq!(
                allowance, NEEDED,
                "{when}: only the full allowance ends the walk"
            );
            assert_eq!(first.visited, MEMBERS, "{when}");
            continue;
        };
        assert_eq!(
            first.approved, allowance,
            "{when}: a walk the funds stop has its whole allowance charged"
        );
        let below: Vec<usize> = MEMBERS.iter().copied().filter(|&slot| slot < at).collect();
        assert_eq!(
            first.visited, below,
            "{when}: every member below {at}, and no other, was visited"
        );

        let second = walked(at, Counted::unbounded());
        every_read_was_funded(&second, &format!("{when}, resumed at {at}"));
        assert_eq!(second.walked, Walked::Clear, "{when}, resumed at {at}");
        let both: Vec<usize> = first
            .visited
            .iter()
            .chain(&second.visited)
            .copied()
            .collect();
        assert_eq!(
            both, unbounded.visited,
            "{when}, resumed at {at}: the two walks visit the unbounded walk's members, in order"
        );
    }
}

/// One allowance that ends in front of a marked bitmap word: four probes pay for summary 0 and
/// bitmap words 0, 1 and 3, so the walk stops in front of bitmap word 63 with that word unread
/// and its member unvisited.
#[test]
fn an_allowance_that_ends_in_front_of_a_marked_word_leaves_the_word_unread() {
    let seen = walked(0, Counted::new(4));
    every_read_was_funded(&seen, "allowance 4");
    assert_eq!(
        seen.read,
        [
            Read::Summary(0),
            Read::Word(0),
            Read::Word(1),
            Read::Word(3)
        ],
        "the walk asks before it reads bitmap word 63, and the funds refuse"
    );
    assert_eq!(seen.walked, Walked::Short(63 * 64));
    assert_eq!(seen.approved, 4);
    assert_eq!(seen.visited, [3, 4, 63, 64, 200]);
}

#[test]
fn one_probe_funds_the_scan_of_three_summary_words_and_none_funds_no_read_of_it() {
    let unfunded = walked(0, Counted::new(9));
    every_read_was_funded(&unfunded, "allowance 9");
    assert_eq!(
        unfunded.read[8..],
        [Read::Summary(2)],
        "nine probes pay for the reads up to summary 2, and the scan reads no word"
    );
    assert_eq!(unfunded.walked, Walked::Short(3 * GROUP_SLOTS));
    assert_eq!(unfunded.approved, 9);

    let seen = walked(0, Counted::new(10));
    every_read_was_funded(&seen, "allowance 10");
    assert_eq!(
        seen.read[8..],
        [
            Read::Summary(2),
            Read::Scanned(3),
            Read::Scanned(4),
            Read::Scanned(5)
        ],
        "the tenth probe pays for the scan's three words; the wrong form reads summary 3 alone on it"
    );
    assert_eq!(seen.walked, Walked::Short(5 * GROUP_SLOTS + 2 * 64));
    assert_eq!(seen.approved, 10);
    assert_eq!(seen.visited, MEMBERS[..8]);
}
