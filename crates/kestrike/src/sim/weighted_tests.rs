//! The weighted selection's odds: a class takes the part of the turns that
//! its kind's share sets, whatever its candidate count, each candidate of a
//! class an equal part of its class's turns, and a selection is fixed by
//! the shares, the root, the turn count and the runnable set. Through the
//! turn controller, the hook gives a class that part and leaves a tape that
//! replays without it.

use std::cell::RefCell;

use super::action::{ActionKind, Profile};
use super::choice::{CANDIDATE_LEN, Candidate, Chooser, Domain, Site};
use super::turn::{End, Hook, Limits, World, run_hooked};
use super::weighted::{CLASS, Shares, Weighted, pick};

/// The candidate of class `class` whose bytes past the class end in
/// `member`.
fn candidate(class: [u8; CLASS], member: u8) -> Candidate {
    let mut bytes = [0; CANDIDATE_LEN];
    bytes[..CLASS].copy_from_slice(&class);
    bytes[CANDIDATE_LEN - 1] = member;
    Candidate(bytes)
}

const POLL: [u8; CLASS] = [1, 2, 0, 0];
const READ: [u8; CLASS] = [1, 4, 0, 1];
const ISSUE: [u8; CLASS] = [1, 16, 0, 1];

/// One poll, three reads and thirty issues, in the candidates' order.
fn runnable() -> Vec<Candidate> {
    let mut out = vec![candidate(POLL, 0)];
    out.extend((0..3).map(|member| candidate(READ, member)));
    out.extend((0..30).map(|member| candidate(ISSUE, member)));
    assert!(out.is_sorted());
    out
}

/// Shares of `other` for every kind but `class`'s, which takes `share`.
fn shares(other: u32, class: [u8; CLASS], share: u32) -> Shares {
    Shares::new(other, &[([class[0], class[1]], share)])
}

/// The turns of `turns` that select the poll, a read and an issue of
/// [`runnable`] under `shares` and root 7.
fn counts(shares: &Shares, turns: u64) -> [u32; 3] {
    let runnable = runnable();
    let mut counts = [0; 3];
    for turn in 0..turns {
        let class = match pick(shares, 7, turn, &runnable).expect("a selection") {
            0 => 0,
            1..=3 => 1,
            _ => 2,
        };
        counts[class] += 1;
    }
    counts
}

/// A poll whose kind holds three shares beside two classes that hold one
/// each takes three fifths of 30,000 turns, 18,000 within 594, and each
/// other class a fifth, 6,000 within 485: seven standard deviations of the
/// binomial counts (85 and 69). Six shares beside two for every other kind
/// are the same odds. A draw that ignored the shares gives each class
/// 10,000, and one that gave an unlisted kind one share whatever `other`
/// says gives the poll 22,500 of the second form's turns.
#[test]
fn a_class_takes_the_part_of_the_turns_its_kind_s_share_sets() {
    for shares in [shares(1, POLL, 3), shares(2, POLL, 6)] {
        let counts = counts(&shares, 30_000);
        assert!((17_406..=18_594).contains(&counts[0]), "{counts:?}");
        for count in &counts[1..] {
            assert!((5_515..=6_485).contains(count), "{counts:?}");
        }
    }
}

/// Under equal shares a class of one candidate, a class of three and a
/// class of thirty each take a third of 30,000 turns, within 600 of
/// 10,000, over seven standard deviations (82). A selection drawn uniformly
/// among the 34 candidates gives the single poll 882 turns.
#[test]
fn equal_shares_draw_every_class_alike_whatever_its_candidate_count() {
    let counts = counts(&shares(1, POLL, 1), 30_000);
    for count in counts {
        assert!((9_400..=10_600).contains(&count), "{counts:?}");
    }
}

/// Each of a class's thirty candidates takes a thirtieth of the class's
/// selections: of 30,000 turns over that class and a class of one at equal
/// odds, 500 each, within 154, under seven standard deviations (22). A draw
/// that takes a class's first candidate gives the other twenty-nine none.
#[test]
fn each_candidate_of_a_class_takes_an_equal_share_of_its_class_s_turns() {
    let shares = shares(1, POLL, 1);
    let mut runnable = vec![candidate(POLL, 0)];
    runnable.extend((0..30).map(|member| candidate(ISSUE, member)));
    let mut turns = [0u32; 30];
    for turn in 0..30_000 {
        let index = pick(&shares, 11, turn, &runnable).expect("a selection");
        if index > 0 {
            turns[index - 1] += 1;
        }
    }
    for (member, count) in turns.into_iter().enumerate() {
        assert!((346..=654).contains(&count), "member {member}: {count}");
    }
}

/// The same shares, root, turn count and runnable set select the same
/// index; two roots part within sixty-four turns, and so do two turn counts
/// of one root and two values of the shares: a selection that ignored one
/// of them would repeat the other's indexes.
#[test]
fn a_selection_is_fixed_by_its_shares_its_root_and_its_turn_count() {
    let runnable = runnable();
    let of = |shares: &Shares, root: u64| -> Vec<usize> {
        (0..64)
            .map(|turn| pick(shares, root, turn, &runnable).expect("a selection"))
            .collect()
    };
    let (even, tilted) = (shares(1, POLL, 1), shares(1, POLL, 50));
    assert_eq!(of(&even, 3), of(&even, 3));
    assert_ne!(of(&even, 3), of(&even, 4));
    assert_ne!(of(&even, 3), of(&tilted, 3));
    assert!(of(&even, 3).windows(2).any(|pair| pair[0] != pair[1]));
}

/// Nothing runnable selects nothing, and one candidate selects itself at
/// every turn.
#[test]
fn an_empty_set_selects_nothing_and_a_single_candidate_itself() {
    let shares = shares(2, READ, 7);
    assert_eq!(pick(&shares, 1, 0, &[]), None);
    for turn in 0..16 {
        assert_eq!(pick(&shares, 1, turn, &[candidate(READ, 9)]), Some(0));
    }
}

/// A share of zero is refused, for a listed kind and for the others: it
/// would hold a runnable class back for a whole run. A kind listed twice is
/// refused as well, since it names two shares.
#[test]
fn a_share_of_zero_and_a_kind_listed_twice_are_refused() {
    for (other, share) in [(1, 0), (0, 1)] {
        let refused = std::panic::catch_unwind(|| shares(other, POLL, share));
        assert!(refused.is_err(), "other {other}, share {share}");
    }
    let twice = [([POLL[0], POLL[1]], 2), ([POLL[0], POLL[1]], 3)];
    assert!(std::panic::catch_unwind(|| Shares::new(1, &twice)).is_err());
}

const SITE: Site = Site {
    domain: Domain::Workload,
    actor: 0,
    site: 1,
};

/// A world that offers one poll and thirty issues at one instant until
/// `left` turns ran, and counts the polls it ran.
struct Crowd {
    left: u64,
    polls: u64,
}

impl World for Crowd {
    fn config(&self) -> Vec<u8> {
        Vec::new()
    }

    fn start(&self) -> u64 {
        0
    }

    fn advance(&mut self, _now: u64) {}

    fn runnable(&self, _now: u64) -> Vec<Candidate> {
        let mut out = vec![candidate(POLL, 0)];
        out.extend((0..30).map(|member| candidate(ISSUE, member)));
        out
    }

    fn next_due(&self, _now: u64) -> Option<u64> {
        None
    }

    fn apply(&mut self, event: Candidate, _now: u64) -> u64 {
        self.left -= 1;
        self.polls += u64::from(event.0[..CLASS] == POLL);
        self.polls
    }

    fn progress(&self) -> u64 {
        TURNS - self.left
    }

    fn done(&self) -> bool {
        self.left == 0
    }
}

/// Turns of one [`Crowd`] run, all at one instant.
const TURNS: u64 = 3_000;

const LIMITS: Limits = Limits {
    total: TURNS,
    same_time: TURNS,
    no_progress: TURNS,
};

/// Runs a [`Crowd`] from `chooser` through `hook` and returns the polls it
/// ran and the chooser's tape.
fn crowd(mut chooser: Chooser, hook: &mut impl Hook) -> (u64, Vec<u8>) {
    let incarnation = chooser.launch(SITE.actor);
    let chooser = RefCell::new(chooser);
    let profile = Profile {
        name: "crowd",
        declared: vec![ActionKind::Get],
        root: 5,
    };
    let mut world = Crowd {
        left: TURNS,
        polls: 0,
    };
    let report = run_hooked(
        &mut world,
        &profile,
        &chooser,
        (SITE, incarnation),
        LIMITS,
        hook,
    );
    assert_eq!((report.end, report.turn_count), (End::Done, TURNS));
    (world.polls, chooser.into_inner().finish().unwrap())
}

/// Through the turn controller, a poll whose kind holds three shares takes
/// three quarters of 3,000 turns that each offer it beside one class of thirty
/// issues, 2,250 within seven standard deviations (24), where the
/// controller's own selection gives it a thirty-first of them, 97, within
/// seven standard deviations (10). A hook that forced nothing gives the
/// poll the controller's share, and one that never counted a turn gives it
/// every turn or none. The forced selections are the tape's decisions: the
/// tape replays with no hook to the same count.
#[test]
fn the_hook_gives_a_class_its_share_through_the_controller_and_its_tape_replays_without_it() {
    let (drawn, _) = crowd(Chooser::record(5, &[SITE]), &mut ());
    assert!((29..=165).contains(&drawn), "{drawn}");
    let shares = shares(1, POLL, 3);
    let mut hook = Weighted::new(&shares, 5, ());
    let (polls, tape) = crowd(Chooser::record(5, &[SITE]), &mut hook);
    assert!((2_084..=2_416).contains(&polls), "{polls}");
    let (replayed, _) = crowd(Chooser::replay(&[SITE], tape), &mut ());
    assert_eq!(replayed, polls);
}
