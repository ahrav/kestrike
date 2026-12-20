//! The two-stage selection's shares: each runnable class takes an equal
//! share of the turns whatever its candidate count, each candidate of a
//! class an equal share of its class's turns, and a selection is fixed by
//! its root, its turn count and the runnable set. Through the turn
//! controller, the hook gives a class that share and leaves a tape that
//! replays without it.

use std::cell::RefCell;

use super::action::{ActionKind, Profile};
use super::choice::{CANDIDATE_LEN, Candidate, Chooser, Domain, Site};
use super::stratify::{CLASS, Stratified, pick};
use super::turn::{End, Hook, Limits, World, run_hooked};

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

/// Over 30,000 turns of one root, a class of one candidate, a class of
/// three and a class of thirty each take a third of the selections, within
/// 600 of a third's 10,000, over seven standard deviations (82) of its
/// binomial count. A selection drawn uniformly among the 34 candidates gives
/// the single poll 882 turns.
#[test]
fn each_runnable_class_takes_an_equal_share_of_the_turns_whatever_its_candidate_count() {
    let runnable = runnable();
    let mut turns = [0u32; 3];
    for turn in 0..30_000 {
        let index = pick(7, turn, &runnable).expect("a selection");
        let class = match index {
            0 => 0,
            1..=3 => 1,
            _ => 2,
        };
        turns[class] += 1;
    }
    for (class, count) in turns.into_iter().enumerate() {
        assert!((9_400..=10_600).contains(&count), "class {class}: {count}");
    }
}

/// Each of a class's thirty candidates takes a thirtieth of the class's
/// selections: of 30,000 turns over that class and a class of one, 500
/// each, within 154, under seven standard deviations (22). A draw that
/// takes a class's first candidate gives the other twenty-nine none.
#[test]
fn each_candidate_of_a_class_takes_an_equal_share_of_its_class_s_turns() {
    let mut runnable = vec![candidate(POLL, 0)];
    runnable.extend((0..30).map(|member| candidate(ISSUE, member)));
    let mut turns = [0u32; 30];
    for turn in 0..30_000 {
        let index = pick(11, turn, &runnable).expect("a selection");
        if index > 0 {
            turns[index - 1] += 1;
        }
    }
    for (member, count) in turns.into_iter().enumerate() {
        assert!((346..=654).contains(&count), "member {member}: {count}");
    }
}

/// The same root, turn count and runnable set select the same index, two
/// roots part within sixty-four turns, and so do two turn counts of one
/// root: a selection that ignored either would repeat one index.
#[test]
fn a_selection_is_fixed_by_its_root_and_turn_count() {
    let runnable = runnable();
    let of = |root: u64| -> Vec<usize> {
        (0..64)
            .map(|turn| pick(root, turn, &runnable).expect("a selection"))
            .collect()
    };
    assert_eq!(of(3), of(3));
    assert_ne!(of(3), of(4));
    assert!(of(3).windows(2).any(|pair| pair[0] != pair[1]));
}

/// Nothing runnable selects nothing, and one candidate selects itself at
/// every turn.
#[test]
fn an_empty_set_selects_nothing_and_a_single_candidate_itself() {
    assert_eq!(pick(1, 0, &[]), None);
    for turn in 0..16 {
        assert_eq!(pick(1, turn, &[candidate(READ, 9)]), Some(0));
    }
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

/// Through the turn controller, the hook gives the one poll half of 3,000
/// turns that each offer it beside thirty issues, within seven standard
/// deviations (27) of 1,500, where the controller's own selection gives it
/// a thirty-first of them, 97, within seven standard deviations (10). A
/// hook that forced nothing gives the poll the controller's share, and one
/// that drew every turn from one turn count gives it every turn or none.
/// The forced selections are the tape's decisions: the tape replays with no
/// hook to the same count.
#[test]
fn the_hook_gives_a_class_its_share_through_the_controller_and_its_tape_replays_without_it() {
    let (drawn, _) = crowd(Chooser::record(5, &[SITE]), &mut ());
    assert!((29..=165).contains(&drawn), "{drawn}");
    let mut hook = Stratified::new(5, ());
    let (polls, tape) = crowd(Chooser::record(5, &[SITE]), &mut hook);
    assert!((1_308..=1_692).contains(&polls), "{polls}");
    let (replayed, _) = crowd(Chooser::replay(&[SITE], tape), &mut ());
    assert_eq!(replayed, polls);
}
