//! Lottery selection tests: a class takes turns in proportion to its
//! tickets whatever its candidate count, the candidates of a class share
//! its turns equally, and a selection is fixed by its root and its turn
//! count.

use std::num::NonZeroU32;

use super::choice::{CANDIDATE_LEN, Candidate};
use super::lottery::{CLASS, pick};

/// Selections each share is counted over.
const DRAWS: u64 = 40_000;

/// The candidate `member` of the class whose first byte is `class`.
fn candidate(class: u8, member: u8) -> Candidate {
    let mut bytes = [0; CANDIDATE_LEN];
    bytes[0] = class;
    bytes[CANDIDATE_LEN - 1] = member;
    Candidate(bytes)
}

/// `count` candidates of `class`, in their total order.
fn members(class: u8, count: u8) -> Vec<Candidate> {
    (0..count).map(|member| candidate(class, member)).collect()
}

/// Class 1 holds three tickets and every other class one.
fn weighted(class: [u8; CLASS]) -> NonZeroU32 {
    NonZeroU32::new(if class[0] == 1 { 3 } else { 1 }).expect("a positive count")
}

/// How many of the selections of turn counts `0..DRAWS` under `root` fall
/// on each candidate of `runnable`.
fn counts(root: u64, runnable: &[Candidate]) -> Vec<u64> {
    let mut counts = vec![0; runnable.len()];
    for turns in 0..DRAWS {
        counts[pick(root, turns, runnable, weighted).expect("a runnable candidate")] += 1;
    }
    counts
}

/// Whether `count` of [`DRAWS`] selections lies within seven standard
/// deviations of the binomial count at probability `share.0 / share.1`:
/// `(count - DRAWS p)^2 <= 49 DRAWS p (1 - p)`, with both sides multiplied
/// by the denominator's square.
fn near(count: u64, share: (u64, u64)) -> bool {
    let (numerator, denominator) = share;
    let off = (count * denominator).abs_diff(DRAWS * numerator);
    off * off <= 49 * DRAWS * numerator * (denominator - numerator)
}

/// Class 1 holds three of the four tickets in play beside class 2, so it
/// takes three turns in four whether it offers one candidate beside thirty
/// or thirty beside one. A draw uniform among the candidates would give it
/// one turn in 31 or thirty in 31, and a draw uniform among the classes one
/// in two.
#[test]
fn a_class_takes_turns_by_its_tickets_whatever_its_candidate_count() {
    for (ones, twos) in [(1, 30), (30, 1)] {
        let runnable = [members(1, ones), members(2, twos)].concat();
        let counts = counts(41, &runnable);
        let first: u64 = counts[..usize::from(ones)].iter().sum();
        assert!(near(first, (3, 4)), "{ones} beside {twos}: {first}");
    }
}

/// Class 1 takes three turns in four, and each of its five candidates one
/// fifth of them. A selection of the class's first candidate would give
/// that one all of them.
#[test]
fn the_candidates_of_a_class_share_its_turns_equally() {
    let runnable = [members(1, 5), members(2, 1)].concat();
    let counts = counts(43, &runnable);
    for (member, &count) in counts[..5].iter().enumerate() {
        assert!(near(count, (3, 20)), "candidate {member}: {count}");
    }
}

/// One root and turn count select one candidate of one set, and the
/// selections of a thousand turn counts differ between two roots and take
/// more than one value under one root.
#[test]
fn a_selection_is_fixed_by_its_root_and_turn_count() {
    let runnable = [members(1, 8), members(2, 8)].concat();
    let selections = |root: u64| -> Vec<Option<usize>> {
        (0..1000)
            .map(|turns| pick(root, turns, &runnable, weighted))
            .collect()
    };
    let first = selections(7);
    assert_eq!(first, selections(7));
    assert_ne!(first, selections(8));
    assert!(first.iter().any(|selection| *selection != first[0]));
}

#[test]
fn an_empty_set_selects_nothing_and_a_lone_candidate_is_selected() {
    assert_eq!(pick(1, 0, &[], weighted), None);
    assert_eq!(pick(1, 0, &members(2, 1), weighted), Some(0));
}
