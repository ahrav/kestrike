use super::binding::spawn_quiet;

use super::ledger::{Book, Header, LEDGER, Ledger, Line};
use super::ops::{Class, Op, Outcome, content};
use super::owner::Opened;
use super::owner_tests::Scratch;
use super::pattern::{Act, DEFAULT_KEYS, Fate, Pattern};
use super::rules::{
    Answer, Arm, Boundary, Case, Cell, Composition, Event, Former, Inherited, Opening, Order, Peer,
    Six, Stood, Store, Takeover, Tenure, admitted, covered, filled, follows, unjudged, unwritten,
};

pub(crate) const SEED: u64 = 11;
pub(crate) const KEYS: u64 = 12;
pub(crate) const STALE: &str = "StaleSession";

pub(crate) fn classes() -> Vec<Class> {
    vec![
        Class {
            metadata: 64,
            body: 4096,
        },
        Class {
            metadata: 256,
            body: 200_000,
        },
    ]
}

pub(crate) fn pattern() -> Pattern {
    Pattern::new(SEED, KEYS, classes(), &[1, 3]).unwrap()
}

fn session(generation: u64, attempt: u64) -> u64 {
    (generation << 32) + attempt
}

fn ledger_of(lines: Vec<Line>) -> Ledger {
    let header = Header::new("made-run-1", 4, SEED, KEYS);
    let mut ledger = Ledger::parse(&format!("{}\n", serde_json::json!(header)), None).unwrap();
    ledger.lines = lines;
    ledger
}

fn lines(acts: &[Act], sessions: &[u64]) -> Vec<Line> {
    (acts.iter().zip(sessions).enumerate())
        .map(|(seq, (act, &session))| Line {
            seq: seq as u64,
            op: act.op,
            key: act.key,
            version: act.version,
            session,
        })
        .collect()
}

fn opening(open: Opened, session: u64) -> Opening {
    let reason_code = match open {
        Opened::Refused => STALE,
        Opened::Cold | Opened::Warm => "Open",
    };
    Opening {
        open,
        reason_code: reason_code.to_owned(),
        generation: Some(session >> 32),
        session: Some(session),
        owner_file: open == Opened::Warm,
        run: "made-run-1".to_owned(),
        cycle: 4,
        format_version: crate::storage::recovery::BLOCK_VERSION,
        composition: super::rules::Composition::Fixture,
        clock: super::rules::Clock::Scripted,
    }
}

fn hit(pattern: &Pattern, key: u64, version: u64) -> Answer {
    Answer::hit(
        pattern,
        key,
        version,
        &pattern.content(key, version),
        Some(0),
    )
}

fn observed(former: &Ledger, pair: (u64, u64), here: bool) -> Boundary<'static> {
    let last_seq = former.lines.last().map(|line| line.seq);
    let cell = if here { A } else { B };
    takeover(pair, last_seq, &[]).boundary(cell).unwrap()
}

pub(crate) const A: Cell<'static> = Cell("a");
pub(crate) const B: Cell<'static> = Cell("b");

pub(crate) fn takeover(
    pair: (u64, u64),
    last_seq: Option<u64>,
    replies: &[(Op, Outcome)],
) -> Takeover<'_> {
    Takeover {
        former: Tenure {
            cell: A,
            session: pair.0,
        },
        successor: Tenure {
            cell: B,
            session: pair.1,
        },
        last_seq,
        marked: last_seq,
        replies,
        store: Store::Apart,
        silent: false,
        ended: None,
    }
}

fn pair_refusal((former, successor): (u64, u64)) -> String {
    format!(
        "the takeover boundary's pair, former {former} and successor {successor}, is not the two opens' sessions with the former's below"
    )
}

fn beside<'p>(open: &'p Opening, ledger: &'p Ledger) -> Option<Peer<'p>> {
    Some(Peer {
        open,
        ledger,
        base: 1,
    })
}

fn misses() -> Vec<Answer> {
    vec![Answer::Miss; KEYS as usize]
}

struct Scene<'s> {
    pattern: &'s Pattern,
    ledger: &'s Ledger,
    open: &'s Opening,
    clean: bool,
    event: Event,
    peer: Option<Peer<'s>>,
    boundary: Option<Boundary<'s>>,
}

impl Scene<'_> {
    fn judged(&self, answers: &[Answer]) -> Result<Option<&'static str>, String> {
        Case {
            pattern: self.pattern,
            ledger: self.ledger,
            open: self.open,
            clean: self.clean,
            answers,
            event: self.event,
            peer: self.peer,
            boundary: self.boundary,
        }
        .verdict()
    }

    fn verdict(&self, answers: &[Answer]) -> Option<&'static str> {
        self.judged(answers).unwrap()
    }
}

#[test]
fn the_pattern_is_a_function_of_its_seed_and_key() {
    let pattern = pattern();
    for fate in [Fate::Once, Fate::Twice, Fate::Invalidated] {
        assert!((0..KEYS).any(|key| pattern.fate(key) == fate), "{fate:?}");
    }
    let acts = pattern.acts();
    let (fills, later) = acts.split_at(KEYS as usize);
    assert!(
        (fills.iter().enumerate())
            .all(|(key, act)| (act.op, act.key, act.version) == (Op::Fill, key as u64, 1))
    );
    let mut expected = Vec::new();
    for key in 0..KEYS {
        let act = |op, version| Act { op, key, version };
        match pattern.fate(key) {
            Fate::Once => {}
            Fate::Twice => expected.extend([act(Op::Invalidate, 1), act(Op::Fill, 2)]),
            Fate::Invalidated => expected.push(act(Op::Invalidate, 1)),
        }
    }
    assert_eq!(later, expected);
    assert_eq!(acts, self::pattern().acts());
    for key in 0..KEYS {
        let class = classes()[pattern.class(key)];
        let len = class.metadata + class.body;
        assert_eq!(pattern.content(key, 2), content(SEED, key, 2, len));
        let twice = pattern.fate(key) == Fate::Twice;
        assert_eq!(pattern.issued(key), if twice { 2 } else { 1 });
    }
    assert!((0..KEYS).any(|key| pattern.class(key) == 0));
    assert!((0..KEYS).any(|key| pattern.class(key) == 1));
    for (weights, class) in [([0, 1], 1), ([1, 0], 0)] {
        let only = Pattern::new(SEED, KEYS, classes(), &weights).unwrap();
        assert!((0..KEYS).all(|key| only.class(key) == class), "{weights:?}");
    }
    assert_ne!(pattern.content(3, 1), pattern.content(3, 2));
    let class = pattern.class(3);
    let sibling = (0..KEYS)
        .find(|&key| key != 3 && pattern.class(key) == class)
        .unwrap();
    assert_ne!(
        pattern.content(3, 1),
        pattern.content(sibling, 1),
        "two keys of one class at one version"
    );
    let other = Pattern::new(SEED + 1, KEYS, classes(), &[1, 3]).unwrap();
    assert_ne!(pattern.content(3, 1), other.content(3, 1));
    let most = 1u64 << 24;
    assert!(Pattern::new(SEED, 0, classes(), &[1, 3]).is_err());
    assert!(Pattern::new(SEED, most, classes(), &[1, 3]).is_ok());
    assert!(Pattern::new(SEED, most + 1, classes(), &[1, 3]).is_err());
    assert!(Pattern::new(SEED, KEYS, classes(), &[1]).is_err());
    assert!(Pattern::new(SEED, KEYS, classes(), &[0, 0]).is_err());
    assert!(Pattern::new(SEED, KEYS, classes(), &[u64::MAX, 2]).is_err());
    let huge = vec![Class {
        metadata: usize::MAX,
        body: 1,
    }];
    assert!(Pattern::new(SEED, KEYS, huge, &[1]).is_err());
    let sized = |metadata, body| Pattern::new(SEED, KEYS, vec![Class { metadata, body }], &[1]);
    assert!(sized(0, 0).is_err(), "a class of no byte");
    assert!(sized(1, 0).is_ok() && sized(0, 1).is_ok());
    let mixed = vec![
        classes()[0],
        Class {
            metadata: 0,
            body: 0,
        },
    ];
    assert!(Pattern::new(SEED, KEYS, mixed, &[1, 3]).is_err());
}

#[test]
fn a_pattern_issues_its_versions_from_its_base() {
    let pattern = pattern().starting_at(3).unwrap();
    let based: Vec<Act> = (self::pattern().acts().into_iter())
        .map(|act| Act {
            version: act.version + 2,
            ..act
        })
        .collect();
    assert_eq!(pattern.acts(), based);
    for key in 0..KEYS {
        assert_eq!(pattern.issued(key), self::pattern().issued(key) + 2);
        assert_eq!(pattern.content(key, 3), self::pattern().content(key, 3));
    }
    assert_eq!(self::pattern().starting_at(1).unwrap(), self::pattern());
    assert!(self::pattern().starting_at(0).is_err());
    assert!(self::pattern().starting_at(u64::MAX).is_err());
    assert!(self::pattern().starting_at(u64::MAX - 1).is_ok());
}

#[test]
fn the_rules_judge_a_hit_of_the_unjudged_key_and_rules_5_and_6_each_clause() {
    let pattern = pattern();
    let acts = pattern.acts();
    let first = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 4); KEYS as usize],
    ));
    let skipped = unjudged(&pattern, &first).unwrap();
    let warm = opening(Opened::Warm, session(3, 6));
    let plain = Scene {
        pattern: &pattern,
        ledger: &first,
        open: &warm,
        clean: true,
        event: Event::Plain,
        peer: None,
        boundary: None,
    };
    let mut answers: Vec<Answer> = (0..KEYS).map(|key| hit(&pattern, key, 1)).collect();
    assert_eq!(plain.verdict(&answers), None);
    let mut flipped = pattern.content(skipped, 1);
    flipped[0] ^= 1;
    answers[skipped as usize] = Answer::hit(&pattern, skipped, 1, &flipped, Some(0));
    assert_eq!(plain.verdict(&answers), Some("1"));
    let judged_key = (0..KEYS).find(|&key| key != skipped).unwrap() as usize;
    let held = std::mem::replace(&mut answers[judged_key], Answer::Other);
    assert_eq!(plain.verdict(&answers), Some("1"));
    answers[skipped as usize] = Answer::Miss;
    assert_eq!(plain.verdict(&answers), Some("3"));
    answers[judged_key] = held;
    let lost = answers.clone();
    assert_eq!(plain.verdict(&answers), None, "rule 3 skips the key");

    let returned = opening(Opened::Refused, session(3, 6));
    let back = Scene {
        open: &returned,
        event: Event::Return,
        ..plain
    };
    assert_eq!(back.verdict(&[]), None);
    let swept = |first: Answer| {
        let mut answers = misses();
        answers[0] = first;
        answers
    };
    assert_eq!(back.verdict(&swept(hit(&pattern, 0, 1))), Some("5"));
    assert_eq!(back.verdict(&misses()), None);
    let mut flipped = pattern.content(0, 1);
    flipped[0] ^= 1;
    let torn = Answer::hit(&pattern, 0, 1, &flipped, Some(0));
    assert_eq!(back.verdict(&swept(torn)), Some("1"), "rule 1 comes first");
    for count in [1, KEYS as usize - 1, KEYS as usize + 1] {
        let mut answers = vec![Answer::Miss; count];
        if count > KEYS as usize {
            answers[KEYS as usize] = hit(&pattern, KEYS, 1);
        }
        assert!(back.judged(&answers).is_err(), "{count} answers");
    }
    let stale = Opening {
        reason_code: "Stale".to_owned(),
        ..returned.clone()
    };
    assert_eq!(
        Scene {
            open: &stale,
            ..back
        }
        .verdict(&[]),
        Some("5")
    );
    let refused = opening(Opened::Refused, session(3, 6));
    assert_eq!(
        Scene {
            open: &refused,
            ..plain
        }
        .verdict(&[]),
        Some("open")
    );
    let all: Vec<Answer> = (0..KEYS).map(|key| hit(&pattern, key, 1)).collect();
    let warm_back = Scene {
        event: Event::Return,
        ..plain
    };
    assert_eq!(warm_back.verdict(&all), Some("5"));
    let unfilled = ledger_of(Vec::new());
    let empty_back = Scene {
        ledger: &unfilled,
        ..warm_back
    };
    assert_eq!(
        empty_back.verdict(&misses()),
        Some("5"),
        "a returned device that opened fails with no hit too"
    );

    let peer = opening(Opened::Cold, session(3, 2));
    let former = ledger_of(Vec::new());
    let based = pattern.clone().starting_at(2).unwrap();
    let above = ledger_of(lines(
        &based.acts()[..KEYS as usize],
        &[session(3, 4); KEYS as usize],
    ));
    let risen: Vec<Answer> = (0..KEYS).map(|key| hit(&based, key, 2)).collect();
    let successor = Scene {
        pattern: &based,
        ledger: &above,
        event: Event::Successor,
        peer: beside(&peer, &former),
        boundary: Some(observed(&former, (session(3, 2), session(3, 6)), false)),
        ..plain
    };
    assert_eq!(successor.verdict(&risen), None);
    let level = Scene {
        pattern: &pattern,
        ledger: &first,
        ..successor
    };
    assert_eq!(
        level.verdict(&all),
        Some("6"),
        "the successor's versions meet the first fill of the former's empty ledger"
    );
    let late = ledger_of(lines(&acts[..1], &[session(3, 8)]));
    assert_eq!(
        Scene {
            peer: beside(&peer, &late),
            ..successor
        }
        .verdict(&risen),
        Some("6"),
        "a former that opened again under a session above the successor's"
    );
    let gone = opening(Opened::Refused, session(3, 2));
    let none = Scene {
        peer: beside(&gone, &former),
        ..successor
    };
    assert_eq!(none.verdict(&risen), Some("6"));

    let mut lines = first.lines.clone();
    lines.push(Line {
        seq: KEYS,
        op: Op::Fill,
        key: skipped,
        version: 1,
        session: session(3, 4),
    });
    let refilled = ledger_of(lines);
    let again = Scene {
        ledger: &refilled,
        ..plain
    };
    assert_eq!(
        again.verdict(&lost),
        Some("3"),
        "a recorded refill ends the skip"
    );
}

#[test]
fn rule_6_holds_rule_2_over_both_ledgers_and_a_successor_issues_versions_above_the_former() {
    let pattern = pattern();
    let acts = pattern.acts();
    let at = (acts.iter())
        .position(|act| act.op == Op::Invalidate)
        .unwrap();
    let key = acts[at].key;
    let peer = opening(Opened::Cold, session(3, 2));
    let theirs = ledger_of(lines(&acts[..=at], &vec![session(3, 2); at + 1]));
    let warm = opening(Opened::Warm, session(3, 6));
    let mut answers = misses();
    answers[key as usize] = hit(&pattern, key, 1);
    let empty = ledger_of(Vec::new());
    let unwritten = Scene {
        pattern: &pattern,
        ledger: &empty,
        open: &warm,
        clean: false,
        event: Event::Successor,
        peer: beside(&peer, &theirs),
        boundary: Some(observed(&theirs, (session(3, 2), session(3, 6)), false)),
    };
    assert_eq!(
        unwritten.verdict(&answers),
        Some("6"),
        "the unjudged fill repeats a version the former invalidated"
    );
    let through = key as usize + 1;
    let repeated = ledger_of(lines(&acts[..through], &vec![session(3, 6); through]));
    let again = Scene {
        ledger: &repeated,
        ..unwritten
    };
    assert_eq!(
        again.verdict(&answers),
        Some("6"),
        "a later fill clears no cover"
    );

    let based = pattern.clone().starting_at(2).unwrap();
    let mut fresh = misses();
    fresh[key as usize] = hit(&based, key, 2);
    let filled = ledger_of(lines(
        &based.acts()[..through],
        &vec![session(3, 6); through],
    ));
    let above = Scene {
        pattern: &based,
        ledger: &filled,
        ..unwritten
    };
    assert_eq!(
        above.verdict(&fresh),
        None,
        "a new version stands behind the invalidation"
    );
    let lost = Scene {
        pattern: &based,
        ..unwritten
    };
    assert_eq!(
        lost.verdict(&fresh),
        None,
        "the unjudged fill at a new version"
    );
    assert_eq!(above.verdict(&answers), Some("1"));

    let first = ledger_of(lines(
        &pattern.acts()[..KEYS as usize],
        &[session(3, 4); KEYS as usize],
    ));
    let later = opening(Opened::Cold, session(3, 8));
    let behind = Scene {
        pattern: &pattern,
        ledger: &first,
        open: &warm,
        clean: true,
        event: Event::Successor,
        peer: beside(&later, &empty),
        boundary: Some(observed(&first, (session(3, 6), session(3, 8)), true)),
    };
    assert_eq!(
        behind.verdict(&misses()),
        None,
        "the former behind a clean stop"
    );
    let cold = opening(Opened::Cold, session(3, 6));
    assert_eq!(
        Scene {
            open: &cold,
            ..behind
        }
        .verdict(&misses()),
        Some("3")
    );
}

#[test]
fn rule_6_judges_the_former_by_the_takeover_boundary_and_fails_without_one() {
    let pattern = pattern();
    let acts = pattern.acts();
    let warm = opening(Opened::Warm, session(3, 6));
    let peer = opening(Opened::Cold, session(3, 2));
    let ahead_len = KEYS as usize + 1;
    assert_eq!(acts[ahead_len - 1].op, Op::Invalidate);
    let former = ledger_of(lines(
        &acts[..ahead_len],
        &[session(3, 2); KEYS as usize + 1],
    ));
    let based = pattern.clone().starting_at(2).unwrap();
    let empty = ledger_of(Vec::new());
    let named = (session(3, 2), session(3, 6));
    let stated = [(Op::Get, Outcome::Miss), (Op::Fill, Outcome::Refused)];
    let marked = takeover(named, Some(KEYS), &stated);
    let ahead = Scene {
        pattern: &based,
        ledger: &empty,
        open: &warm,
        clean: false,
        event: Event::Successor,
        peer: beside(&peer, &former),
        boundary: Some(marked.boundary(B).unwrap()),
    };
    let case = |scene: &Scene<'_>| {
        let answers = misses();
        Case {
            pattern: scene.pattern,
            ledger: scene.ledger,
            open: scene.open,
            clean: scene.clean,
            answers: &answers,
            event: scene.event,
            peer: scene.peer,
            boundary: scene.boundary,
        }
        .successor()
        .unwrap()
    };
    assert_eq!(
        ahead.verdict(&misses()),
        None,
        "every act ahead of the mark"
    );
    assert_eq!(case(&ahead), Ok(()));
    let turned = |scene: &Scene<'_>, record: Takeover<'_>| {
        let formers = Scene {
            pattern: &pattern,
            ledger: scene.peer.unwrap().ledger,
            open: &peer,
            clean: scene.clean,
            event: scene.event,
            peer: beside(&warm, &empty),
            boundary: Some(record.boundary(A).unwrap()),
        };
        (formers.verdict(&misses()), case(&formers))
    };
    assert_eq!(
        turned(&ahead, marked),
        (None, Ok(())),
        "every act ahead of the mark, from the former's cell"
    );

    let fills = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 2); KEYS as usize],
    ));
    for (theirs, last_seq, what) in [
        (&fills, KEYS - 2, "one fill behind the mark"),
        (&former, KEYS - 1, "one invalidation behind the mark"),
    ] {
        let record = takeover(named, Some(last_seq), &[]);
        let moved = Scene {
            peer: beside(&peer, theirs),
            boundary: Some(record.boundary(B).unwrap()),
            ..ahead
        };
        assert_eq!(moved.verdict(&misses()), Some("6"), "{what}");
        assert_eq!(case(&moved), Err(Six::Late), "{what}");
        let late = (Some("6"), Err(Six::Late));
        assert_eq!(
            turned(&moved, record),
            late,
            "{what}, from the former's cell"
        );
    }

    for replies in [
        &[(Op::Fill, Outcome::Acked)][..],
        &[(Op::Invalidate, Outcome::Acked)],
        &[(Op::Get, Outcome::Hit)],
        &[(Op::Get, Outcome::Mismatched)],
    ] {
        let record = takeover(named, Some(KEYS), replies);
        let answered = Scene {
            boundary: Some(record.boundary(B).unwrap()),
            ..ahead
        };
        assert_eq!(answered.verdict(&misses()), Some("6"), "{replies:?}");
        assert_eq!(case(&answered), Err(Six::Late));
        let late = (Some("6"), Err(Six::Late));
        assert_eq!(
            turned(&answered, record),
            late,
            "{replies:?}, from the former's cell"
        );
    }

    for replies in [
        &[(Op::Get, Outcome::Error)][..],
        &[(Op::Get, Outcome::Refused)],
        &[(Op::Get, Outcome::Miss)],
    ] {
        let record = takeover(named, Some(KEYS), replies);
        let unanswered = Scene {
            boundary: Some(record.boundary(B).unwrap()),
            ..ahead
        };
        assert_eq!(unanswered.verdict(&misses()), None, "{replies:?}");
        assert_eq!(case(&unanswered), Ok(()), "{replies:?}");
        assert_eq!(turned(&unanswered, record), (None, Ok(())), "{replies:?}");
    }

    let absent = Scene {
        boundary: None,
        ..ahead
    };
    assert_eq!(absent.verdict(&misses()), Some("6"));
    assert_eq!(case(&absent), Err(Six::BoundaryAbsent));
    let alone = Scene {
        peer: None,
        ..absent
    };
    assert_eq!(
        case(&alone),
        Err(Six::Peer),
        "no peer reads ahead of no boundary"
    );
}

#[test]
fn rule_1_accepts_a_recorded_version_or_the_unjudged_fill_alone() {
    let pattern = pattern();
    let acts = pattern.acts();
    let at = acts.iter().position(|act| act.version == 2).unwrap();
    let key = acts[at].key;
    let cold = opening(Opened::Cold, session(3, 6));
    let short = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 4); KEYS as usize],
    ));
    let reached = ledger_of(lines(&acts[..at], &vec![session(3, 4); at]));
    let through = ledger_of(lines(&acts[..=at], &vec![session(3, 4); at + 1]));
    let mut answers = misses();
    answers[key as usize] = hit(&pattern, key, 2);
    let scene = |ledger| Scene {
        pattern: &pattern,
        ledger,
        open: &cold,
        clean: false,
        event: Event::Plain,
        peer: None,
        boundary: None,
    };
    assert_eq!(
        scene(&short).verdict(&answers),
        Some("1"),
        "a version not yet issued"
    );
    assert_eq!(scene(&reached).verdict(&answers), None, "the unjudged fill");
    assert_eq!(scene(&through).verdict(&answers), None, "a recorded fill");
    answers[key as usize] = hit(&pattern, key, 1);
    assert_eq!(
        scene(&through).verdict(&answers),
        Some("1"),
        "below the last fill"
    );
    assert_eq!(
        scene(&reached).verdict(&answers),
        Some("2"),
        "an invalidation covers it"
    );
}

#[test]
fn rules_4_and_7_read_the_ledgers_generation_from_every_line_but_the_opens_own_refills() {
    let pattern = pattern();
    let acts = pattern.acts();
    let half = KEYS as usize / 2;
    let mut sessions = vec![session(2, 2); half];
    sessions.resize(KEYS as usize, session(5, 2));
    let mixed = ledger_of(lines(&acts[..KEYS as usize], &sessions));
    let at_three = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 2); KEYS as usize],
    ));
    let cold = opening(Opened::Cold, session(4, 2));
    let warm = opening(Opened::Warm, session(4, 2));
    let scene = |ledger, open, event| Scene {
        pattern: &pattern,
        ledger,
        open,
        clean: false,
        event,
        peer: None,
        boundary: None,
    };
    let same = opening(Opened::Cold, session(3, 4));
    let mid = opening(Opened::Warm, session(3, 4));
    let replace = |ledger, open| scene(ledger, open, Event::Replace).verdict(&misses());
    let hits: Vec<Answer> = (0..KEYS).map(|key| hit(&pattern, key, 1)).collect();
    let cut = |ledger, open| scene(ledger, open, Event::Cut).verdict(&hits);
    assert_eq!(replace(&at_three, &cold), None);
    assert_eq!(replace(&at_three, &warm), Some("4"));
    assert_eq!(replace(&at_three, &same), Some("4"));
    assert_eq!(cut(&at_three, &mid), None);
    assert_eq!(cut(&at_three, &warm), Some("7"));
    let mut sessions = vec![session(3, 2); half];
    sessions.resize(KEYS as usize, session(5, 2));
    let above = ledger_of(lines(&acts[..KEYS as usize], &sessions));
    assert_eq!(
        scene(&above, &mid, Event::Cut).judged(&hits),
        Err("a line under a session above the judged open's, at a check of a cut".to_owned()),
        "a line above the open's session"
    );

    let own = opening(Opened::Warm, session(3, 2));
    assert!(
        scene(&at_three, &own, Event::Cut).judged(&hits).is_err(),
        "the pattern's lines under the open's session"
    );
    let refill = |session| {
        let mut lines = at_three.lines.clone();
        lines.push(Line {
            seq: KEYS,
            ..Line {
                session,
                ..at_three.lines[0]
            }
        });
        ledger_of(lines)
    };
    let own_refill = refill(session(4, 2));
    let other_refill = refill(session(5, 2));
    assert_eq!(replace(&own_refill, &cold), None, "the open's own refill");
    let later = "a line under a session above the judged open's, at a check of a replace";
    let refused = |ledger| scene(ledger, &cold, Event::Replace).judged(&misses());
    assert_eq!(
        [refused(&mixed), refused(&other_refill)],
        [Err(later.to_owned()), Err(later.to_owned())],
        "a pattern line above the open's session, and another session's refill"
    );
    let newest = opening(Opened::Cold, session(5, 4));
    assert_eq!(
        replace(&mixed, &newest),
        Some("4"),
        "the same lines under a newer open of their highest generation"
    );
    assert_eq!(
        replace(&other_refill, &newest),
        Some("4"),
        "another session's refill sets the generation for a newer open"
    );
}

#[test]
fn the_control_arm_drops_the_event_s_rule_and_keeps_the_event_s_shaping_of_rule_3() {
    let pattern = pattern();
    let acts = pattern.acts();
    let at_three = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 2); KEYS as usize],
    ));
    let misses = misses();
    let hits: Vec<Answer> = (0..KEYS).map(|key| hit(&pattern, key, 1)).collect();
    let judged = |open: &Opening, clean, answers: &[Answer], (event, arm)| {
        let case = Case {
            pattern: &pattern,
            ledger: &at_three,
            open,
            clean,
            answers,
            event,
            peer: None,
            boundary: None,
        };
        case.verdict_under(arm).unwrap()
    };
    let same = opening(Opened::Cold, session(3, 4));
    let behind_clean = |event| judged(&same, true, &misses, event);
    assert_eq!(behind_clean((Event::Plain, Arm::Event)), Some("3"));
    assert_eq!(behind_clean((Event::Replace, Arm::Event)), Some("4"));
    assert_eq!(
        behind_clean((Event::Replace, Arm::Control)),
        None,
        "the replace keeps rule 3's waiver of the warm open and drops rule 4"
    );
    let warm = opening(Opened::Warm, session(4, 2));
    assert_eq!(
        judged(&warm, false, &hits, (Event::Cut, Arm::Event)),
        Some("7")
    );
    assert_eq!(
        judged(&warm, false, &hits, (Event::Cut, Arm::Control)),
        None
    );
}

/// `admitted` gates `check`'s refills. It holds for a cold open that rule 3 takes: no recorded clean stop, owner-file
/// note or named checkpoint owes a warm open, or the event is `replace`.
#[test]
fn a_cold_open_is_admitted_to_refills_exactly_where_rule_3_takes_it() {
    use super::rules::{Composition, OPENED_COLD, OPENED_WARM};
    let pattern = pattern();
    let empty = ledger_of(Vec::new());
    let misses = misses();
    let cold = opening(Opened::Cold, session(3, 2));
    let noted = Opening {
        owner_file: true,
        reason_code: "OwnerFile".to_owned(),
        ..cold.clone()
    };
    let cache = |open, code: &str, named| Opening {
        open,
        reason_code: code.to_owned(),
        owner_file: false,
        composition: Composition::Cache { named: Some(named) },
        ..cold.clone()
    };
    let opens = [
        ("the fixture's cold open", cold.clone(), false),
        ("a cold open beside an owner file", noted, true),
        (
            "the cache's cold open, no checkpoint named",
            cache(Opened::Cold, OPENED_COLD, false),
            false,
        ),
        (
            "the cache's cold open behind a named checkpoint",
            cache(Opened::Cold, OPENED_COLD, true),
            true,
        ),
    ];
    let events = [
        Event::Plain,
        Event::Replace,
        Event::Return,
        Event::Successor,
        Event::Cut,
    ];
    for (what, open, noted) in &opens {
        assert!(open.consistent(), "{what}");
        for clean in [false, true] {
            for event in events {
                let owed = (clean || *noted) && event != Event::Replace;
                let row = format!("{what}, clean {clean}, {event:?}");
                assert_eq!(admitted(open, clean, event), !owed, "{row}");
                let case = Case {
                    pattern: &pattern,
                    ledger: &empty,
                    open,
                    clean,
                    answers: &misses,
                    event,
                    peer: None,
                    boundary: None,
                };
                assert_eq!(
                    case.verdict_under(Arm::Control),
                    Ok(owed.then_some("3")),
                    "{row}: rule 3 over a ledger with no filled key"
                );
            }
        }
    }
    let others = [
        opening(Opened::Warm, session(3, 2)),
        opening(Opened::Refused, session(3, 2)),
        cache(Opened::Warm, OPENED_WARM, false),
        cache(Opened::Warm, OPENED_WARM, true),
        cache(Opened::Refused, "Exit::Stopped", true),
    ];
    for open in &others {
        assert!(open.consistent(), "{open:?}");
        for clean in [false, true] {
            for event in events {
                assert!(!admitted(open, clean, event), "{open:?} {clean} {event:?}");
            }
        }
    }
}

/// The parse leaves a gated open's checkpoint note unread, and `exercise::composed` alone reads it. With no event,
/// a warm or cold open whose note is unread owes a warm open to `admitted`, so no refill runs behind it; under
/// `replace`, which waives the warm open, `admitted` takes the cold one. Under every event such an open gets no
/// verdict. A refused open is judged with the note unread.
#[test]
fn a_gated_open_whose_checkpoint_note_is_unread_gets_no_refill_and_no_verdict() {
    use super::rules::{Composition, OPENED_COLD, OPENED_WARM};
    let pattern = pattern();
    let empty = ledger_of(Vec::new());
    let misses = misses();
    let cache = |open, code: &str, named| Opening {
        open,
        reason_code: code.to_owned(),
        owner_file: false,
        composition: Composition::Cache { named },
        ..opening(Opened::Cold, session(3, 2))
    };
    let judged = |open: &Opening, answers: &[Answer], clean| {
        let case = Case {
            pattern: &pattern,
            ledger: &empty,
            open,
            clean,
            answers,
            event: Event::Plain,
            peer: None,
            boundary: None,
        };
        (case.history(), case.verdict(), case.successor().map(drop))
    };
    let unread = "the judged open's gated start's record is unread".to_owned();
    for (open, code) in [(Opened::Cold, OPENED_COLD), (Opened::Warm, OPENED_WARM)] {
        let parsed = cache(open, code, None);
        assert!(parsed.consistent() && parsed.unread(), "{open:?}");
        for clean in [false, true] {
            assert!(!admitted(&parsed, clean, Event::Plain), "{open:?} {clean}");
            let waived = admitted(&parsed, clean, Event::Replace);
            assert_eq!(waived, open == Opened::Cold, "{open:?} {clean}: replace");
            assert_eq!(
                judged(&parsed, &misses, clean),
                (Ok(()), Err(unread.clone()), Err(unread.clone())),
                "{open:?} {clean}: the history reads and no rule is judged"
            );
        }
        for named in [false, true] {
            let read = cache(open, code, Some(named));
            assert!(!read.unread(), "{open:?} {named}");
            let third = (open == Opened::Cold && named).then_some("3");
            assert_eq!(
                judged(&read, &misses, false).1,
                Ok(third),
                "{open:?} {named}"
            );
        }
    }
    let refused = cache(Opened::Refused, "Exit::Stopped", None);
    assert!(refused.consistent() && !refused.unread());
    assert_eq!(judged(&refused, &[], false).1, Ok(Some("open")));
    let fixture = opening(Opened::Cold, session(3, 2));
    assert!(!fixture.unread());
    assert_eq!(judged(&fixture, &misses, false).1, Ok(None));
}

#[test]
fn a_case_refuses_answers_and_ledgers_outside_its_preconditions() {
    let pattern = pattern();
    let acts = pattern.acts();
    let first = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 2); KEYS as usize],
    ));
    let cold = opening(Opened::Cold, session(3, 4));
    let plain = Scene {
        pattern: &pattern,
        ledger: &first,
        open: &cold,
        clean: false,
        event: Event::Plain,
        peer: None,
        boundary: None,
    };
    assert_eq!(plain.judged(&misses()), Ok(None));
    assert!(plain.judged(&misses()[1..]).is_err(), "one answer short");
    let noted = Opening {
        owner_file: true,
        reason_code: "OwnerFile".to_owned(),
        ..opening(Opened::Cold, session(3, 4))
    };
    assert_eq!(
        Scene {
            open: &noted,
            ..plain
        }
        .verdict(&misses()),
        Some("3")
    );
    assert!(!admitted(&noted, false, Event::Plain));
    let mut stray = first.clone();
    stray.lines.push(Line {
        seq: KEYS,
        version: 9,
        ..stray.lines[0]
    });
    assert!(
        Scene {
            ledger: &stray,
            ..plain
        }
        .judged(&misses())
        .is_err()
    );
    let mut unactivated = first.clone();
    unactivated.lines[0].session = session(3, 1);
    assert!(
        Scene {
            ledger: &unactivated,
            ..plain
        }
        .judged(&misses())
        .is_err()
    );
    let other = Pattern::new(SEED + 1, KEYS, classes(), &[1, 3]).unwrap();
    let empty = ledger_of(Vec::new());
    let foreign = Scene {
        pattern: &other,
        ledger: &empty,
        ..plain
    };
    assert!(
        foreign.judged(&misses()).is_err(),
        "a ledger of another seed"
    );
    let peer = opening(Opened::Cold, session(3, 2));
    let based = self::pattern().starting_at(2).unwrap();
    let successor = Scene {
        pattern: &based,
        ledger: &empty,
        event: Event::Successor,
        peer: beside(&peer, &first),
        boundary: Some(observed(&first, (session(3, 2), session(3, 4)), false)),
        ..plain
    };
    assert_eq!(successor.judged(&misses()), Ok(None));
    let mut seeded = first.clone();
    seeded.header.seed += 1;
    let elsewhere = Opening {
        run: "made-run-2".to_owned(),
        ..peer.clone()
    };
    for (open, ledger) in [(&peer, &seeded), (&elsewhere, &first)] {
        let bound = Scene {
            peer: beside(open, ledger),
            ..successor
        };
        assert!(bound.judged(&misses()).is_err(), "{open:?}");
    }
}

#[test]
fn the_ledger_is_read_strictly_and_drops_a_torn_last_line() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let header = Header::new("made-run-1", 4, SEED, 12);
    let mut book = Book::create(dir, &header).unwrap();
    assert!(
        Book::create(dir, &header).is_err(),
        "the ledger is created exclusively"
    );
    book.append(Op::Fill, 3, 1, 4294967298).unwrap();
    book.append(Op::Invalidate, 3, 1, 4294967298).unwrap();
    assert!(book.append(Op::Get, 3, 1, 4294967298).is_err());
    drop(book);
    let path = dir.join(LEDGER);
    let whole = std::fs::read_to_string(&path).unwrap();
    let ledger = Ledger::parse(&whole, Some(&header)).unwrap();
    assert_eq!(ledger.lines.len(), 2);
    assert_eq!(
        (ledger.last(3).unwrap().op, ledger.last(4)),
        (Op::Invalidate, None)
    );
    for other in [
        Header::new("made-run-2", 4, SEED, 12),
        Header::new("made-run-1", 5, SEED, 12),
        Header::new("made-run-1", 4, SEED + 1, 12),
        Header::new("made-run-1", 4, SEED, 13),
    ] {
        assert!(Ledger::parse(&whole, Some(&other)).is_err(), "{other:?}");
        assert!(Book::open(dir, &other).is_err());
    }
    let line = r#"{"seq":2,"op":"fill","key":3,"version":2,"session":4294967298}"#;
    assert_eq!(
        Ledger::parse(&format!("{whole}{line}\n"), None)
            .unwrap()
            .lines
            .len(),
        3
    );
    for other in [
        whole.replacen("\"form\":1", "\"form\":2", 1),
        format!("{whole}{}\n", line.replace("\"seq\":2", "\"seq\":3")),
        format!("{whole}{}\n", line.replace("\"key\":3", "\"key\":12")),
        format!(
            "{whole}{}\n",
            line.replace("\"version\":2", "\"version\":0")
        ),
        format!("{whole}{}\n", line.replace("\"fill\"", "\"read\"")),
        format!(
            "{whole}{}\n",
            line.replace("\"key\":3", "\"key\":3,\"key\":4")
        ),
        format!(
            "{whole}{}\n",
            line.replace("\"key\":3", "\"key\":3,\"more\":4")
        ),
        format!("{whole}{}\n", line.replace(",\"session\":4294967298", "")),
        String::new(),
    ] {
        assert!(Ledger::parse(&other, None).is_err(), "{other}");
    }
    std::fs::write(&path, format!("{whole}{}", &line[..20])).unwrap();
    let (torn, mut book) = Book::open(dir, &header).unwrap().unwrap();
    assert_eq!(torn, ledger);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), whole);
    assert_eq!(book.append(Op::Fill, 3, 2, 4294967300).unwrap().seq, 2);
    drop(book);
    std::fs::remove_file(&path).unwrap();
    assert!(Book::open(dir, &header).unwrap().is_none());
    std::os::unix::fs::symlink(dir.join("elsewhere"), &path).unwrap();
    assert!(Book::open(dir, &header).is_err());
    assert!(Book::create(dir, &header).is_err());
}

#[test]
fn the_ledger_has_one_writer_and_refuses_what_its_reader_refuses() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let header = Header::new("made-run-1", 4, SEED, 12);
    let path = dir.join(LEDGER);
    let foreign = Header {
        form: 2,
        ..header.clone()
    };
    assert!(Book::create(dir, &foreign).is_err());
    assert!(!path.exists(), "a foreign form creates no ledger");
    let mut book = Book::create(dir, &header).unwrap();
    assert!(Book::open(dir, &header).is_err(), "a created book is live");
    assert!(book.append(Op::Fill, 12, 1, 4294967298).is_err());
    assert!(book.append(Op::Fill, 3, 0, 4294967298).is_err());
    let before = std::fs::read(&path).unwrap();
    assert_eq!(before.iter().filter(|byte| **byte == b'\n').count(), 1);
    assert_eq!(book.append(Op::Fill, 11, 1, 4294967298).unwrap().seq, 0);
    drop(book);
    let (_, mut book) = Book::open(dir, &header).unwrap().unwrap();
    assert!(Book::open(dir, &header).is_err(), "a reopened book is live");
    assert!(Book::create(dir, &header).is_err());
    assert_eq!(
        book.append(Op::Invalidate, 11, 1, 4294967300).unwrap().seq,
        1
    );
    drop(book);
    let (ledger, book) = Book::open(dir, &header).unwrap().unwrap();
    let rows: Vec<(u64, Op, u64)> = (ledger.lines.iter())
        .map(|line| (line.seq, line.op, line.session))
        .collect();
    assert_eq!(
        rows,
        [(0, Op::Fill, 4294967298), (1, Op::Invalidate, 4294967300)]
    );
    drop(book);

    let other = serde_json::to_string(&Header::new("made-run-2", 4, SEED, 12)).unwrap();
    std::fs::write(&path, &other).unwrap();
    assert!(Book::open(dir, &header).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), other);
    let own = serde_json::to_string(&header).unwrap();
    for torn in ["", &own[..9], &own] {
        std::fs::write(&path, torn).unwrap();
        assert!(Book::open(dir, &header).is_err(), "{torn}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), torn);
    }

    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let mut book = Book::unlocked(full, std::path::Path::new("/dev/full"), 12, 0);
    let first = book.append(Op::Fill, 3, 1, 4294967298).unwrap_err();
    let second = book.append(Op::Fill, 3, 1, 4294967297).unwrap_err();
    assert!(!first.contains("earlier"), "{first}");
    assert!(second.contains("earlier"), "{second}");
}

#[test]
fn the_event_the_open_record_and_the_ledgers_lines_are_read_strictly() {
    assert_eq!(DEFAULT_KEYS, 2048);
    assert_eq!(super::tools::hex(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
    assert_eq!(pattern().classes(), classes());
    let workload =
        super::inputs::Workload::parse(include_bytes!("fixtures/workload.json")).unwrap();
    let made = Pattern::new(SEED, KEYS, workload.classes(), workload.weights());
    assert_eq!(made.unwrap(), pattern());
    let words = [
        (None, Some(Event::Plain)),
        (Some("replace"), Some(Event::Replace)),
        (Some("return"), Some(Event::Return)),
        (Some("successor"), Some(Event::Successor)),
        (Some("cut"), Some(Event::Cut)),
        (Some("Cut"), None),
        (Some(""), None),
    ];
    for (word, event) in words {
        assert_eq!(Event::parse(word), event, "{word:?}");
    }
    let line = format!(
        "{{\"authority\":\"fixture\",\"coverage\":\"harness\",\"cycle\":4,\"fallback\":null,\"form\":1,\"format_version\":{},\"generation\":3,\"open\":\"cold\",\"ordinal\":1,\"owner_file\":false,\"reason_code\":\"Open\",\"run\":\"made-run-1\",\"session\":12884901890}}\n",
        crate::storage::recovery::BLOCK_VERSION
    );
    let line = line.as_str();
    let open = Opening::parse(line).unwrap();
    assert_eq!(open, opening(Opened::Cold, session(3, 2)));
    let refused = line
        .replace("\"generation\":3", "\"generation\":null")
        .replace("12884901890", "null")
        .replace("\"cold\"", "\"refused\"")
        .replace("\"Open\"", "\"StaleSession\"");
    let read = Opening::parse(&refused).unwrap();
    assert_eq!(
        (
            read.open,
            read.reason_code.as_str(),
            read.generation,
            read.session
        ),
        (Opened::Refused, "StaleSession", None, None)
    );
    for other in [
        line.replace("\"form\":1", "\"form\":2"),
        line.replace("cold", "lukewarm"),
        line.replace("false", "0"),
        line.replace("\"generation\":3,", ""),
        line.replace("\"run\":\"made-run-1\",", ""),
        line.replace("\"generation\":3", "\"generation\":4"),
        line.replace("\"generation\":3", "\"generation\":null"),
        line.replace("12884901890", "12884901889"),
        line.replace("\"open\":\"cold\"", "\"open\":\"warm\",\"open\":\"cold\""),
        line.replace(",", ", "),
        refused.replace("\"refused\"", "\"cold\""),
        refused
            .replace("\"refused\"", "\"cold\"")
            .replace("\"StaleSession\"", "\"Open\""),
        line.replace("\"fixture\"", "\"shipped\""),
        line.replace("\"harness\"", "\"saved\""),
        line.replace("\"authority\":\"fixture\",", ""),
        line.replace(
            &format!(
                "\"format_version\":{}",
                crate::storage::recovery::BLOCK_VERSION
            ),
            &format!(
                "\"format_version\":{}",
                crate::storage::recovery::BLOCK_VERSION + 1
            ),
        ),
        line.trim_end().to_owned(),
        line.replace("\"fallback\":null,", ""),
        line.replace("\"fallback\":null", "\"fallback\":\"saved\""),
        line.replace("\"fallback\":null", "\"fallback\":\"harness\""),
        line.replace("\"owner_file\":false", "\"owner_file\":true")
            .replace("\"Open\"", "\"OwnerFile\""),
        line.replace("\"cold\"", "\"warm\""),
        line.replace("\"cold\"", "\"warm\"")
            .replace("\"owner_file\":false", "\"owner_file\":true")
            .replace("\"fallback\":null", "\"fallback\":\"harness\""),
        line.replace("\"ordinal\":1", "\"ordinal\":0"),
    ] {
        assert_eq!(Opening::parse(&other), None, "{other}");
    }
    let held = line.replace("\"owner_file\":false", "\"owner_file\":true");
    let warm = held.replace("\"cold\"", "\"warm\"");
    assert_eq!(
        Opening::parse(&warm).map(|read| read.open),
        Some(Opened::Warm)
    );
    let fallen = (held.replace("\"fallback\":null", "\"fallback\":\"harness\""))
        .replace("\"Open\"", "\"OwnerFile\"");
    let read = Opening::parse(&fallen).unwrap();
    assert_eq!((read.open, read.owner_file), (Opened::Cold, true));
    for (member, value) in [
        ("\"ordinal\":1,", ""),
        ("\"ordinal\":1", "\"ordinal\":\"1\""),
        ("\"ordinal\":1", "\"ordinal\":-1"),
        ("\"ordinal\":1", "\"ordinal\":1.5"),
        ("\"ordinal\":1", "\"ordinal\":null"),
        (
            "\"session\":12884901890",
            "\"session\":12884901890,\"zone\":1",
        ),
        ("\"authority\"", "\"at\":1,\"authority\""),
    ] {
        let other = line.replace(member, value);
        assert_ne!(other, line, "{member}");
        assert_eq!(Opening::parse(&other), None, "{other}");
    }
    let later = line.replace("\"ordinal\":1", "\"ordinal\":18446744073709551615");
    assert_eq!(Opening::parse(&later), Some(open.clone()));
    for disagreeing in [
        fallen.replace("\"OwnerFile\"", "\"Open\""),
        fallen.replace("\"OwnerFile\"", "\"\""),
        warm.replace("\"Open\"", "\"OwnerFile\""),
        line.replace("\"Open\"", "\"StaleSession\""),
        refused.replace("\"StaleSession\"", "\"Open\""),
        refused.replace("\"StaleSession\"", "\"\""),
    ] {
        assert_eq!(Opening::parse(&disagreeing), None, "{disagreeing}");
    }
    let kept = refused.replace("\"fallback\":null", "\"fallback\":\"harness\"");
    assert_eq!(
        Opening::parse(&kept),
        None,
        "a refused open that names a fallback"
    );
    for owner_file in ["false", "true"] {
        let read = refused.replace(
            "\"owner_file\":false",
            &format!("\"owner_file\":{owner_file}"),
        );
        assert_eq!(
            Opening::parse(&read).map(|read| read.open),
            Some(Opened::Refused),
            "{read}"
        );
    }
    assert!(admitted(&open, false, Event::Plain) && !admitted(&open, true, Event::Plain));
    assert!(admitted(&open, true, Event::Replace));
    let warm = Opening {
        open: Opened::Warm,
        ..open
    };
    assert!(!admitted(&warm, false, Event::Plain));

    let pattern = pattern();
    let acts = pattern.acts();
    let mut ledger = ledger_of(lines(&acts[..3], &[9; 3]));
    let line = |seq: usize, op, key, version| Line {
        seq: seq as u64,
        op,
        key,
        version,
        session: 9,
    };
    assert!(follows(&pattern, &ledger));
    assert_eq!(unjudged(&pattern, &ledger), Some(acts[3].key));
    ledger.lines.push(line(3, Op::Fill, 1, 1));
    assert!(
        follows(&pattern, &ledger),
        "a refill of a filled key at its version"
    );
    assert_eq!((filled(&ledger, 1), filled(&ledger, 7)), (Some(1), None));
    ledger.lines.push(line(4, Op::Fill, 1, 2));
    assert!(!follows(&pattern, &ledger), "a refill at another version");
    ledger.lines.pop();
    ledger.lines.push(line(4, Op::Invalidate, 1, 1));
    assert!(
        !follows(&pattern, &ledger),
        "an invalidation behind the pattern's lines"
    );
    ledger.lines.pop();
    ledger.lines.push(line(4, Op::Fill, 9, 1));
    assert!(
        !follows(&pattern, &ledger),
        "a refill of a key with no line"
    );
    let invalidated = acts
        .iter()
        .position(|act| act.op == Op::Invalidate)
        .unwrap();
    let mut behind = ledger_of(lines(&acts[..=invalidated], &vec![9; invalidated + 1]));
    let key = acts[invalidated].key;
    behind.lines.push(line(invalidated + 1, Op::Fill, key, 1));
    assert!(
        !follows(&pattern, &behind),
        "a refill of an invalidated key"
    );
}

/// An open record may carry `warm_reads_peak`: null beside a cold or refused open, and a whole number from 1 to
/// `u32::MAX` beside a warm open. `Opening::parse` returns `None` if `warm_reads_peak` occurs more than once or has an
/// invalid value for that open.
#[test]
fn an_open_record_admits_the_warm_read_peak_beside_a_warm_open_alone() {
    let cold = format!(
        "{{\"authority\":\"fixture\",\"coverage\":\"harness\",\"cycle\":4,\"fallback\":null,\"form\":1,\"format_version\":{},\"generation\":3,\"open\":\"cold\",\"ordinal\":1,\"owner_file\":false,\"reason_code\":\"Open\",\"run\":\"made-run-1\",\"session\":12884901890}}\n",
        crate::storage::recovery::BLOCK_VERSION
    );
    let warm = (cold.replace("\"owner_file\":false", "\"owner_file\":true"))
        .replace("\"cold\"", "\"warm\"");
    let refused = (cold.replace("\"generation\":3", "\"generation\":null"))
        .replace("12884901890", "null")
        .replace("\"cold\"", "\"refused\"")
        .replace("\"Open\"", "\"StaleSession\"");
    let peaked = |line: &str, peak: &str| {
        let (body, _) = line.rsplit_once('}').unwrap();
        format!("{body},\"warm_reads_peak\":{peak}}}\n")
    };
    for line in [&cold, &warm, &refused] {
        assert!(Opening::parse(line).is_some(), "{line}");
    }
    for line in [&cold, &refused] {
        let read = Opening::parse(&peaked(line, "null"));
        assert_eq!(read, Opening::parse(line), "{line}");
    }
    assert_eq!(
        Opening::parse(&peaked(&warm, "null")),
        None,
        "a warm open prints its peak"
    );
    for peak in ["1", "8", "4294967295"] {
        let read = Opening::parse(&peaked(&warm, peak));
        assert_eq!(read, Opening::parse(&warm), "{peak}");
        assert_eq!(Opening::parse(&peaked(&cold, peak)), None, "{peak}");
        assert_eq!(Opening::parse(&peaked(&refused, peak)), None, "{peak}");
    }
    for peak in ["0", "4294967296", "1.5", "-1", "\"8\"", "true", "[8]"] {
        assert_eq!(Opening::parse(&peaked(&warm, peak)), None, "{peak}");
    }
    let twice = peaked(&peaked(&warm, "8"), "8");
    assert_eq!(Opening::parse(&twice), None, "{twice}");
}

/// Rejects a reader that refuses a warm open's two counts, one that takes them beside another open, and one that takes
/// either count alone or a value that is no whole number.
#[test]
fn an_open_record_admits_both_counts_of_a_warm_load_beside_a_warm_open_alone() {
    let version = crate::storage::recovery::BLOCK_VERSION;
    let row = |open: &str, file: bool, installed: &str, omitted: &str| {
        let reason = if open == "refused" { "Refused" } else { "Open" };
        Opening::parse(&format!(
            "{{\"authority\":\"fixture\",\"coverage\":\"harness\",\"cycle\":4,\"fallback\":null,\"form\":1,\"format_version\":{version},\"generation\":3{installed}{omitted},\"open\":\"{open}\",\"ordinal\":1,\"owner_file\":{file},\"reason_code\":\"{reason}\",\"run\":\"made-run-1\",\"session\":12884901890}}\n"
        ))
    };
    let count = |name: &str, value: &str| format!(",\"{name}\":{value}");
    let warm = |installed: &str, omitted: &str| row("warm", true, installed, omitted);
    let plain = warm("", "").expect("premise: a warm open of the fixture owner");
    for (installed, omitted) in [("12", "0"), ("0", "0"), ("0", "18446744073709551615")] {
        let read = warm(&count("installed", installed), &count("omitted", omitted));
        assert_eq!(read.as_ref(), Some(&plain), "{installed} and {omitted}");
    }
    let (installed, omitted) = (count("installed", "12"), count("omitted", "0"));
    assert_eq!(warm(&installed, ""), None);
    assert_eq!(warm("", &omitted), None);
    for other in ["null", "-1", "1.5", "\"12\""] {
        assert_eq!(warm(&count("installed", other), &omitted), None, "{other}");
        assert_eq!(warm(&installed, &count("omitted", other)), None, "{other}");
    }
    assert!(row("cold", false, "", "").is_some(), "premise: a cold open");
    assert_eq!(row("cold", false, &installed, &omitted), None);
    assert!(
        row("refused", true, "", "").is_some(),
        "premise: a refused open"
    );
    assert_eq!(row("refused", true, &installed, &omitted), None);
}

/// Rejects a reader that takes the member `format_id` beside another open than a warm one of the fixture owner, and one that takes another text, a zero ID or a digit count other than 32.
#[test]
fn an_open_record_states_a_line_without_an_id_beside_a_fixture_owner_s_warm_open_alone() {
    let id = "00112233445566778899aabbccddeeff";
    let stated = |line: &str, volume: &str| {
        format!(",\"format_id\":{{\"owner_line\":\"{line}\",\"volume\":\"{volume}\"}}")
    };
    let row = |open: &str, file: bool, words: (&str, &str), member: &str| {
        let version = crate::storage::recovery::BLOCK_VERSION;
        let (authority, coverage) = words;
        format!(
            "{{\"authority\":\"{authority}\",\"coverage\":\"{coverage}\",\"cycle\":4,\"fallback\":null,\"form\":1{member},\"format_version\":{version},\"generation\":3,\"open\":\"{open}\",\"ordinal\":1,\"owner_file\":{file},\"reason_code\":\"Open\",\"run\":\"made-run-1\",\"session\":12884901890}}\n"
        )
    };
    let fixture = ("fixture", "harness");
    let warm = |member: &str| Opening::parse(&row("warm", true, fixture, member));
    let plain = warm("").expect("premise: a warm open of the fixture owner");
    assert_eq!(warm(&stated("stated none", id)), Some(plain));
    let zero = "0".repeat(32);
    let others = [
        stated("stated", id),
        stated("stated none", &zero),
        stated("stated none", &id[2..]),
        stated("stated none", &id.to_uppercase()),
        stated("stated none", &format!("+{}", &id[1..])),
        format!(",\"format_id\":\"{id}\""),
        format!(",\"format_id\":{{\"volume\":\"{id}\"}}"),
        ",\"format_id\":null".to_owned(),
    ];
    for member in others {
        assert_eq!(warm(&member), None, "{member}");
    }
    let member = stated("stated none", id);
    let cold = |member: &str| Opening::parse(&row("cold", false, fixture, member));
    assert!(cold("").is_some(), "premise: a cold open");
    assert_eq!(cold(&member), None);
    let gated = |member: &str| {
        let line = row("warm", false, ("gated", "store"), member);
        Opening::parse(&line.replace("\"Open\"", "\"opened warm\""))
    };
    assert!(gated("").is_some(), "premise: a gated owner's warm open");
    assert_eq!(gated(&member), None);
}

#[test]
fn a_run_outside_the_names_form_is_refused_in_the_open_record_and_the_ledgers_header() {
    let record = |run: &str| {
        format!(
            "{{\"authority\":\"fixture\",\"coverage\":\"harness\",\"cycle\":4,\"fallback\":null,\"form\":1,\"format_version\":{},\"generation\":3,\"open\":\"cold\",\"ordinal\":1,\"owner_file\":false,\"reason_code\":\"Open\",\"run\":\"{run}\",\"session\":12884901890}}\n",
            crate::storage::recovery::BLOCK_VERSION
        )
    };
    let header = |run: &str| format!("{}\n", serde_json::json!(Header::new(run, 4, SEED, KEYS)));
    let longest = "r".repeat(64);
    for run in ["made-run-1", "A.z_0-9", "r", longest.as_str()] {
        assert_eq!(
            Opening::parse(&record(run)).map(|read| read.run),
            Some(run.to_owned()),
            "{run:?}"
        );
        let ledger = Ledger::parse(&header(run), None).unwrap();
        assert_eq!(ledger.header.run, run);
    }
    let past = "r".repeat(65);
    let outside = ["", past.as_str(), "made run", "made/run", "m\u{e4}de"];
    let refused: Vec<(bool, bool)> = (outside.iter())
        .map(|run| {
            (
                Opening::parse(&record(run)).is_none(),
                Ledger::parse(&header(run), None).is_err(),
            )
        })
        .collect();
    assert_eq!(
        refused,
        vec![(true, true); outside.len()],
        "the open record and the ledger's header, for each of {outside:?}"
    );
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    for run in outside {
        let made = Book::create(scratch.path(), &Header::new(run, 4, SEED, KEYS));
        assert!(made.is_err(), "{run:?}");
        assert!(
            !scratch.path().join(LEDGER).exists(),
            "a run outside the form creates no ledger: {run:?}"
        );
    }
    let made = Book::create(scratch.path(), &Header::new(&longest, 4, SEED, KEYS));
    assert!(made.is_ok());
}

#[test]
fn a_case_refuses_answers_and_records_its_rules_cannot_judge() {
    let pattern = pattern();
    let acts = pattern.acts();
    let first = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 4); KEYS as usize],
    ));
    let warm = opening(Opened::Warm, session(3, 6));
    let plain = Scene {
        pattern: &pattern,
        ledger: &first,
        open: &warm,
        clean: false,
        event: Event::Plain,
        peer: None,
        boundary: None,
    };
    let mut moved = misses();
    moved[4] = hit(&pattern, 3, 1);
    assert!(plain.judged(&moved).is_err(), "a hit in another key's slot");

    let returned = opening(Opened::Refused, session(3, 6));
    let back = Scene {
        open: &returned,
        event: Event::Return,
        ..plain
    };
    let mut past = misses();
    past.push(hit(&pattern, 0, 1));
    assert!(back.judged(&past).is_err(), "an answer past the key count");
    assert!(back.judged(&misses()[..3]).is_err(), "a short sweep");
    assert_eq!(back.judged(&[]), Ok(None));

    let skewed = Opening {
        generation: Some(4),
        ..warm.clone()
    };
    for (open, peer) in [(&skewed, None), (&warm, Some(&skewed))] {
        let scene = Scene {
            open,
            event: Event::Successor,
            peer: peer.and_then(|peer| beside(peer, &first)),
            ..plain
        };
        assert!(scene.judged(&misses()).is_err(), "{open:?} {peer:?}");
    }
    let elsewhere = Opening {
        cycle: 5,
        ..warm.clone()
    };
    let foreign = Scene {
        open: &elsewhere,
        ..plain
    };
    assert!(
        foreign.judged(&misses()).is_err(),
        "a ledger of another cycle"
    );

    let peer = opening(Opened::Cold, session(3, 2));
    let mut off = first.clone();
    off.lines.swap(0, 1);
    (off.lines.iter_mut().enumerate()).for_each(|(seq, line)| line.seq = seq as u64);
    let successor = Scene {
        event: Event::Successor,
        peer: beside(&peer, &off),
        boundary: Some(observed(&off, (session(3, 2), session(3, 6)), false)),
        ..plain
    };
    assert!(
        successor.judged(&misses()).is_err(),
        "a peer ledger off the pattern"
    );
}

#[test]
fn a_hit_is_intact_only_at_its_class_length_and_a_class_past_one_gib_is_refused() {
    let pattern = pattern();
    let key = 3;
    let whole = pattern.content(key, 1);
    assert!(pattern.intact(key, 1, &whole));
    let short = &whole[..whole.len() - 1];
    let mut long = whole.clone();
    long.push(0);
    for bytes in [short, &long[..]] {
        let answer = Answer::hit(&pattern, key, 1, bytes, Some(0));
        assert!(
            matches!(&answer, Answer::Hit(hit) if !hit.intact()),
            "{}",
            bytes.len()
        );
    }
    let limit = super::inputs::MAX_RECORD as usize;
    let at = |metadata, body| vec![Class { metadata, body }];
    assert!(Pattern::new(SEED, KEYS, at(0, limit), &[1]).is_ok());
    assert!(Pattern::new(SEED, KEYS, at(64, limit - 64), &[1]).is_ok());
    assert!(Pattern::new(SEED, KEYS, at(1, limit), &[1]).is_err());
    assert!(Pattern::new(SEED, KEYS, at(usize::MAX, 1), &[1]).is_err());
}

#[test]
fn rule_3_lifts_for_a_former_alone_behind_a_peer_that_opened() {
    let pattern = pattern();
    let acts = pattern.acts();
    let first = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 4); KEYS as usize],
    ));
    let warm = opening(Opened::Warm, session(3, 6));
    let later = Opening {
        reason_code: "store".to_owned(),
        ..opening(Opened::Refused, session(3, 8))
    };
    let unwritten = ledger_of(Vec::new());
    let behind = Scene {
        pattern: &pattern,
        ledger: &first,
        open: &warm,
        clean: true,
        event: Event::Successor,
        peer: beside(&later, &unwritten),
        boundary: Some(observed(&first, (session(3, 6), session(3, 8)), true)),
    };
    assert_eq!(behind.verdict(&misses()), Some("3"), "a refused peer");
    let unbounded = Scene {
        boundary: None,
        ..behind
    };
    assert_eq!(
        unbounded.verdict(&misses()),
        Some("3"),
        "a refused peer, with no boundary"
    );
}

#[test]
fn rule_3_demands_a_hit_of_each_key_whose_last_line_is_a_fill() {
    let pattern = pattern();
    let acts = pattern.acts();
    let whole = ledger_of(lines(&acts, &vec![session(3, 4); acts.len()]));
    let warm = opening(Opened::Warm, session(3, 6));
    let scene = Scene {
        pattern: &pattern,
        ledger: &whole,
        open: &warm,
        clean: true,
        event: Event::Plain,
        peer: None,
        boundary: None,
    };
    let answered: Vec<Answer> = (0..KEYS)
        .map(|key| match pattern.fate(key) {
            Fate::Invalidated => Answer::Miss,
            _ => hit(&pattern, key, pattern.issued(key)),
        })
        .collect();
    assert_eq!(scene.verdict(&answered), None);
    let gone = (0..KEYS)
        .find(|&key| pattern.fate(key) == Fate::Invalidated)
        .unwrap();
    assert_eq!(filled(&whole, gone), None);
    let twice = (0..KEYS)
        .find(|&key| pattern.fate(key) == Fate::Twice)
        .unwrap();
    let mut missed = answered.clone();
    missed[twice as usize] = Answer::Miss;
    assert_eq!(scene.verdict(&missed), Some("3"));
}

#[test]
fn a_whole_unterminated_last_row_is_dropped_and_cut() {
    let _quiet = spawn_quiet();
    let header = Header::new("made-run-1", 4, SEED, KEYS);
    let row = |seq| {
        serde_json::to_string(&Line {
            seq,
            op: Op::Fill,
            key: seq,
            version: 1,
            session: session(3, 2),
        })
        .unwrap()
    };
    let text = format!("{}\n{}\n{}", serde_json::json!(header), row(0), row(1));
    assert_eq!(Ledger::parse(&text, Some(&header)).unwrap().lines.len(), 1);
    let scratch = Scratch::new();
    std::fs::write(scratch.path().join(LEDGER), &text).unwrap();
    let (ledger, _) = Book::open(scratch.path(), &header).unwrap().unwrap();
    assert_eq!(ledger.lines.len(), 1);
    let kept = std::fs::read_to_string(scratch.path().join(LEDGER)).unwrap();
    assert_eq!(kept, format!("{}\n{}\n", serde_json::json!(header), row(0)));
}

fn six(scene: &Scene<'_>, answers: &[Answer]) -> Result<(), Six> {
    Case {
        pattern: scene.pattern,
        ledger: scene.ledger,
        open: scene.open,
        clean: scene.clean,
        answers,
        event: scene.event,
        peer: scene.peer,
        boundary: scene.boundary,
    }
    .successor()
    .unwrap()
}

#[test]
fn rule_6_decides_each_clause_and_a_cover_split_across_the_two_ledgers() {
    let pattern = pattern();
    let acts = pattern.acts();
    let former = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 2); KEYS as usize],
    ));
    let based = pattern.clone().starting_at(2).unwrap();
    let later = based.acts();
    let at = (later.iter())
        .position(|act| act.op == Op::Invalidate)
        .unwrap();
    let key = later[at].key;
    let own = ledger_of(lines(&later[..=at], &vec![session(3, 6); at + 1]));
    let warm = opening(Opened::Warm, session(3, 6));
    let peer = opening(Opened::Cold, session(3, 2));
    let successor = Scene {
        pattern: &based,
        ledger: &own,
        open: &warm,
        clean: false,
        event: Event::Successor,
        peer: beside(&peer, &former),
        boundary: Some(observed(&former, (session(3, 2), session(3, 6)), false)),
    };
    assert_eq!(six(&successor, &misses()), Ok(()));
    let mut stale = misses();
    stale[key as usize] = hit(&based, key, 1);
    assert_eq!(
        six(&successor, &stale),
        Err(Six::Covered),
        "the fill stands in the former's ledger and the invalidation in the successor's"
    );

    let missing = Scene {
        peer: None,
        boundary: Some(observed(
            &ledger_of(Vec::new()),
            (session(3, 2), session(3, 6)),
            false,
        )),
        ..successor
    };
    assert_eq!(six(&missing, &misses()), Err(Six::Peer));
    let twin = opening(Opened::Cold, session(3, 6));
    let equal = Scene {
        peer: beside(&twin, &former),
        ..successor
    };
    assert_eq!(six(&equal, &misses()), Err(Six::Peer));
    let refused = opening(Opened::Refused, session(3, 6));
    let unopened = Scene {
        open: &refused,
        ..successor
    };
    assert_eq!(
        six(&unopened, &[]),
        Err(Six::Peer),
        "the case's own open is refused under the higher session"
    );
    let shared = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 6); KEYS as usize],
    ));
    let sharing = Scene {
        peer: beside(&peer, &shared),
        boundary: Some(observed(&shared, (session(3, 2), session(3, 6)), false)),
        ..successor
    };
    assert_eq!(six(&sharing, &misses()), Err(Six::Sessions));
    let mut mixed = vec![session(3, 6); at + 1];
    mixed[0] = session(3, 2);
    let borrowed = ledger_of(lines(&later[..=at], &mixed));
    let borrowing = Scene {
        ledger: &borrowed,
        ..successor
    };
    assert_eq!(
        six(&borrowing, &misses()),
        Err(Six::Sessions),
        "the successor's ledger holds a line under the former's session"
    );

    let newer = opening(Opened::Cold, session(3, 8));
    let first = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 4); KEYS as usize],
    ));
    let empty = ledger_of(Vec::new());
    let old = Scene {
        pattern: &pattern,
        ledger: &first,
        peer: beside(&newer, &empty),
        boundary: Some(observed(&first, (session(3, 6), session(3, 8)), true)),
        ..successor
    };
    assert_eq!(six(&old, &misses()), Ok(()));
    let mut answered = misses();
    answered[0] = hit(&pattern, 0, 1);
    assert_eq!(
        six(&old, &answered),
        Err(Six::Sessions),
        "the former's cell hits"
    );
}

/// Rule 6 rejects a ledger line whose session equals the peer's open session, even when the peer's ledger is empty.
#[test]
fn rule_6_refuses_a_line_of_one_owner_under_the_other_owners_open_session() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let later = based.acts();
    let empty = ledger_of(Vec::new());
    let (old, new) = (session(3, 2), session(3, 6));
    let (cold, later_open) = (opening(Opened::Cold, old), opening(Opened::Cold, new));
    let shared = ledger_of(lines(&later[..1], &[old]));
    let apart = ledger_of(lines(&later[..1], &[session(3, 4)]));
    let successor = |ledger| Scene {
        pattern: &based,
        ledger,
        open: &later_open,
        clean: false,
        event: Event::Successor,
        peer: beside(&cold, &empty),
        boundary: Some(observed(&empty, (old, new), false)),
    };
    assert_eq!(
        six(&successor(&shared), &misses()),
        Err(Six::Sessions),
        "the successor's one line stands under the former's open session"
    );
    assert_eq!(six(&successor(&apart), &misses()), Ok(()));

    let former = |theirs| Scene {
        pattern: &pattern,
        ledger: &empty,
        open: &cold,
        clean: false,
        event: Event::Successor,
        peer: beside(&later_open, theirs),
        boundary: Some(observed(&empty, (old, new), true)),
    };
    assert_eq!(
        six(&former(&shared), &misses()),
        Err(Six::Sessions),
        "the same two records judged from the former's side"
    );
    assert_eq!(six(&former(&apart), &misses()), Ok(()));
    assert_eq!(successor(&shared).verdict(&misses()), Some("6"));
    assert_eq!(former(&shared).verdict(&misses()), Some("6"));
    assert_eq!(successor(&apart).verdict(&misses()), None);
    assert_eq!(former(&apart).verdict(&misses()), None);

    let earlier = ledger_of(lines(&pattern.acts()[..1], &[session(2, 2)]));
    let behind = |ledger| Scene {
        peer: beside(&cold, &earlier),
        boundary: Some(observed(&earlier, (old, new), false)),
        ..successor(ledger)
    };
    assert_eq!(
        six(&behind(&shared), &misses()),
        Err(Six::Sessions),
        "the former's rows stand under an earlier session alone, and its open session in its record"
    );
    assert_eq!(behind(&shared).verdict(&misses()), Some("6"));
    assert_eq!(six(&behind(&apart), &misses()), Ok(()));
}

#[test]
fn a_pattern_draws_its_fates_in_thirds_and_its_classes_by_weight_and_seed() {
    let keys = 30_000;
    let pattern = Pattern::new(SEED, keys, classes(), &[1, 3]).unwrap();
    let count = |holds: &dyn Fn(u64) -> bool| (0..keys).filter(|&key| holds(key)).count();
    for fate in [Fate::Once, Fate::Twice, Fate::Invalidated] {
        let drawn = count(&|key| pattern.fate(key) == fate);
        assert!((9_000..11_000).contains(&drawn), "{fate:?} {drawn}");
    }
    let large = count(&|key| pattern.class(key) == 1);
    assert!((21_500..23_500).contains(&large), "{large}");
    let other = Pattern::new(SEED + 1, keys, classes(), &[1, 3]).unwrap();
    let moved = count(&|key| pattern.class(key) != other.class(key));
    assert!(moved > 5_000, "another seed draws other classes: {moved}");
    let fates = count(&|key| pattern.fate(key) != other.fate(key));
    assert!(fates > 10_000, "another seed draws other fates: {fates}");
}

#[test]
fn each_admissibility_term_refuses_its_own_case() {
    let pattern = pattern();
    let acts = pattern.acts();
    let first = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 4); KEYS as usize],
    ));
    let warm = opening(Opened::Warm, session(3, 6));
    let peer = opening(Opened::Cold, session(3, 2));
    let former = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 2); KEYS as usize],
    ));
    let successor = Scene {
        pattern: &pattern,
        ledger: &first,
        open: &warm,
        clean: false,
        event: Event::Successor,
        peer: beside(&peer, &former),
        boundary: Some(observed(&former, (session(3, 2), session(3, 6)), false)),
    };
    assert!(successor.judged(&misses()).is_ok());
    let mut unactivated = former.clone();
    unactivated.lines[0].session = 3 << 32;
    let mut counted = former.clone();
    counted.header.keys += 1;
    let mut cycled = former.clone();
    cycled.header.cycle += 1;
    for (what, theirs) in [
        ("an unactivated peer line", &unactivated),
        ("a peer of another key count", &counted),
        ("a peer of another cycle", &cycled),
    ] {
        let scene = Scene {
            peer: beside(&peer, theirs),
            ..successor
        };
        assert!(scene.judged(&misses()).is_err(), "{what}");
    }
    let empty = ledger_of(Vec::new());
    let cold = opening(Opened::Cold, session(4, 2));
    for event in [Event::Replace, Event::Cut] {
        let scene = Scene {
            ledger: &empty,
            open: &cold,
            event,
            peer: None,
            boundary: None,
            ..successor
        };
        assert!(
            scene.verdict(&misses()).is_some(),
            "{event:?} over an empty ledger"
        );
    }
}

#[test]
fn rule_6_holds_the_successors_versions_above_the_formers_and_rule_1_credits_a_formers_fill() {
    let pattern = pattern();
    let keys = KEYS as usize;
    let based = pattern.clone().starting_at(2).unwrap();
    let peer = opening(Opened::Cold, session(3, 2));
    let former = ledger_of(lines(&pattern.acts()[..keys], &vec![session(3, 2); keys]));
    let own = ledger_of(lines(&based.acts()[..keys], &vec![session(3, 6); keys]));
    let cold = opening(Opened::Cold, session(3, 6));
    let above = Scene {
        pattern: &based,
        ledger: &own,
        open: &cold,
        clean: false,
        event: Event::Successor,
        peer: beside(&peer, &former),
        boundary: Some(observed(&former, (session(3, 2), session(3, 6)), false)),
    };
    assert_eq!(above.verdict(&misses()), None);
    let repeated = ledger_of(lines(&pattern.acts()[..keys], &vec![session(3, 6); keys]));
    let again = Scene {
        pattern: &pattern,
        ledger: &repeated,
        ..above
    };
    assert_eq!(again.verdict(&misses()), Some("6"));
    let case = Case {
        pattern: again.pattern,
        ledger: again.ledger,
        open: again.open,
        clean: again.clean,
        answers: &misses(),
        event: again.event,
        peer: again.peer,
        boundary: again.boundary,
    };
    assert_eq!(case.successor(), Ok(Err(Six::Version)));
    let unwritten = ledger_of(Vec::new());
    let lost = Scene {
        pattern: &pattern,
        ledger: &unwritten,
        ..above
    };
    assert_eq!(
        lost.verdict(&misses()),
        Some("6"),
        "the pattern repeats a version"
    );

    let empty = Scene {
        ledger: &unwritten,
        ..above
    };
    let mut inherited = misses();
    inherited[1] = hit(&based, 1, 1);
    assert_eq!(
        empty.verdict(&inherited),
        None,
        "a version the former issued"
    );
    let one = ledger_of(lines(&pattern.acts()[..1], &[session(3, 2)]));
    let unissued = Scene {
        peer: beside(&peer, &one),
        boundary: Some(observed(&one, (session(3, 2), session(3, 6)), false)),
        ..empty
    };
    assert_eq!(
        unissued.verdict(&inherited),
        None,
        "the former's first unwritten fill, whose line may be lost"
    );
    let mut beyond = misses();
    beyond[2] = hit(&based, 2, 1);
    assert_eq!(
        unissued.verdict(&beyond),
        Some("1"),
        "a fill behind the former's next act"
    );
    let mut torn = misses();
    torn[1] = Answer::hit(&based, 1, 1, &based.content(1, 2), Some(0));
    assert_eq!(
        unissued.verdict(&torn),
        Some("1"),
        "other bytes at the former's first unwritten fill"
    );
    let refilled = ledger_of(lines(&based.acts()[..2], &[session(3, 6); 2]));
    let above_it = Scene {
        ledger: &refilled,
        ..unissued
    };
    assert_eq!(
        above_it.verdict(&inherited),
        Some("1"),
        "below the successor's own recorded fill of the key"
    );
    let plain = Scene {
        event: Event::Plain,
        ..empty
    };
    assert_eq!(
        plain.verdict(&inherited),
        Some("1"),
        "a plain case reads its own fills"
    );
}

/// The former's first unwritten act may be acknowledged with its ledger line lost, so rule 6 holds the successor's versions above that act's version too.
#[test]
fn rule_6_counts_the_formers_first_unwritten_act_in_the_version_floor() {
    let pattern = pattern();
    let acts = pattern.acts();
    let at = acts.iter().position(|act| act.version == 2).unwrap();
    let peer = opening(Opened::Cold, session(3, 2));
    let warm = opening(Opened::Warm, session(3, 6));
    let own = ledger_of(Vec::new());
    let answers = misses();
    let judged = |written: usize, base: u64| {
        let former = ledger_of(lines(&acts[..written], &vec![session(3, 2); written]));
        let based = pattern.clone().starting_at(base).unwrap();
        Case {
            pattern: &based,
            ledger: &own,
            open: &warm,
            clean: false,
            answers: &answers,
            event: Event::Successor,
            peer: beside(&peer, &former),
            boundary: Some(observed(&former, (session(3, 2), session(3, 6)), false)),
        }
        .successor()
    };
    assert_eq!(
        judged(at, 2),
        Ok(Err(Six::Version)),
        "the former's next act is a fill at version 2, with no line"
    );
    assert_eq!(judged(at, 3), Ok(Ok(())));
    assert_eq!(
        judged(at + 1, 2),
        Ok(Err(Six::Version)),
        "the same fill, recorded"
    );
    assert_eq!(
        judged(at - 1, 2),
        Ok(Ok(())),
        "the former's next act is an invalidation at version 1"
    );

    let sided = |written: usize, base: u64| {
        let former = ledger_of(lines(&acts[..written], &vec![session(3, 2); written]));
        let based = pattern.clone().starting_at(base).unwrap();
        let theirs = ledger_of(lines(&based.acts()[..1], &[session(3, 6)]));
        Case {
            pattern: &pattern,
            ledger: &former,
            open: &peer,
            clean: false,
            answers: &answers,
            event: Event::Successor,
            peer: beside(&warm, &theirs),
            boundary: Some(observed(&former, (session(3, 2), session(3, 6)), true)),
        }
        .successor()
    };
    assert_eq!(
        sided(at, 2),
        Ok(Err(Six::Version)),
        "judged from the former's side, whose own next act is the fill at version 2"
    );
    assert_eq!(sided(at, 3), Ok(Ok(())));
    assert_eq!(sided(at - 1, 2), Ok(Ok(())));

    let none = ledger_of(Vec::new());
    let started = |base: u64, own: u64, answers: &[Answer]| {
        let based = pattern.clone().starting_at(own).unwrap();
        Case {
            pattern: &based,
            ledger: &none,
            open: &warm,
            clean: false,
            answers,
            event: Event::Successor,
            peer: Some(Peer {
                open: &peer,
                ledger: &none,
                base,
            }),
            boundary: Some(observed(&none, (session(3, 2), session(3, 6)), false)),
        }
        .verdict()
    };
    assert_eq!(
        started(3, 3, &answers),
        Ok(Some("6")),
        "an empty former ledger's first fill stands at the caller's base"
    );
    assert_eq!(started(3, 4, &answers), Ok(None));
    let at = |key: usize, version| {
        let mut answers = misses();
        answers[key] = hit(&pattern, key as u64, version);
        answers
    };
    assert_eq!(
        started(3, 4, &at(0, 3)),
        Ok(None),
        "the former's first fill"
    );
    assert_eq!(
        started(3, 4, &at(0, 1)),
        Ok(Some("1")),
        "a version under the base"
    );
    assert_eq!(started(3, 4, &at(1, 3)), Ok(Some("1")), "the second fill");
    let peers = |refusal: &str| Err(format!("the peer's pattern: {refusal}"));
    let unbased = "the pattern's base version is 0 or leaves no second version";
    assert_eq!(started(0, 4, &answers), peers(unbased), "a base of 0");
    assert_eq!(
        started(u64::MAX, 4, &answers),
        peers(unbased),
        "a base with no second version"
    );
    assert_eq!(started(u64::MAX - 1, 4, &answers), Ok(Some("6")));
}

#[test]
fn a_former_acknowledgment_behind_the_mark_fails_rule_6_and_one_ahead_of_it_passes() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let peer = opening(Opened::Cold, session(3, 2));
    let former = ledger_of(lines(&pattern.acts()[..6], &[session(3, 2); 6]));
    let own = ledger_of(Vec::new());
    let warm = opening(Opened::Warm, session(3, 6));
    let answers = misses();
    let marked = |last_seq| Case {
        pattern: &based,
        ledger: &own,
        open: &warm,
        clean: false,
        answers: &answers,
        event: Event::Successor,
        peer: beside(&peer, &former),
        boundary: Some(
            takeover((session(3, 2), session(3, 6)), Some(last_seq), &[])
                .boundary(B)
                .unwrap(),
        ),
    };
    assert_eq!(marked(4).successor(), Ok(Err(Six::Late)));
    assert_eq!(marked(5).successor(), Ok(Ok(())));
}

#[test]
fn a_mark_past_the_former_ledgers_last_line_is_refused_ahead_of_rule_6() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let acts = pattern.acts();
    let at = (acts.iter())
        .position(|act| act.op == Op::Invalidate)
        .unwrap();
    let key = acts[at].key;
    let whole = ledger_of(lines(&acts[..=at], &vec![session(3, 2); at + 1]));
    let cut = ledger_of(lines(&acts[..at], &vec![session(3, 2); at]));
    let empty = ledger_of(Vec::new());
    let warm = opening(Opened::Warm, session(3, 6));
    let peer = opening(Opened::Cold, session(3, 2));
    let successor = Scene {
        pattern: &based,
        ledger: &empty,
        open: &warm,
        clean: false,
        event: Event::Successor,
        peer: beside(&peer, &whole),
        boundary: Some(observed(&whole, (session(3, 2), session(3, 6)), false)),
    };
    let mut stale = misses();
    stale[key as usize] = hit(&based, key, 1);
    assert_eq!(
        successor.verdict(&stale),
        Some("6"),
        "the former's ledger holds the invalidation of the hit's version"
    );
    let marked = Scene {
        peer: beside(&peer, &cut),
        ..successor
    };
    let refused = marked.judged(&stale).unwrap_err();
    assert_eq!(
        refused,
        "the takeover boundary marks a line the former's ledger does not hold"
    );
    let case = Case {
        pattern: marked.pattern,
        ledger: marked.ledger,
        open: marked.open,
        clean: marked.clean,
        answers: &stale,
        event: marked.event,
        peer: marked.peer,
        boundary: marked.boundary,
    };
    assert_eq!(case.history(), Err(refused));
    let held = Scene {
        boundary: Some(observed(&cut, (session(3, 2), session(3, 6)), false)),
        ..marked
    };
    assert_eq!(
        held.verdict(&misses()),
        None,
        "a mark at the former ledger's last line"
    );
    let unwritten = Scene {
        peer: beside(&peer, &empty),
        boundary: Some(
            takeover((session(3, 2), session(3, 6)), Some(0), &[])
                .boundary(B)
                .unwrap(),
        ),
        ..successor
    };
    assert_eq!(
        unwritten.judged(&misses()),
        Err("the takeover boundary marks a line the former's ledger does not hold".to_owned()),
        "a mark on an empty former ledger"
    );

    let first = opening(Opened::Warm, session(3, 2));
    let second = opening(Opened::Cold, session(3, 6));
    let former = Scene {
        pattern: &pattern,
        ledger: &cut,
        open: &first,
        clean: false,
        event: Event::Successor,
        peer: beside(&second, &empty),
        boundary: Some(observed(&whole, (session(3, 2), session(3, 6)), true)),
    };
    assert_eq!(
        former.judged(&misses()),
        Err("the takeover boundary marks a line the former's ledger does not hold".to_owned()),
        "the case's own ledger is the former's"
    );
    let held = Scene {
        boundary: Some(observed(&cut, (session(3, 2), session(3, 6)), true)),
        ..former
    };
    assert_eq!(held.verdict(&misses()), None);
    let mark = "the takeover boundary marks a line the former's ledger does not hold";
    let alone = Scene {
        peer: None,
        ..former
    };
    assert_eq!(
        alone.judged(&misses()),
        Err(mark.to_owned()),
        "a lone former's own ledger does not hold the mark"
    );
    let alone = Scene { peer: None, ..held };
    assert_eq!(
        alone.judged(&misses()),
        Ok(Some("3")),
        "a lone former's own ledger holds the mark; with no peer rule 3 is not lifted"
    );
    let alone = Scene {
        peer: None,
        ..successor
    };
    let lone = "the takeover boundary marks a line, and the case holds no former's ledger";
    assert_eq!(
        alone.judged(&misses()),
        Err(lone.to_owned()),
        "a lone successor holds no former ledger for the boundary's mark"
    );
    let unmarked = Scene {
        boundary: Some(observed(&empty, (session(3, 2), session(3, 6)), false)),
        ..alone
    };
    assert_eq!(
        unmarked.judged(&misses()),
        Ok(Some("6")),
        "a lone successor under a boundary that marks no line reaches rule 6"
    );
    let written = ledger_of(lines(&based.acts()[..1], &[session(3, 6)]));
    let holding = Scene {
        ledger: &written,
        boundary: Some(
            takeover((session(3, 2), session(3, 6)), Some(0), &[])
                .boundary(B)
                .unwrap(),
        ),
        ..alone
    };
    assert_eq!(
        holding.judged(&misses()),
        Err(lone.to_owned()),
        "a lone successor whose own ledger holds a line at the mark's sequence number"
    );
}

#[test]
fn a_takeover_gives_each_of_its_two_cells_its_boundary_and_refuses_a_third_cell_and_one_cell_named_twice()
 {
    let replies = [(Op::Get, Outcome::Miss)];
    let pair = (session(3, 2), session(3, 6));
    let record = takeover(pair, Some(4), &replies);
    let seen = |here: bool| {
        format!(
            "Boundary {{ here: {here}, former: {}, successor: Some(({}, Apart)), last_seq: Some(4), marked: Some(4), probed: None, replies: [(Get, Miss)], silent: false, ended: None }}",
            pair.0, pair.1
        )
    };
    let shown = |cell| {
        record
            .boundary(cell)
            .map(|boundary| format!("{boundary:?}"))
    };
    assert_eq!(shown(A), Ok(seen(true)), "the former's cell");
    assert_eq!(shown(B), Ok(seen(false)), "the successor's cell");
    assert_eq!(
        record.boundary(Cell("c")),
        Err("the takeover names another pair of cells than the judged cell's".to_owned())
    );
    let twice = Takeover {
        successor: Tenure {
            cell: A,
            session: pair.1,
        },
        ..record
    };
    for cell in [A, B] {
        assert_eq!(
            twice.boundary(cell),
            Err("the takeover names one cell as its former and its successor".to_owned()),
            "{cell:?}"
        );
    }
}

#[test]
fn a_former_ledger_whose_sessions_fall_as_its_sequence_rises_is_refused_ahead_of_rule_6() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let peer = opening(Opened::Cold, session(3, 4));
    let own = ledger_of(Vec::new());
    let warm = opening(Opened::Warm, session(3, 6));
    let answers = misses();
    let judged = |sessions: &[u64]| {
        let former = ledger_of(lines(&pattern.acts()[..2], sessions));
        let case = Case {
            pattern: &based,
            ledger: &own,
            open: &warm,
            clean: false,
            answers: &answers,
            event: Event::Successor,
            peer: beside(&peer, &former),
            boundary: Some(observed(&former, (session(3, 4), session(3, 6)), false)),
        };
        (case.successor(), case.history())
    };
    let refused = "a ledger's sessions fall as its sequence rises".to_owned();
    assert_eq!(
        judged(&[session(3, 4), session(3, 2)]),
        (Err(refused.clone()), Err(refused))
    );
    assert_eq!(
        judged(&[session(3, 2), session(3, 4)]),
        (Ok(Ok(())), Ok(()))
    );
}

#[test]
fn a_cases_own_ledger_whose_sessions_fall_as_its_sequence_rises_is_refused() {
    let pattern = pattern();
    let open = opening(Opened::Cold, session(3, 4));
    let answers = misses();
    let judged = |sessions: &[u64]| {
        let ledger = ledger_of(lines(&pattern.acts()[..2], sessions));
        let case = Case {
            pattern: &pattern,
            ledger: &ledger,
            open: &open,
            clean: false,
            answers: &answers,
            event: Event::Plain,
            peer: None,
            boundary: None,
        };
        (case.verdict(), case.history())
    };
    let refused = "a ledger's sessions fall as its sequence rises".to_owned();
    assert_eq!(
        judged(&[session(3, 4), session(3, 2)]),
        (Err(refused.clone()), Err(refused))
    );
    assert_eq!(judged(&[session(3, 2), session(3, 4)]), (Ok(None), Ok(())));
}

#[test]
fn rule_6_refuses_a_former_line_under_a_session_above_the_successors() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let acts = pattern.acts();
    let (old, new) = (session(3, 2), session(3, 6));
    let (cold, warm) = (opening(Opened::Cold, old), opening(Opened::Warm, new));
    let own = ledger_of(Vec::new());
    let judged = |last: u64| {
        let former = ledger_of(lines(&acts[..2], &[old, last]));
        let scene = Scene {
            pattern: &based,
            ledger: &own,
            open: &warm,
            clean: false,
            event: Event::Successor,
            peer: beside(&cold, &former),
            boundary: Some(observed(&former, (old, new), false)),
        };
        six(&scene, &misses())
    };
    assert_eq!(
        judged(session(3, 8)),
        Err(Six::Sessions),
        "a former line ahead of the mark, under a session of neither open and above the successor's"
    );
    assert_eq!(
        judged(session(3, 4)),
        Ok(()),
        "the same line under a session between the two opens'"
    );
    assert_eq!(
        judged(new),
        Err(Six::Sessions),
        "a former line at the successor's open session"
    );
}

#[test]
fn rule_6_holds_the_successor_ledgers_versions_above_the_formers_by_the_ledger_alone() {
    let pattern = pattern();
    let keys = KEYS as usize;
    let (old, new) = (session(3, 2), session(3, 6));
    let (cold, warm) = (opening(Opened::Cold, old), opening(Opened::Warm, new));
    let own = ledger_of(lines(&pattern.acts()[..keys], &vec![old; keys]));
    let answers = misses();
    let judged = |base: u64| {
        let based = pattern.clone().starting_at(base).unwrap();
        let theirs = ledger_of(lines(&based.acts()[..1], &[new]));
        Case {
            pattern: &pattern,
            ledger: &own,
            open: &cold,
            clean: false,
            answers: &answers,
            event: Event::Successor,
            peer: beside(&warm, &theirs),
            boundary: Some(observed(&own, (old, new), true)),
        }
        .successor()
    };
    assert_eq!(
        judged(1),
        Ok(Err(Six::Version)),
        "the case's pattern is the former's, so the successor's ledger alone repeats the version"
    );
    assert_eq!(judged(2), Ok(Ok(())));
}

#[test]
fn a_hit_is_judged_only_in_its_own_slot_under_the_cases_seed_and_class_length() {
    let pattern = pattern();
    let acts = pattern.acts();
    let first = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 4); KEYS as usize],
    ));
    let warm = opening(Opened::Warm, session(3, 6));
    let plain = Scene {
        pattern: &pattern,
        ledger: &first,
        open: &warm,
        clean: false,
        event: Event::Plain,
        peer: None,
        boundary: None,
    };
    let sweep: Vec<Answer> = (0..KEYS).map(|key| hit(&pattern, key, 1)).collect();
    assert_eq!(plain.judged(&sweep), Ok(None));
    assert!(matches!(&sweep[5], Answer::Hit(hit) if (hit.version(), hit.at_us()) == (1, Some(0))));
    let mut swapped = sweep.clone();
    swapped.swap(0, 1);
    assert!(
        plain.judged(&swapped).is_err(),
        "two intact hits transposed"
    );
    let records = Case {
        pattern: &pattern,
        ledger: &first,
        open: &warm,
        clean: false,
        answers: &swapped,
        event: Event::Plain,
        peer: None,
        boundary: None,
    };
    assert_eq!(records.history(), Ok(()), "the history reads no answer");
    let reseeded = Pattern::new(SEED + 1, KEYS, classes(), &[1, 3]).unwrap();
    let longer: Vec<Class> = (classes().into_iter())
        .map(|class| Class {
            body: class.body + 1,
            ..class
        })
        .collect();
    let lengthened = Pattern::new(SEED, KEYS, longer, &[1, 3]).unwrap();
    assert_eq!(lengthened.class(2), pattern.class(2));
    for (other, what) in [(&reseeded, "another seed"), (&lengthened, "another length")] {
        let mut answers = sweep.clone();
        answers[2] = hit(other, 2, 1);
        assert!(
            matches!(&answers[2], Answer::Hit(hit) if hit.intact()),
            "{what}"
        );
        assert!(plain.judged(&answers).is_err(), "{what}");
    }
}

#[test]
fn a_peer_ledger_with_an_invalidation_off_the_pattern_is_refused() {
    let pattern = pattern();
    let acts = pattern.acts();
    let first = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 6); KEYS as usize],
    ));
    let warm = opening(Opened::Warm, session(3, 6));
    let peer = opening(Opened::Cold, session(3, 2));
    let line = |seq, op, key| Line {
        seq,
        op,
        key,
        version: 1,
        session: session(3, 2),
    };
    let whole = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 2); KEYS as usize],
    ));
    let second = ledger_of(vec![line(0, Op::Fill, 0), line(1, Op::Invalidate, 0)]);
    let leading = ledger_of(vec![line(0, Op::Invalidate, 0)]);
    let invalidated = KEYS as usize + 1;
    assert_eq!(acts[invalidated - 1].op, Op::Invalidate);
    let legal = ledger_of(lines(
        &acts[..invalidated],
        &[session(3, 2); KEYS as usize + 1],
    ));
    for (theirs, admitted) in [
        (&whole, true),
        (&legal, true),
        (&second, false),
        (&leading, false),
    ] {
        let scene = Scene {
            pattern: &pattern,
            ledger: &first,
            open: &warm,
            clean: false,
            event: Event::Successor,
            peer: beside(&peer, theirs),
            boundary: Some(observed(theirs, (session(3, 2), session(3, 6)), false)),
        };
        assert_eq!(scene.judged(&misses()).is_ok(), admitted, "{theirs:?}");
    }
}

#[test]
fn a_hand_built_record_with_a_contradicting_generation_or_seq_is_refused() {
    fn judged(
        pattern: &Pattern,
        (ledger, open): (&Ledger, &Opening),
        event: Event,
        peer: Option<Peer<'_>>,
    ) -> Result<Option<&'static str>, String> {
        let answers = misses();
        let case = Case {
            pattern,
            ledger,
            open,
            clean: false,
            answers: &answers,
            event,
            peer,
            boundary: None,
        };
        assert_eq!(case.history().is_ok(), case.verdict().is_ok());
        case.verdict()
    }
    let pattern = pattern();
    let acts = pattern.acts();
    let first = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 4); KEYS as usize],
    ));
    let cold = |session, generation| Opening {
        generation: Some(generation),
        ..opening(Opened::Cold, session)
    };
    let same = cold(session(3, 8), 3);
    let raised = cold(session(4, 2), 4);
    assert_eq!(
        judged(&pattern, (&first, &same), Event::Cut, None),
        Ok(None)
    );
    assert_eq!(
        judged(&pattern, (&first, &raised), Event::Replace, None),
        Ok(None)
    );
    let concealed = cold(session(4, 2), 3);
    assert!(
        judged(&pattern, (&first, &concealed), Event::Cut, None).is_err(),
        "a concealed increase"
    );
    let fabricated = cold(session(3, 8), 4);
    assert!(
        judged(&pattern, (&first, &fabricated), Event::Replace, None).is_err(),
        "a fabricated increase"
    );

    let mut shifted = first.clone();
    (shifted.lines.iter_mut()).for_each(|line| line.seq += 1);
    assert!(
        judged(&pattern, (&shifted, &same), Event::Cut, None).is_err(),
        "an own seq off its index"
    );
    let peer = opening(Opened::Cold, session(3, 2));
    let mut theirs = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 2); KEYS as usize],
    ));
    let (own, warm) = (ledger_of(Vec::new()), opening(Opened::Warm, session(3, 6)));
    let peered = beside(&peer, &theirs);
    assert!(judged(&pattern, (&own, &warm), Event::Successor, peered).is_ok());
    theirs.lines[3].seq = 7;
    let peered = beside(&peer, &theirs);
    assert!(
        judged(&pattern, (&own, &warm), Event::Successor, peered).is_err(),
        "a peer seq off its index"
    );
}

#[test]
fn a_reply_of_another_length_or_a_flipped_last_byte_fails_rule_1() {
    let odd = Pattern::new(
        SEED,
        KEYS,
        vec![Class {
            metadata: 3,
            body: 10,
        }],
        &[1],
    )
    .unwrap();
    let whole = odd.content(5, 1);
    assert_eq!(whole.len(), 13);
    assert!(odd.intact(5, 1, &whole));
    let mut flipped = whole.clone();
    *flipped.last_mut().unwrap() ^= 1;
    assert!(
        !odd.intact(5, 1, &flipped),
        "the last byte of a partial word"
    );

    let pattern = pattern();
    let acts = pattern.acts();
    let first = ledger_of(lines(
        &acts[..KEYS as usize],
        &[session(3, 4); KEYS as usize],
    ));
    let warm = opening(Opened::Warm, session(3, 6));
    let plain = Scene {
        pattern: &pattern,
        ledger: &first,
        open: &warm,
        clean: false,
        event: Event::Plain,
        peer: None,
        boundary: None,
    };
    let sweep: Vec<Answer> = (0..KEYS).map(|key| hit(&pattern, key, 1)).collect();
    assert_eq!(plain.verdict(&sweep), None);
    let whole = pattern.content(3, 1);
    let mut long = whole.clone();
    long.push(0);
    for bytes in [&whole[..whole.len() - 1], &long[..]] {
        let mut answers = sweep.clone();
        answers[3] = Answer::hit(&pattern, 3, 1, bytes, Some(0));
        assert_eq!(plain.verdict(&answers), Some("1"), "{}", bytes.len());
    }
}

#[test]
fn a_cut_under_a_raised_generation_fails_rule_7_at_each_check_of_the_open() {
    let pattern = pattern();
    let acts = pattern.acts();
    let mut rows = lines(&acts[..KEYS as usize], &[session(3, 4); KEYS as usize]);
    for (seq, key) in [(KEYS, 2), (KEYS + 1, 5)] {
        rows.push(Line {
            seq,
            op: Op::Fill,
            key,
            version: 1,
            session: session(4, 2),
        });
    }
    let refilled = ledger_of(rows);
    let raised = opening(Opened::Cold, session(4, 2));
    let later = opening(Opened::Cold, session(4, 4));
    let answers = misses();
    let judged = |open, event| {
        Case {
            pattern: &pattern,
            ledger: &refilled,
            open,
            clean: false,
            answers: &answers,
            event,
            peer: None,
            boundary: None,
        }
        .verdict()
    };
    let unrefilled = ledger_of(refilled.lines[..KEYS as usize].to_vec());
    let first = Case {
        pattern: &pattern,
        ledger: &unrefilled,
        open: &raised,
        clean: false,
        answers: &answers,
        event: Event::Cut,
        peer: None,
        boundary: None,
    };
    assert_eq!(
        first.verdict(),
        Ok(Some("7")),
        "the first check, ahead of its refills"
    );
    assert_eq!(
        judged(&raised, Event::Cut),
        Ok(Some("7")),
        "a check of the same open over the ledger with the first check's refills"
    );
    assert_eq!(
        judged(&later, Event::Cut),
        Ok(None),
        "refills acknowledged ahead of the cut, under an earlier session of the generation"
    );
    assert_eq!(
        judged(&raised, Event::Replace),
        Ok(None),
        "the open's own refills"
    );

    let mixed = |session: u64| {
        let mut rows = refilled.lines.clone();
        for (seq, key) in [(KEYS + 2, 3), (KEYS + 3, 7)] {
            rows.push(Line {
                seq,
                op: Op::Fill,
                key,
                version: 1,
                session,
            });
        }
        ledger_of(rows)
    };
    let cut = |ledger: &Ledger, open: &Opening| {
        Case {
            pattern: &pattern,
            ledger,
            open,
            clean: false,
            answers: &answers,
            event: Event::Cut,
            peer: None,
            boundary: None,
        }
        .verdict()
    };
    let higher = opening(Opened::Cold, session(5, 2));
    assert_eq!(
        cut(&mixed(session(5, 2)), &higher),
        Ok(Some("7")),
        "an earlier session's refills at generation 4, then the open's own at generation 5"
    );
    assert_eq!(
        cut(&mixed(session(4, 4)), &later),
        Ok(None),
        "an earlier session's refills at the open's generation, then the open's own"
    );
}

#[test]
fn a_version_filled_ahead_of_the_last_invalidation_stays_covered_after_a_refill() {
    let line = |seq, op| Line {
        seq,
        op,
        key: 4,
        version: 1,
        session: session(3, 2),
    };
    let (fill, gone, again) = (
        line(0, Op::Fill),
        line(1, Op::Invalidate),
        line(2, Op::Fill),
    );
    assert!(!covered(&[&fill], 1));
    assert!(covered(&[&fill, &gone], 1));
    assert!(!covered(&[&fill, &gone], 2));
    assert!(
        covered(&[&fill, &gone, &again], 1),
        "a later fill clears no cover"
    );
    let (second, last) = (
        Line {
            version: 2,
            ..line(2, Op::Fill)
        },
        line(3, Op::Invalidate),
    );
    assert!(!covered(&[&fill, &gone, &second], 2));
    assert!(
        covered(&[&fill, &gone, &second, &last], 2),
        "a second invalidation covers the fill between the two"
    );
}

#[test]
fn the_checker_reads_a_pattern_at_the_key_bound_as_far_as_its_ledgers_lines() {
    let most = 1u64 << 24;
    let pattern = Pattern::new(SEED, most, classes(), &[1, 3]).unwrap();
    let header = Header::new("made-run-1", 4, SEED, most);
    let filled = |keys: std::ops::Range<u64>, version, session| {
        let mut ledger = Ledger::parse(&format!("{}\n", serde_json::json!(header)), None).unwrap();
        ledger.lines = (keys.enumerate())
            .map(|(seq, key)| Line {
                seq: seq as u64,
                op: Op::Fill,
                key,
                version,
                session,
            })
            .collect();
        ledger
    };
    let mut ledger = filled(0..3, 1, session(3, 2));
    assert!(follows(&pattern, &ledger));
    assert_eq!(unjudged(&pattern, &ledger), Some(3));
    ledger.lines.push(Line {
        seq: 3,
        ..ledger.lines[1]
    });
    assert!(follows(&pattern, &ledger), "a refill behind three fills");
    assert_eq!(unjudged(&pattern, &ledger), Some(3));

    let based = pattern.clone().starting_at(2).unwrap();
    let own = filled(0..2, 2, session(3, 6));
    let (cold, warm) = (
        opening(Opened::Cold, session(3, 2)),
        opening(Opened::Warm, session(3, 6)),
    );
    let case = Case {
        pattern: &based,
        ledger: &own,
        open: &warm,
        clean: false,
        answers: &[],
        event: Event::Successor,
        peer: beside(&cold, &ledger),
        boundary: Some(observed(&ledger, (session(3, 2), session(3, 6)), false)),
    };
    assert_eq!(case.history(), Ok(()));
    let off = filled(1..3, 2, session(3, 6));
    let strayed = Case {
        ledger: &off,
        ..case
    };
    assert!(strayed.history().is_err(), "the first line is of key 1");
    let source = include_str!("rules.rs");
    for form in ["acts()", "steps().collect", "Vec<Act>"] {
        assert!(
            !source.contains(form),
            "the rules walk `Pattern::steps` and hold no list of a pattern's acts: {form}"
        );
    }
}

#[test]
fn a_boundary_refuses_a_reply_no_operation_produces_and_counts_a_formers_hit_or_acknowledgment_late()
 {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let peer = opening(Opened::Cold, session(3, 2));
    let former = ledger_of(lines(&pattern.acts()[..6], &[session(3, 2); 6]));
    let own = ledger_of(Vec::new());
    let cold = opening(Opened::Cold, session(3, 6));
    let answers = misses();
    let judged = |reply: (Op, Outcome)| {
        Case {
            pattern: &based,
            ledger: &own,
            open: &cold,
            clean: false,
            answers: &answers,
            event: Event::Successor,
            peer: beside(&peer, &former),
            boundary: Some(
                takeover(
                    (session(3, 2), session(3, 6)),
                    Some(5),
                    &[(Op::Get, Outcome::Miss), reply],
                )
                .boundary(B)
                .unwrap(),
            ),
        }
        .successor()
    };
    let read = |replies: &[(Op, Outcome)]| -> Vec<_> {
        replies
            .iter()
            .map(|reply| (*reply, judged(*reply)))
            .collect()
    };
    let unanswered = [
        (Op::Get, Outcome::Miss),
        (Op::Get, Outcome::Refused),
        (Op::Get, Outcome::Error),
        (Op::Fill, Outcome::Refused),
        (Op::Fill, Outcome::Error),
        (Op::Invalidate, Outcome::Refused),
        (Op::Invalidate, Outcome::Error),
    ];
    for (reply, verdict) in read(&unanswered) {
        assert_eq!(verdict, Ok(Ok(())), "{reply:?}");
    }
    let answered = [
        (Op::Get, Outcome::Hit),
        (Op::Get, Outcome::Mismatched),
        (Op::Fill, Outcome::Acked),
        (Op::Invalidate, Outcome::Acked),
    ];
    for (reply, verdict) in read(&answered) {
        assert_eq!(verdict, Ok(Err(Six::Late)), "{reply:?}");
    }
    let unproduced = [
        (Op::Fill, Outcome::Hit),
        (Op::Invalidate, Outcome::Hit),
        (Op::Fill, Outcome::Miss),
        (Op::Invalidate, Outcome::Miss),
        (Op::Fill, Outcome::Mismatched),
        (Op::Invalidate, Outcome::Mismatched),
        (Op::Get, Outcome::Acked),
    ];
    let refused: Vec<_> = (read(&unproduced).into_iter())
        .map(|(reply, verdict)| (reply, verdict.is_err()))
        .collect();
    let all: Vec<_> = unproduced.iter().map(|reply| (*reply, true)).collect();
    assert_eq!(refused, all, "a pair no operation produces");
    let late = |reply: (Op, Outcome)| {
        let replies = [reply];
        let record = takeover((session(3, 2), session(3, 6)), None, &replies);
        record.boundary(B).unwrap().late()
    };
    for reply in answered {
        assert!(late(reply), "{reply:?}");
    }
    for reply in unanswered {
        assert!(!late(reply), "{reply:?}");
    }
    assert!(
        late((Op::Fill, Outcome::Hit)) && late((Op::Invalidate, Outcome::Hit)),
        "a hit counts as late under whatever operation it is filed"
    );
    assert!(
        late((Op::Fill, Outcome::Mismatched)) && late((Op::Invalidate, Outcome::Mismatched)),
        "a mismatched read counts as late under whatever operation it is filed"
    );
    let ahead = [(Op::Get, Outcome::Mismatched), (Op::Get, Outcome::Miss)];
    let record = takeover((session(3, 2), session(3, 6)), None, &ahead);
    assert!(
        record.boundary(B).unwrap().late(),
        "a mismatched reply filed ahead of a miss reads late"
    );
    assert!(late((Op::Get, Outcome::Acked)));
}

#[test]
fn rule_6_holds_each_successor_line_above_the_formers_open_and_line_sessions() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let (first, later) = (pattern.acts(), based.acts());
    let (old, new) = (
        opening(Opened::Cold, session(3, 4)),
        opening(Opened::Cold, session(3, 10)),
    );
    let former = ledger_of(lines(&first[..2], &[session(3, 4), session(3, 8)]));
    let judged = |under: u64| {
        let successors = ledger_of(lines(&later[..1], &[under]));
        let successor = Scene {
            pattern: &based,
            ledger: &successors,
            open: &new,
            clean: false,
            event: Event::Successor,
            peer: beside(&old, &former),
            boundary: Some(observed(&former, (session(3, 4), session(3, 10)), false)),
        };
        let predecessor = Scene {
            pattern: &pattern,
            ledger: &former,
            open: &old,
            clean: false,
            event: Event::Successor,
            peer: beside(&new, &successors),
            boundary: Some(observed(&former, (session(3, 4), session(3, 10)), true)),
        };
        (six(&successor, &misses()), six(&predecessor, &misses()))
    };
    let refused = (Err(Six::Sessions), Err(Six::Sessions));
    assert_eq!(
        judged(session(3, 2)),
        refused,
        "a successor line under a session below the former's open, which neither owner holds"
    );
    assert_eq!(
        judged(session(3, 6)),
        refused,
        "a successor line between the former's open session and its last line's"
    );
    assert_eq!(judged(session(3, 10)), (Ok(()), Ok(())));

    let earlier = ledger_of(lines(&first[..1], &[session(2, 2)]));
    let behind = |under: u64| {
        let successors = ledger_of(lines(&later[..1], &[under]));
        let successor = Scene {
            pattern: &based,
            ledger: &successors,
            open: &new,
            clean: false,
            event: Event::Successor,
            peer: beside(&old, &earlier),
            boundary: Some(observed(&earlier, (session(3, 4), session(3, 10)), false)),
        };
        six(&successor, &misses())
    };
    assert_eq!(
        behind(session(3, 2)),
        Err(Six::Sessions),
        "above the former's one line and below the former's open session"
    );
    assert_eq!(
        behind(session(3, 4)),
        Err(Six::Sessions),
        "at the former's open session"
    );
    assert_eq!(behind(session(3, 6)), Ok(()));
}

#[test]
fn a_case_refuses_a_typed_open_record_that_the_records_reader_refuses() {
    let pattern = pattern();
    let keys = KEYS as usize;
    let first = ledger_of(lines(&pattern.acts()[..keys], &vec![session(3, 4); keys]));
    let mut spaced = first.clone();
    spaced.header.run = "made run".to_owned();
    let cold = opening(Opened::Cold, session(3, 6));
    let admitted = |ledger: &Ledger, open: &Opening| {
        Case {
            pattern: &pattern,
            ledger,
            open,
            clean: false,
            answers: &[],
            event: Event::Plain,
            peer: None,
            boundary: None,
        }
        .history()
        .is_ok()
    };
    let fallen = Opening {
        owner_file: true,
        reason_code: "OwnerFile".to_owned(),
        ..cold.clone()
    };
    for open in [
        &cold,
        &fallen,
        &opening(Opened::Warm, session(3, 6)),
        &opening(Opened::Refused, session(3, 6)),
    ] {
        assert!(admitted(&first, open), "{open:?}");
    }
    let refused = opening(Opened::Refused, session(3, 6));
    let version = crate::storage::recovery::BLOCK_VERSION + 1;
    let disagreeing = [
        (
            "a warm open with no owner file",
            Opening {
                owner_file: false,
                ..opening(Opened::Warm, session(3, 6))
            },
        ),
        (
            "a cold open with no owner file under a fallback's reason code",
            Opening {
                reason_code: "OwnerFile".to_owned(),
                ..cold.clone()
            },
        ),
        (
            "a fallback under the plain reason code",
            Opening {
                owner_file: true,
                ..cold.clone()
            },
        ),
        (
            "a refused open under the plain reason code",
            Opening {
                reason_code: "Open".to_owned(),
                ..refused.clone()
            },
        ),
        (
            "a refused open with no reason code",
            Opening {
                reason_code: String::new(),
                ..refused
            },
        ),
        (
            "another format version",
            Opening {
                format_version: version,
                ..cold.clone()
            },
        ),
    ];
    let read: Vec<_> = (disagreeing.iter())
        .map(|(what, open)| (*what, admitted(&first, open)))
        .collect();
    let none: Vec<_> = (disagreeing.iter())
        .map(|(what, _)| (*what, false))
        .collect();
    assert_eq!(read, none);
    let named = Opening {
        run: "made run".to_owned(),
        ..cold.clone()
    };
    assert!(
        !admitted(&spaced, &named),
        "a run outside the names' form, in the open record and its ledger alike"
    );
    let unloaded = Opening {
        owner_file: false,
        ..opening(Opened::Warm, session(3, 2))
    };
    let own = ledger_of(Vec::new());
    let based = pattern.clone().starting_at(2).unwrap();
    let theirs = ledger_of(lines(&pattern.acts()[..keys], &vec![session(3, 2); keys]));
    let peered = |peer: &Opening| {
        Case {
            pattern: &based,
            ledger: &own,
            open: &cold,
            clean: false,
            answers: &[],
            event: Event::Successor,
            peer: beside(peer, &theirs),
            boundary: Some(observed(&theirs, (session(3, 2), session(3, 6)), false)),
        }
        .history()
        .is_ok()
    };
    assert!(peered(&opening(Opened::Cold, session(3, 2))));
    assert!(!peered(&unloaded), "the peer's open record");
    let mut unnamed = theirs.clone();
    unnamed.header.run = String::new();
    let nameless = Opening {
        run: String::new(),
        ..opening(Opened::Cold, session(3, 2))
    };
    let paired = Case {
        pattern: &based,
        ledger: &own,
        open: &cold,
        clean: false,
        answers: &[],
        event: Event::Successor,
        peer: beside(&nameless, &unnamed),
        boundary: Some(observed(&unnamed, (session(3, 2), session(3, 6)), false)),
    };
    assert!(
        paired.history().is_err() && paired.verdict().is_err(),
        "a hand-built peer opening and ledger with an empty run"
    );
}

#[test]
fn an_accepted_open_under_a_session_below_the_ledgers_last_line_reads_its_events_rule() {
    let pattern = pattern();
    let keys = KEYS as usize;
    let ledger = ledger_of(lines(&pattern.acts()[..keys], &vec![session(5, 2); keys]));
    let cold = opening(Opened::Cold, session(3, 4));
    let answers = misses();
    let judged = |event| {
        let case = Case {
            pattern: &pattern,
            ledger: &ledger,
            open: &cold,
            clean: false,
            answers: &answers,
            event,
            peer: None,
            boundary: None,
        };
        (case.history(), case.verdict())
    };
    for (event, rule) in [(Event::Return, Some("5")), (Event::Successor, Some("6"))] {
        assert_eq!(judged(event), (Ok(()), Ok(rule)), "{event:?}");
    }
    let replaced = "a line under a session above the judged open's, at a check of a replace";
    assert_eq!(
        judged(Event::Replace),
        (Err(replaced.to_owned()), Err(replaced.to_owned())),
        "a check of a replace judges the newest open"
    );
    let refused =
        "an open under a session below the ledger's last line's, at a check with no event";
    assert_eq!(
        judged(Event::Plain),
        (Err(refused.to_owned()), Err(refused.to_owned())),
        "a check with no event has no rule for a session that fell"
    );
    let older = "a line under a session above the judged open's, at a check of a cut";
    assert_eq!(
        judged(Event::Cut),
        (Err(older.to_owned()), Err(older.to_owned())),
        "a check of a cut judges the newest open"
    );
    let level = opening(Opened::Cold, session(5, 2));
    let even = Case {
        pattern: &pattern,
        ledger: &ledger,
        open: &level,
        clean: false,
        answers: &answers,
        event: Event::Plain,
        peer: None,
        boundary: None,
    };
    assert_eq!(
        (even.history(), even.verdict()),
        (Ok(()), Ok(None)),
        "the open's session equals the last line's"
    );
    let newer = opening(Opened::Cold, session(5, 4));
    let replace = Case {
        open: &newer,
        event: Event::Replace,
        ..even
    };
    assert_eq!(
        (replace.history(), replace.verdict()),
        (Ok(()), Ok(Some("4"))),
        "the same ledger under a newer open of its generation reads rule 4"
    );
}

#[test]
fn a_replace_refuses_a_line_under_a_session_above_the_judged_opens() {
    let pattern = pattern();
    let acts = pattern.acts();
    let keys = KEYS as usize;
    let (former, judged, newest) = (session(3, 2), session(4, 2), session(4, 4));
    let rows = lines(&acts[..keys], &vec![former; keys]);
    let refilled = |under: u64| {
        let mut rows = rows.clone();
        rows.push(Line {
            seq: KEYS,
            session: under,
            ..rows[0]
        });
        ledger_of(rows)
    };
    let answers = misses();
    let read = |ledger: &Ledger, open: &Opening| {
        let case = Case {
            pattern: &pattern,
            ledger,
            open,
            clean: false,
            answers: &answers,
            event: Event::Replace,
            peer: None,
            boundary: None,
        };
        (case.history(), case.verdict())
    };
    let cold = |session| opening(Opened::Cold, session);
    assert_eq!(
        read(&ledger_of(rows.clone()), &cold(judged)),
        (Ok(()), Ok(None)),
        "a replace under generation 4 over twelve lines of generation 3"
    );
    let refused = "a line under a session above the judged open's, at a check of a replace";
    assert_eq!(
        read(&refilled(newest), &cold(judged)),
        (Err(refused.to_owned()), Err(refused.to_owned())),
        "a refill under a later session: the check judges an open that is no longer the newest"
    );
    assert_eq!(
        read(&refilled(newest), &cold(newest)),
        (Ok(()), Ok(None)),
        "the same ledger judged under the newest open, whose own refill sets no generation"
    );
    assert_eq!(
        read(&refilled(newest), &opening(Opened::Warm, newest)),
        (Ok(()), Ok(Some("4"))),
        "the newest open read warm"
    );
    assert_eq!(
        read(&refilled(judged), &cold(judged)),
        (Ok(()), Ok(None)),
        "a refill under the judged open's own session"
    );
    assert_eq!(
        read(&refilled(newest), &opening(Opened::Refused, judged)),
        (Ok(()), Ok(Some("open"))),
        "a refused open reads its own label"
    );
}

#[test]
fn rule_3_holds_a_successor_to_a_hit_of_each_key_it_filled_and_lifts_for_the_former() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let keys = KEYS as usize;
    let (old, new) = (session(3, 2), session(3, 6));
    let former = ledger_of(lines(&pattern.acts()[..keys], &vec![old; keys]));
    let own = ledger_of(lines(&based.acts()[..keys], &vec![new; keys]));
    let (before, after) = (opening(Opened::Warm, old), opening(Opened::Warm, new));
    let successor = Scene {
        pattern: &based,
        ledger: &own,
        open: &after,
        clean: true,
        event: Event::Successor,
        peer: beside(&before, &former),
        boundary: Some(observed(&former, (old, new), false)),
    };
    let mut answers: Vec<Answer> = (0..KEYS).map(|key| hit(&based, key, 2)).collect();
    assert_eq!(successor.verdict(&answers), None);
    answers[4] = Answer::Miss;
    assert_eq!(
        successor.verdict(&answers),
        Some("3"),
        "the successor misses a key it filled"
    );
    let predecessor = Scene {
        pattern: &pattern,
        ledger: &former,
        open: &before,
        clean: true,
        event: Event::Successor,
        peer: beside(&after, &own),
        boundary: Some(observed(&former, (old, new), true)),
    };
    assert_eq!(
        predecessor.verdict(&misses()),
        None,
        "the former misses every key it filled, behind a successor that opened"
    );
    for event in [Event::Plain, Event::Return] {
        let unlifted = Scene {
            event,
            ..predecessor
        };
        assert_eq!(
            unlifted.verdict(&misses()),
            Some("3"),
            "rule 3 holds the former to its fills at {event:?}"
        );
    }
    let unbounded = Scene {
        boundary: None,
        ..predecessor
    };
    assert_eq!(
        unbounded.verdict(&misses()),
        Some("6"),
        "with no boundary, rule 3 lifts for the lower session's owner"
    );
    let unheld = Scene {
        boundary: None,
        ..successor
    };
    assert_eq!(
        unheld.verdict(&misses()),
        Some("3"),
        "with no boundary, rule 3 holds the higher session's owner to its fills"
    );
    let twin = opening(Opened::Cold, old);
    let unwritten = ledger_of(Vec::new());
    let level = Scene {
        peer: beside(&twin, &unwritten),
        ..predecessor
    };
    assert_eq!(
        level.verdict(&misses()),
        Some("3"),
        "a peer under the case's own session lifts nothing"
    );
}

#[test]
fn rule_1_credits_a_formers_fill_beside_the_successors_own_lines() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let keys = KEYS as usize;
    let former = ledger_of(lines(&pattern.acts()[..keys], &vec![session(3, 2); keys]));
    let own = ledger_of(lines(&based.acts()[..2], &[session(3, 6); 2]));
    let (before, after) = (
        opening(Opened::Cold, session(3, 2)),
        opening(Opened::Cold, session(3, 6)),
    );
    let successor = Scene {
        pattern: &based,
        ledger: &own,
        open: &after,
        clean: false,
        event: Event::Successor,
        peer: beside(&before, &former),
        boundary: Some(observed(&former, (session(3, 2), session(3, 6)), false)),
    };
    let at = |key: usize, version| {
        let mut answers = misses();
        answers[key] = hit(&based, key as u64, version);
        answers
    };
    assert_eq!(
        successor.verdict(&at(5, 1)),
        None,
        "the former's fill of a key the successor has not filled"
    );
    let unbounded = Scene {
        boundary: None,
        ..successor
    };
    assert_eq!(
        unbounded.verdict(&at(5, 1)),
        Some("6"),
        "with no boundary, rule 1 credits the lower session's fill"
    );
    let twin = opening(Opened::Cold, session(3, 6));
    let level = Scene {
        peer: beside(&twin, &former),
        ..unbounded
    };
    assert_eq!(
        level.verdict(&at(5, 1)),
        Some("1"),
        "with no boundary, a peer under the case's own session credits nothing"
    );
    let gone = opening(Opened::Refused, session(3, 2));
    for boundary in [successor.boundary, None] {
        let refused = Scene {
            peer: beside(&gone, &former),
            boundary,
            ..successor
        };
        assert_eq!(
            refused.verdict(&at(5, 1)),
            Some("1"),
            "a fill a refused peer's ledger alone records, with a boundary: {}",
            boundary.is_some()
        );
    }
    assert_eq!(
        successor.verdict(&at(0, 2)),
        None,
        "the successor's own fill"
    );
    assert_eq!(
        successor.verdict(&at(0, 1)),
        Some("1"),
        "the former's fill of a key the successor filled at a later version"
    );
    assert_eq!(
        successor.verdict(&at(5, 2)),
        Some("1"),
        "a version no ledger holds"
    );
    let first = ledger_of(lines(&pattern.acts()[..2], &[session(3, 2); 2]));
    let later = ledger_of(lines(&based.acts()[..keys], &vec![session(3, 6); keys]));
    let predecessor = Scene {
        pattern: &pattern,
        ledger: &first,
        open: &before,
        clean: false,
        event: Event::Successor,
        peer: beside(&after, &later),
        boundary: Some(observed(&first, (session(3, 2), session(3, 6)), true)),
    };
    let mut answers = misses();
    answers[5] = hit(&pattern, 5, 2);
    assert_eq!(
        predecessor.verdict(&answers),
        Some("1"),
        "a fill the peer's ledger alone records, asked from the case under the lower session"
    );
    let unheld = Scene {
        boundary: None,
        ..predecessor
    };
    assert_eq!(
        unheld.verdict(&answers),
        Some("1"),
        "with no boundary, the same fill asked from the case under the lower session"
    );
}

#[test]
fn rule_6_reads_every_former_line_late_under_a_mark_of_no_line() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let own = ledger_of(Vec::new());
    let (before, after) = (
        opening(Opened::Cold, session(3, 2)),
        opening(Opened::Cold, session(3, 6)),
    );
    let answers = misses();
    let judged = |written: usize| {
        let former = ledger_of(lines(
            &pattern.acts()[..written],
            &vec![session(3, 2); written],
        ));
        Case {
            pattern: &based,
            ledger: &own,
            open: &after,
            clean: false,
            answers: &answers,
            event: Event::Successor,
            peer: beside(&before, &former),
            boundary: Some(
                takeover((session(3, 2), session(3, 6)), None, &[])
                    .boundary(B)
                    .unwrap(),
            ),
        }
        .successor()
    };
    assert_eq!(
        judged(2),
        Ok(Err(Six::Late)),
        "a former ledger of two lines"
    );
    assert_eq!(judged(0), Ok(Ok(())), "an empty former ledger");
}

/// `histories` requires the boundary to name the lower opening session as `former` and the higher as `successor`. From either cell, a pair mismatch takes precedence over rule 6's ledger result.
#[test]
fn a_former_that_reopened_above_its_successor_is_refused_by_the_boundarys_pair() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let (b, a) = (
        opening(Opened::Cold, session(3, 6)),
        opening(Opened::Cold, session(3, 8)),
    );
    let empty = ledger_of(Vec::new());
    let reopened = ledger_of(lines(&based.acts()[..2], &[session(3, 8); 2]));
    let lawful = ledger_of(lines(&based.acts()[..1], &[session(3, 6)]));
    let answers = misses();
    let pair = (session(3, 2), session(3, 6));
    let takeover = takeover(pair, None, &[]);
    let refusal = pair_refusal(pair);
    type Owner<'o> = (Cell<'static>, &'o Pattern, &'o Opening, &'o Ledger);
    let judge = |plant: &str, own: Owner<'_>, (_, _, peer, theirs): Owner<'_>| {
        let (cell, pattern, open, ledger) = own;
        let case = Case {
            pattern,
            ledger,
            open,
            clean: false,
            answers: &answers,
            event: Event::Successor,
            peer: beside(peer, theirs),
            boundary: Some(takeover.boundary(cell).unwrap()),
        };
        (
            plant.to_owned(),
            case.history(),
            case.successor(),
            case.verdict(),
        )
    };
    let (a_plant, b_plant) = ((A, &based, &a, &reopened), (B, &based, &b, &lawful));
    let (a_empty, b_empty) = ((A, &pattern, &a, &empty), (B, &pattern, &b, &empty));
    let tenured = opening(Opened::Cold, session(3, 2));
    let a_tenured = (A, &pattern, &tenured, &empty);
    assert_eq!(
        [
            judge("", b_plant, a_tenured).2,
            judge("", a_tenured, b_plant).2
        ],
        [Ok(Ok(())), Ok(Ok(()))],
        "plant B's ledgers under the former's own open, from either cell"
    );
    let plants = [
        ("plant A from B's cell", b_empty, a_plant),
        ("plant A from A's cell", a_plant, b_empty),
        ("plant B from B's cell", b_plant, a_empty),
        ("plant B from A's cell", a_empty, b_plant),
    ];
    let refused = |plant: &str| {
        (
            plant.to_owned(),
            Err(refusal.clone()),
            Err(refusal.clone()),
            Err(refusal.clone()),
        )
    };
    assert_eq!(
        plants.map(|(plant, own, peer)| judge(plant, own, peer)),
        plants.map(|(plant, ..)| refused(plant))
    );
}

/// When rule 6 elects a former, `histories` requires the boundary pair to match the two opening sessions in ascending order. Under an ordered boundary pair, even an unrelated one, a missing session, a refused open of either cell, or equal sessions yields `Six::Peer`. With a missing peer, an ordered boundary pair whose `last_seq` is `None` yields `Six::Peer`. Under a reversed or an equal pair, each of those states yields the pair's refusal.
#[test]
fn the_boundarys_pair_is_checked_where_rule_6_elects_a_former() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let former = ledger_of(lines(&pattern.acts()[..2], &[session(3, 2); 2]));
    let own = ledger_of(Vec::new());
    let (before, after) = (
        opening(Opened::Cold, session(3, 2)),
        opening(Opened::Cold, session(3, 6)),
    );
    let answers = misses();
    let read = |open, peer: Option<&Opening>, pair, event| {
        let case = Case {
            pattern: &based,
            ledger: &own,
            open,
            clean: false,
            answers: &answers,
            event,
            peer: peer.and_then(|peer| beside(peer, &former)),
            boundary: Some(observed(peer.map_or(&own, |_| &former), pair, false)),
        };
        (case.history(), case.successor(), case.verdict())
    };
    let judged = |open, peer, pair| read(open, peer, pair, Event::Successor).1;
    let named = (session(3, 2), session(3, 6));
    assert_eq!(judged(&after, Some(&before), named), Ok(Ok(())));
    assert_eq!(
        judged(&before, Some(&after), named),
        Err(pair_refusal(named)),
        "the pair's two sessions in the successor's case, with the successor's cell under the former's session"
    );
    let inverted = Case {
        pattern: &based,
        ledger: &own,
        open: &after,
        clean: false,
        answers: &answers,
        event: Event::Successor,
        peer: beside(&before, &former),
        boundary: Some(observed(&own, named, true)),
    };
    assert_eq!(
        inverted.successor(),
        Err(pair_refusal(named)),
        "the pair's two sessions, with the higher session's cell named as the former"
    );
    let reopened = opening(Opened::Cold, session(3, 8));
    let unrelated = (session(3, 4), session(3, 10));
    for (what, open, pair) in [
        ("the successor reopened", &reopened, named),
        ("an unrelated pair", &after, unrelated),
        (
            "the former's generation alone",
            &after,
            (session(2, 2), named.1),
        ),
        ("the former above its successor", &after, (named.1, named.0)),
        ("the former at its successor", &after, (named.1, named.1)),
        (
            "the successor's generation alone",
            &after,
            (named.0, session(4, 6)),
        ),
    ] {
        let refused = Err(pair_refusal(pair));
        assert_eq!(judged(open, Some(&before), pair), refused, "{what}");
    }
    for event in [Event::Plain, Event::Replace, Event::Return, Event::Cut] {
        let (history, successor, verdict) = read(&after, Some(&before), unrelated, event);
        let refused = pair_refusal(unrelated);
        assert_eq!(history, Err(refused.clone()), "history at {event:?}");
        assert_eq!(successor, Err(refused.clone()), "successor at {event:?}");
        assert_eq!(verdict, Err(refused), "verdict at {event:?}");
    }
    let shut = Opening {
        generation: None,
        session: None,
        ..opening(Opened::Refused, session(3, 2))
    };
    let gone = opening(Opened::Refused, session(3, 2));
    let twin = opening(Opened::Cold, session(3, 6));
    for (what, peer) in [
        ("no peer", None),
        ("a refused peer open with no session", Some(&shut)),
        ("a refused peer open", Some(&gone)),
        ("equal sessions", Some(&twin)),
    ] {
        let six = judged(&after, peer, unrelated);
        assert_eq!(six, Ok(Err(Six::Peer)), "{what}");
        for pair in [(named.1, named.0), (named.1, named.1)] {
            let refused = Err(pair_refusal(pair));
            assert_eq!(judged(&after, peer, pair), refused, "{what}: {pair:?}");
        }
        let untenured = "the takeover boundary names a session no tenure activated";
        for pair in [
            (session(0, 2), named.1),
            (named.0, session(0, 6)),
            (named.0, session(u64::from(u32::MAX), 6)),
            (session(u64::from(u32::MAX), 2), named.1),
            (session(3, 0), named.1),
            (session(3, 1), named.1),
            (named.0, session(3, 7)),
            (named.0, session(3, 0xFFFF_FFFE)),
            (session(3, 0xFFFF_FFFE), named.1),
            (session(3, 9), named.1),
            (named.1, session(3, 0)),
        ] {
            let refused = Err(untenured.to_owned());
            assert_eq!(judged(&after, peer, pair), refused, "{what}: {pair:?}");
            let plain = read(&after, peer, pair, Event::Plain);
            let refused = Err(untenured.to_owned());
            assert_eq!(plain.0, refused, "{what}, with no event: {pair:?}");
            assert_eq!(plain.2, Err(untenured.to_owned()), "{what}: {pair:?}");
        }
        let admitted = read(&after, peer, unrelated, Event::Plain);
        assert_eq!(admitted.0, Ok(()), "{what}, with no event, an ordered pair");
    }
    let untenured = Err("the takeover boundary names a session no tenure activated".to_owned());
    for pair in [
        (session(3, 1), named.1),
        (named.0, session(3, 7)),
        (session(3, 9), named.1),
        (named.1, session(3, 0)),
    ] {
        assert_eq!(
            judged(&after, Some(&before), pair),
            untenured,
            "two accepted opens under distinct sessions, ahead of the pair's refusal: {pair:?}"
        );
    }
    let alone = |pair| {
        let marked = Case {
            pattern: &based,
            ledger: &own,
            open: &after,
            clean: false,
            answers: &answers,
            event: Event::Successor,
            peer: None,
            boundary: Some(observed(&former, pair, false)),
        };
        (marked.history(), marked.successor(), marked.verdict())
    };
    let each = |refusal: &str| {
        let refused = || refusal.to_owned();
        (Err(refused()), Err(refused()), Err(refused()))
    };
    let mark = "the takeover boundary marks a line, and the case holds no former's ledger";
    assert_eq!(
        alone(named),
        each(mark),
        "a lone successor under a boundary that marks a line"
    );
    for pair in [(named.1, named.0), (named.1, named.1)] {
        assert_eq!(
            alone(pair),
            each(&pair_refusal(pair)),
            "a lone successor under a boundary that marks a line, the pair's refusal ahead of the mark's: {pair:?}"
        );
    }
    for pair in [(session(3, 1), named.1), (named.0, session(3, 7))] {
        assert_eq!(
            alone(pair),
            each("the takeover boundary names a session no tenure activated"),
            "a lone successor under a boundary that marks a line, the activation's refusal ahead of the mark's: {pair:?}"
        );
    }
    let closed = opening(Opened::Refused, session(3, 6));
    let own_refused = judged(&closed, Some(&before), unrelated);
    assert_eq!(
        own_refused,
        Ok(Err(Six::Peer)),
        "the case's own refused open"
    );
    assert_eq!(
        judged(&closed, Some(&before), (named.1, named.0)),
        Err(pair_refusal((named.1, named.0))),
        "the case's own refused open, the former above its successor"
    );

    let mut off = former.clone();
    off.lines[1].key = 7;
    let ordered = |ledger: &Ledger, boundary| {
        Case {
            pattern: &based,
            ledger: &own,
            open: &after,
            clean: false,
            answers: &answers,
            event: Event::Successor,
            peer: beside(&before, ledger),
            boundary: Some(boundary),
        }
        .history()
    };
    let at = |pair, last_seq, replies| takeover(pair, last_seq, replies).boundary(B).unwrap();
    assert_eq!(
        ordered(&off, at(unrelated, None, &[])),
        Err("the peer ledger's lines are not a pattern's".to_owned()),
        "the peer block refuses ahead of the pair"
    );
    assert_eq!(
        ordered(&off, at((session(3, 1), named.1), None, &[])),
        Err("the peer ledger's lines are not a pattern's".to_owned()),
        "the peer block refuses ahead of a session no tenure activated"
    );
    let stray = (named.0, session(3, 10));
    assert_eq!(
        ordered(&former, at(stray, Some(9), &[])),
        Err(pair_refusal(stray)),
        "the pair refuses ahead of the mark on the named former's ledger"
    );
    let unproduced = at(unrelated, None, &[(Op::Get, Outcome::Acked)]);
    assert_eq!(
        ordered(&former, unproduced),
        Err(pair_refusal(unrelated)),
        "the pair refuses ahead of a reply no operation produces"
    );
}

/// Beside a refused open, a takeover boundary passes the mark check only if the former cell's ledger contains the marked line.
#[test]
fn a_refused_open_holds_the_mark_to_the_boundarys_former_alone() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let former = ledger_of(lines(&pattern.acts()[..2], &[session(3, 2); 2]));
    let empty = ledger_of(Vec::new());
    let b = opening(Opened::Cold, session(3, 6));
    let answers = misses();
    let named = (session(3, 2), session(3, 6));
    let judge = |a: &Opening, b: &Opening, theirs: &Ledger, last_seq, replies| {
        let takeover = takeover(named, last_seq, replies);
        let read = |cell, pattern, open, ledger, peer, theirs| {
            let case = Case {
                pattern,
                ledger,
                open,
                clean: false,
                answers: &answers,
                event: Event::Successor,
                peer: beside(peer, theirs),
                boundary: Some(takeover.boundary(cell).unwrap()),
            };
            (case.history(), case.successor(), case.verdict())
        };
        [
            read(B, &based, b, theirs, a, &former),
            read(A, &pattern, a, &former, b, theirs),
        ]
    };
    let reopened = opening(Opened::Refused, session(3, 8));
    let gone = opening(Opened::Refused, session(3, 2));
    let marked = |words: &str| {
        let refused = || {
            let words = || words.to_owned();
            (Err(words()), Err(words()), Err(words()))
        };
        [refused(), refused()]
    };
    let held = |theirs: &'static str, own: &'static str| {
        [
            (Ok(()), Ok(Err(Six::Peer)), Ok(Some(theirs))),
            (Ok(()), Ok(Err(Six::Peer)), Ok(Some(own))),
        ]
    };
    assert_eq!(
        judge(&reopened, &b, &empty, Some(1), &[]),
        held("6", "open"),
        "the former reopened under a refused open above its successor"
    );
    let mark = "the takeover boundary marks a line the former's ledger does not hold";
    let collided = opening(Opened::Refused, session(3, 6));
    let other = opening(Opened::Cold, session(3, 10));
    assert_eq!(
        judge(&collided, &other, &empty, Some(1), &[]),
        held("6", "open"),
        "the former's later refused open carries the successor's session"
    );
    assert_eq!(
        judge(&reopened, &b, &empty, Some(9), &[]),
        marked(mark),
        "a mark past the former's ledger, where the former reopened refused under a new session beside the named successor"
    );
    let rows = ledger_of(lines(&based.acts()[..3], &[session(3, 6); 3]));
    assert_eq!(
        judge(&reopened, &b, &rows, Some(2), &[]),
        marked(mark),
        "a mark that the named successor's ledger alone holds, beside the former's refused reopen"
    );
    assert_eq!(
        judge(&collided, &other, &empty, Some(9), &[]),
        marked(mark),
        "a mark past the former's ledger, where its later refused open carries the successor's session"
    );
    let level = opening(Opened::Cold, session(3, 2));
    assert_eq!(
        judge(&gone, &level, &empty, Some(1), &[]),
        held("6", "open"),
        "a mark the former's ledger holds where both opens carry the former's session"
    );
    assert_eq!(
        judge(&gone, &level, &empty, Some(9), &[]),
        marked(mark),
        "a mark past the former's ledger where both opens carry the former's session"
    );
    assert_eq!(
        judge(&reopened, &level, &empty, Some(1), &[]),
        held("6", "open"),
        "a mark the former's ledger holds where the other cell's open carries the former's session"
    );
    assert_eq!(
        judge(&reopened, &level, &rows, Some(2), &[]),
        marked(mark),
        "a mark that the ledger of the cell under the former's session number alone holds"
    );
    assert_eq!(
        judge(&reopened, &other, &empty, Some(1), &[]),
        held("6", "open"),
        "a mark the former's ledger holds where neither open names a session of the pair"
    );
    assert_eq!(
        judge(&reopened, &other, &empty, Some(9), &[]),
        marked(mark),
        "a mark past the former's ledger where neither open names a session of the pair"
    );
    let unproduced = "the takeover boundary holds a reply no operation produces";
    assert_eq!(
        judge(
            &reopened,
            &other,
            &empty,
            Some(1),
            &[(Op::Get, Outcome::Acked)]
        ),
        marked(unproduced),
        "a reply no operation produces where neither open names a session of the pair"
    );
    let lifted = opening(Opened::Refused, session(3, 8));
    let tenured = opening(Opened::Cold, session(3, 2));
    assert_eq!(
        judge(&tenured, &lifted, &empty, Some(1), &[]),
        held("open", "6"),
        "the successor reopened under a refused open; the mark is the named former's"
    );
    assert_eq!(
        judge(&tenured, &level, &rows, Some(1), &[]),
        held("6", "6"),
        "a mark the former's ledger holds where both accepted opens carry one session"
    );
    assert_eq!(
        judge(&tenured, &level, &rows, Some(2), &[]),
        marked(mark),
        "a mark the successor's ledger alone holds where both accepted opens carry one session"
    );
    assert_eq!(
        judge(&tenured, &lifted, &rows, Some(2), &[]),
        marked(mark),
        "the successor reopened under a refused open; a mark its ledger alone holds"
    );
    assert_eq!(
        judge(&gone, &b, &empty, Some(9), &[]),
        marked(mark),
        "a mark past the named former's ledger"
    );
    assert_eq!(
        judge(&gone, &b, &rows, Some(2), &[]),
        marked(mark),
        "a mark that the ledger beside the named former's alone holds"
    );
    let shut = Opening {
        generation: None,
        session: None,
        ..opening(Opened::Refused, session(3, 6))
    };
    assert_eq!(
        judge(&tenured, &shut, &rows, Some(2), &[]),
        marked(mark),
        "a mark the other ledger alone holds, beside a refused open with no session"
    );
    assert_eq!(
        judge(&tenured, &shut, &empty, Some(1), &[]),
        held("open", "6"),
        "a mark the named former's ledger holds beside a refused open with no session"
    );
    assert_eq!(
        judge(&shut, &b, &empty, Some(1), &[]),
        held("6", "open"),
        "a mark the former's ledger holds, where the former's refused open names no session"
    );
    assert_eq!(
        judge(&shut, &b, &empty, Some(9), &[]),
        marked(mark),
        "a mark past the former's ledger, where the former's refused open names no session"
    );
    let low = opening(Opened::Refused, session(2, 2));
    assert_eq!(
        judge(&tenured, &low, &empty, Some(1), &[]),
        held("open", "6"),
        "a refused open under a session below the named former's"
    );
    assert_eq!(
        judge(&tenured, &low, &empty, Some(2), &[]),
        marked(mark),
        "a mark past the named former's ledger beside a refused open under a session below it"
    );
    assert_eq!(
        judge(&gone, &b, &empty, Some(1), &[(Op::Get, Outcome::Acked)]),
        marked(unproduced),
        "a reply no operation produces"
    );
}

#[test]
fn each_admission_term_refuses_the_cases_own_ledger_and_the_peers() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let (old, new) = (session(3, 4), session(3, 8));
    let former = ledger_of(lines(&pattern.acts()[..3], &[old; 3]));
    let own = ledger_of(lines(&based.acts()[..3], &[new; 3]));
    let (before, after) = (opening(Opened::Cold, old), opening(Opened::Cold, new));
    let admitted = |own: &Ledger, theirs: &Ledger, last_seq: Option<u64>| {
        let takeover = takeover((old, new), last_seq, &[]);
        let successor = Case {
            pattern: &based,
            ledger: own,
            open: &after,
            clean: false,
            answers: &[],
            event: Event::Successor,
            peer: beside(&before, theirs),
            boundary: Some(takeover.boundary(B).unwrap()),
        };
        let predecessor = Case {
            pattern: &pattern,
            ledger: theirs,
            open: &before,
            clean: false,
            answers: &[],
            event: Event::Successor,
            peer: beside(&after, own),
            boundary: Some(takeover.boundary(A).unwrap()),
        };
        (successor.history(), predecessor.history())
    };
    assert_eq!(admitted(&own, &former, Some(2)), (Ok(()), Ok(())));
    let spoiled = |ledger: &Ledger, spoil: &dyn Fn(&mut Ledger)| {
        let mut ledger = ledger.clone();
        spoil(&mut ledger);
        ledger
    };
    let own_text = |text: &str| text.to_owned();
    type Spoil = Box<dyn Fn(&mut Ledger)>;
    let terms: [(Spoil, &str, &str); 9] = [
        (
            Box::new(|ledger| ledger.header.form = 2),
            "the ledger is of another form",
            "the peer's ledger is of another form",
        ),
        (
            Box::new(|ledger| ledger.lines[1].seq = 5),
            "a ledger line's seq is not its index",
            "a ledger line's seq is not its index",
        ),
        (
            Box::new(|ledger| ledger.lines[0].session += 2),
            "a ledger's sessions fall as its sequence rises",
            "a ledger's sessions fall as its sequence rises",
        ),
        (
            Box::new(|ledger| ledger.lines[0].session = 3 << 32),
            "a ledger line names a session no tenure activated",
            "a peer ledger line names a session no tenure activated",
        ),
        (
            Box::new(|ledger| ledger.header.keys += 1),
            "the ledger is of another seed or key count than the pattern",
            "the peer's ledger is of another seed or key count",
        ),
        (
            Box::new(|ledger| ledger.header.seed += 1),
            "the ledger is of another seed or key count than the pattern",
            "the peer's ledger is of another seed or key count",
        ),
        (
            Box::new(|ledger| ledger.header.cycle += 1),
            "the open record and ledger are of two runs or cycles",
            "the peer's open record and ledger are of two runs or cycles",
        ),
        (
            Box::new(|ledger| ledger.header.run.push('2')),
            "the open record and ledger are of two runs or cycles",
            "the peer's open record and ledger are of two runs or cycles",
        ),
        (
            Box::new(|ledger| ledger.lines[1].key = 7),
            "the ledger's lines are not the pattern's",
            "the peer ledger's lines are not a pattern's",
        ),
    ];
    for (spoil, mine, peers) in &terms {
        let (successor, predecessor) = admitted(&spoiled(&own, spoil), &former, Some(2));
        assert_eq!(
            (successor, predecessor),
            (Err(own_text(mine)), Err(own_text(peers))),
            "the successor's ledger"
        );
        let (successor, predecessor) = admitted(&own, &spoiled(&former, spoil), Some(2));
        assert_eq!(
            (successor, predecessor),
            (Err(own_text(peers)), Err(own_text(mine))),
            "the former's ledger"
        );
    }
    let mut reformed = ledger_of(Vec::new());
    reformed.header.form = 2;
    let (successor, predecessor) = admitted(&own, &reformed, None);
    assert_eq!(
        (successor, predecessor),
        (
            Err(own_text("the peer's ledger is of another form")),
            Err(own_text("the ledger is of another form"))
        ),
        "an empty former ledger of another form"
    );
    let unheld = "the takeover boundary marks a line the former's ledger does not hold";
    assert_eq!(
        admitted(&own, &former, Some(3)),
        (Err(own_text(unheld)), Err(own_text(unheld))),
        "a mark past the former's last line, from either side"
    );
}

/// Each cell's open record and ledger agree, and the two cells name two runs or two cycles.
#[test]
fn a_successor_whose_two_cells_name_two_runs_or_cycles_is_refused_from_either_cell() {
    let pattern = pattern();
    let based = pattern.clone().starting_at(2).unwrap();
    let (old, new) = (session(3, 4), session(3, 8));
    let former = ledger_of(lines(&pattern.acts()[..3], &[old; 3]));
    let own = ledger_of(lines(&based.acts()[..3], &[new; 3]));
    let (before, after) = (opening(Opened::Cold, old), opening(Opened::Cold, new));
    let blank = ledger_of(Vec::new());
    let histories = |(before, former): (&Opening, &Ledger), (after, own): (&Opening, &Ledger)| {
        let last_seq = former.lines.last().map(|line| line.seq);
        let takeover = takeover((old, new), last_seq, &[]);
        let case = |cell, pattern, (open, ledger), peer: (&Opening, &Ledger)| {
            let case = Case {
                pattern,
                ledger,
                open,
                clean: false,
                answers: &[],
                event: Event::Successor,
                peer: beside(peer.0, peer.1),
                boundary: Some(takeover.boundary(cell).unwrap()),
            };
            case.history()
        };
        let successor = case(B, &based, (after, own), (before, former));
        let predecessor = case(A, &pattern, (before, former), (after, own));
        (successor, predecessor)
    };
    let named = (Ok(()), Ok(()));
    let renamed = |open: &Opening, ledger: &Ledger, run: &str, cycle: u64| {
        let (mut open, mut ledger) = (open.clone(), ledger.clone());
        (open.run, open.cycle) = (run.to_owned(), cycle);
        (ledger.header.run, ledger.header.cycle) = (run.to_owned(), cycle);
        (open, ledger)
    };
    let refused = "the peer's open record is of another run or cycle than this cell's";
    let refusal = (Err(refused.to_owned()), Err(refused.to_owned()));
    let own_two = Err("the open record and ledger are of two runs or cycles".to_owned());
    let peers_two = Err("the peer's open record and ledger are of two runs or cycles".to_owned());
    let shut = Opening {
        generation: None,
        session: None,
        ..opening(Opened::Refused, old)
    };
    for (former, own) in [
        (&former, &own),
        (&blank, &blank),
        (&former, &blank),
        (&blank, &own),
    ] {
        let held = (former.lines.len(), own.lines.len());
        assert_eq!(histories((&before, former), (&after, own)), named);
        assert_eq!(
            histories((&shut, former), (&after, own)),
            named,
            "the former's refused open names no session, over {held:?} lines"
        );
        for (run, cycle) in [("made-run-2", 4), ("made-run-1", 5), ("MADE-RUN-1", 4)] {
            let (moved, theirs) = renamed(&before, former, run, cycle);
            let of_former = histories((&moved, &theirs), (&after, own));
            assert_eq!(
                of_former, refusal,
                "the former's cell names {run} {cycle}, over {held:?} lines"
            );
            let (unopened, theirs) = renamed(&shut, former, run, cycle);
            let of_refused = histories((&unopened, &theirs), (&after, own));
            assert_eq!(
                of_refused, refusal,
                "the former's cell names {run} {cycle} under a refused open of no session, over {held:?} lines"
            );
            let of_its_open = histories((&moved, former), (&after, own));
            assert_eq!(
                of_its_open,
                (peers_two.clone(), own_two.clone()),
                "the former's open record alone names {run} {cycle}, over {held:?} lines"
            );
            let (moved, mine) = renamed(&after, own, run, cycle);
            let of_successor = histories((&before, former), (&moved, &mine));
            assert_eq!(
                of_successor, refusal,
                "the successor's cell names {run} {cycle}, over {held:?} lines"
            );
            let of_its_open = histories((&before, former), (&moved, own));
            assert_eq!(
                of_its_open,
                (own_two.clone(), peers_two.clone()),
                "the successor's open record alone names {run} {cycle}, over {held:?} lines"
            );
        }
    }
}

#[test]
fn rule_1_credits_the_formers_unwritten_second_fill_to_an_owner_above_it_alone() {
    let pattern = pattern();
    let acts = pattern.acts();
    let at = acts.iter().position(|act| act.version == 2).unwrap();
    let key = acts[at].key;
    assert_eq!(
        (acts[at - 1].op, acts[at - 1].key),
        (Op::Invalidate, key),
        "the key's invalidation is the former's last recorded act"
    );
    let former = ledger_of(lines(&acts[..at], &vec![session(3, 2); at]));
    let based = pattern.clone().starting_at(3).unwrap();
    let own = ledger_of(Vec::new());
    let before = opening(Opened::Cold, session(3, 2));
    let scene = |open| Scene {
        pattern: &based,
        ledger: &own,
        open,
        clean: false,
        event: Event::Successor,
        peer: beside(&before, &former),
        boundary: Some(observed(&former, (session(3, 2), session(3, 6)), false)),
    };
    let at_version = |version| {
        let mut answers = misses();
        answers[key as usize] = hit(&based, key, version);
        answers
    };
    let after = opening(Opened::Cold, session(3, 6));
    assert_eq!(
        scene(&after).verdict(&at_version(2)),
        None,
        "the key's second fill, unwritten behind its recorded invalidation"
    );
    assert_eq!(
        scene(&after).verdict(&at_version(1)),
        Some("6"),
        "the key's first fill, which the former's invalidation covers"
    );
    let level = opening(Opened::Cold, session(3, 2));
    assert_eq!(
        scene(&level).verdict(&at_version(2)),
        Some("1"),
        "an owner under the peer's own session is no successor and inherits no act"
    );
    let earlier = opening(Opened::Cold, session(2, 2));
    let first = Scene {
        boundary: Some(observed(&own, (session(2, 2), session(3, 2)), true)),
        ..scene(&earlier)
    };
    assert_eq!(
        first.verdict(&at_version(2)),
        Some("1"),
        "an owner under a session below the peer's is the former and inherits no act"
    );
}

#[test]
fn rule_1_credits_the_formers_first_unwritten_fill_behind_a_refill_tail() {
    let pattern = pattern();
    let acts = pattern.acts();
    let at = acts.iter().position(|act| act.version == 2).unwrap();
    let key = acts[at].key;
    let kept = (key + 1..KEYS)
        .find(|other| {
            !acts[..at]
                .iter()
                .any(|act| (act.op, act.key) == (Op::Invalidate, *other))
        })
        .unwrap();
    let mut rows = lines(&acts[..at], &vec![session(3, 2); at]);
    rows.push(Line {
        seq: at as u64,
        op: Op::Fill,
        key: kept,
        version: 1,
        session: session(3, 2),
    });
    let former = ledger_of(rows);
    assert!(
        follows(&pattern, &former),
        "a refill of a key whose last line is its fill"
    );
    assert_eq!(unwritten(&pattern, &former), Some(acts[at]));
    let based = pattern.clone().starting_at(3).unwrap();
    let own = ledger_of(Vec::new());
    let (before, after) = (
        opening(Opened::Cold, session(3, 2)),
        opening(Opened::Cold, session(3, 6)),
    );
    let scene = Scene {
        pattern: &based,
        ledger: &own,
        open: &after,
        clean: false,
        event: Event::Successor,
        peer: beside(&before, &former),
        boundary: Some(observed(&former, (session(3, 2), session(3, 6)), false)),
    };
    let at_version = |key: u64, version| {
        let mut answers = misses();
        answers[key as usize] = hit(&based, key, version);
        answers
    };
    assert_eq!(
        scene.verdict(&at_version(key, 2)),
        None,
        "the former's first unwritten fill, behind a refill of another key"
    );
    assert_eq!(
        scene.verdict(&at_version(kept, 2)),
        Some("1"),
        "a version the former's pattern issues no earlier than behind its first unwritten act"
    );
}

#[test]
fn rule_6_covers_a_hit_at_the_formers_first_unwritten_fill_behind_the_successors_invalidation() {
    let pattern = pattern();
    let acts = pattern.acts();
    let at = acts.iter().position(|act| act.version == 2).unwrap();
    let key = acts[at].key;
    let based = pattern.clone().starting_at(3).unwrap();
    let theirs = based.acts();
    let gone = (theirs.iter())
        .position(|act| (act.op, act.key) == (Op::Invalidate, key))
        .unwrap();
    let (before, after) = (
        opening(Opened::Cold, session(3, 2)),
        opening(Opened::Cold, session(3, 6)),
    );
    let mut answers = misses();
    answers[key as usize] = hit(&based, key, 2);
    let judged = |written: usize, rows: usize, answers: &[Answer]| {
        let former = ledger_of(lines(&acts[..written], &vec![session(3, 2); written]));
        let own = ledger_of(lines(&theirs[..rows], &vec![session(3, 6); rows]));
        let case = Case {
            pattern: &based,
            ledger: &own,
            open: &after,
            clean: false,
            answers,
            event: Event::Successor,
            peer: beside(&before, &former),
            boundary: Some(observed(&former, (session(3, 2), session(3, 6)), false)),
        };
        (case.successor(), case.verdict())
    };
    assert_eq!(
        judged(at, gone + 1, &answers),
        (Ok(Err(Six::Covered)), Ok(Some("1"))),
        "the former's ledger ends ahead of its fill at version 2, which the successor's invalidation covers"
    );
    assert_eq!(
        judged(at + 1, gone + 1, &answers),
        (Ok(Err(Six::Covered)), Ok(Some("1"))),
        "the same fill with its line recorded"
    );
    assert_eq!(
        judged(at, gone, &answers).0,
        Ok(Ok(())),
        "the successor's ledger ends ahead of its invalidation of the key"
    );
    assert_eq!(
        judged(at, gone + 1, &misses()),
        (Ok(Ok(())), Ok(None)),
        "no hit of the key"
    );
    assert_eq!(
        (acts[at - 1].op, acts[at - 1].key),
        (Op::Invalidate, key),
        "the act ahead of the key's second fill is its invalidation"
    );
    let mut first = misses();
    first[key as usize] = hit(&based, key, 1);
    assert_eq!(
        judged(at - 1, 0, &first),
        (Ok(Ok(())), Ok(None)),
        "the former's first unwritten act is the key's invalidation, which covers no version"
    );
}

#[test]
fn the_first_unwritten_act_names_its_key_and_its_version() {
    let pattern = pattern();
    let acts = pattern.acts();
    let at = acts.iter().position(|act| act.version == 2).unwrap() - 1;
    let gone = acts[at];
    assert_eq!((gone.op, gone.version), (Op::Invalidate, 1));
    let former = ledger_of(lines(&acts[..at], &vec![session(3, 2); at]));
    assert_eq!(unwritten(&pattern, &former), Some(gone));
    assert_eq!(unjudged(&pattern, &former), Some(gone.key));
    assert_eq!(
        pattern.issued(gone.key),
        2,
        "the key's last issued version stands above the unwritten act's"
    );
    let whole = ledger_of(lines(&acts, &vec![session(3, 2); acts.len()]));
    assert_eq!(unwritten(&pattern, &whole), None);

    let (before, after) = (
        opening(Opened::Cold, session(3, 2)),
        opening(Opened::Cold, session(3, 6)),
    );
    let own = ledger_of(Vec::new());
    let answers = misses();
    let started = |base: u64| {
        let based = pattern.clone().starting_at(base).unwrap();
        Case {
            pattern: &based,
            ledger: &own,
            open: &after,
            clean: false,
            answers: &answers,
            event: Event::Successor,
            peer: beside(&before, &former),
            boundary: Some(observed(&former, (session(3, 2), session(3, 6)), false)),
        }
        .successor()
    };
    assert_eq!(
        started(gone.version + 1),
        Ok(Ok(())),
        "a successor one above the unwritten invalidation's version"
    );
    assert_eq!(started(gone.version), Ok(Err(Six::Version)));
}

#[test]
fn a_cut_refuses_a_pattern_line_under_the_judged_opens_session() {
    let pattern = pattern();
    let acts = pattern.acts();
    let keys = KEYS as usize;
    let (former, judged) = (session(3, 4), session(4, 2));
    let open = opening(Opened::Cold, judged);
    let answers = misses();
    let read = |last: u64, event| {
        let mut sessions = vec![former; keys + 1];
        sessions[keys] = last;
        let ledger = ledger_of(lines(&acts[..=keys], &sessions));
        let case = Case {
            pattern: &pattern,
            ledger: &ledger,
            open: &open,
            clean: false,
            answers: &answers,
            event,
            peer: None,
            boundary: None,
        };
        (case.history(), case.verdict())
    };
    let refused = "a pattern line under the judged open's session, at a check of a cut";
    assert_eq!(
        read(judged, Event::Cut),
        (Err(refused.to_owned()), Err(refused.to_owned())),
        "the pattern's last line was acknowledged behind the cut, under the open the check judges"
    );
    assert_eq!(
        read(former, Event::Cut),
        (Ok(()), Ok(Some("7"))),
        "the same ledger with that line under the former session: the generation rose"
    );
    assert_eq!(
        read(judged, Event::Plain),
        (Ok(()), Ok(None)),
        "a check with no event judges a fill under its own open"
    );
}

#[test]
fn a_replace_refuses_a_pattern_line_under_the_judged_opens_session() {
    let pattern = pattern();
    let acts = pattern.acts();
    let (keys, half) = (KEYS as usize, KEYS as usize / 2);
    let (former, judged) = (session(3, 4), session(4, 2));
    let open = opening(Opened::Cold, judged);
    let answers = misses();
    let read = |rows: usize, event| {
        let mut sessions = vec![former; half];
        sessions.resize(rows, judged);
        let ledger = ledger_of(lines(&acts[..rows], &sessions));
        let case = Case {
            pattern: &pattern,
            ledger: &ledger,
            open: &open,
            clean: false,
            answers: &answers,
            event,
            peer: None,
            boundary: None,
        };
        (case.history(), case.verdict())
    };
    let refused = "a pattern line under the judged open's session, at a check of a replace";
    assert_eq!(
        read(keys, Event::Replace),
        (Err(refused.to_owned()), Err(refused.to_owned())),
        "six pattern lines under the former session and six under the open the check judges"
    );
    assert_eq!(
        read(half, Event::Replace),
        (Ok(()), Ok(None)),
        "the six lines under the former session alone: the open's generation is above theirs"
    );
    assert_eq!(
        read(keys, Event::Plain),
        (Ok(()), Ok(None)),
        "a check with no event judges fills under its own open"
    );
}

#[test]
fn a_cut_refuses_a_line_under_a_session_above_the_judged_opens() {
    let pattern = pattern();
    let acts = pattern.acts();
    let keys = KEYS as usize;
    let (former, judged, newest) = (session(3, 4), session(4, 2), session(4, 4));
    let rows = lines(&acts[..keys], &vec![former; keys]);
    let refilled = |under: u64| {
        let mut rows = rows.clone();
        rows.push(Line {
            seq: KEYS,
            session: under,
            ..rows[0]
        });
        ledger_of(rows)
    };
    let answers = misses();
    let read = |ledger: &Ledger, open: u64| {
        let open = opening(Opened::Cold, open);
        let case = Case {
            pattern: &pattern,
            ledger,
            open: &open,
            clean: false,
            answers: &answers,
            event: Event::Cut,
            peer: None,
            boundary: None,
        };
        (case.history(), case.verdict())
    };
    assert_eq!(
        read(&ledger_of(rows.clone()), judged),
        (Ok(()), Ok(Some("7"))),
        "twelve fills under generation 3 and an open under generation 4"
    );
    let refused = "a line under a session above the judged open's, at a check of a cut";
    assert_eq!(
        read(&refilled(newest), judged),
        (Err(refused.to_owned()), Err(refused.to_owned())),
        "a refill under a later session: the check judges an open that is no longer the newest"
    );
    assert_eq!(
        read(&refilled(newest), newest),
        (Ok(()), Ok(Some("7"))),
        "the same ledger judged under the newest open, whose own refill sets no generation"
    );
    assert_eq!(
        read(&refilled(judged), judged),
        (Ok(()), Ok(Some("7"))),
        "a refill under the judged open's own session"
    );
    let level = session(3, 6);
    assert_eq!(
        read(&ledger_of(rows.clone()), level),
        (Ok(()), Ok(None)),
        "an open under a later session of the ledger's generation"
    );
    assert_eq!(
        read(&refilled(level + 2), level),
        (Err(refused.to_owned()), Err(refused.to_owned())),
        "a refill under a later session of that generation"
    );
    let refusal = opening(Opened::Refused, judged);
    let case = Case {
        pattern: &pattern,
        ledger: &refilled(newest),
        open: &refusal,
        clean: false,
        answers: &[],
        event: Event::Cut,
        peer: None,
        boundary: None,
    };
    assert_eq!(
        (case.history(), case.verdict()),
        (Ok(()), Ok(Some("open"))),
        "a refused open reads its own label"
    );
}

#[test]
fn a_ledger_line_of_another_version_than_the_patterns_act_is_refused() {
    let pattern = pattern();
    let keys = KEYS as usize;
    let sessions = vec![session(3, 2); keys];
    let open = opening(Opened::Cold, session(3, 4));
    let answers = misses();
    let judged = |ledger: &Ledger| {
        let case = Case {
            pattern: &pattern,
            ledger,
            open: &open,
            clean: false,
            answers: &answers,
            event: Event::Plain,
            peer: None,
            boundary: None,
        };
        (case.history(), case.verdict())
    };
    let own = ledger_of(lines(&pattern.acts()[..keys], &sessions));
    assert_eq!(
        judged(&own),
        (Ok(()), Ok(None)),
        "the pattern's own versions"
    );
    let refused = "the ledger's lines are not the pattern's".to_owned();
    let raised = pattern.clone().starting_at(2).unwrap();
    let every = ledger_of(lines(&raised.acts()[..keys], &sessions));
    assert_eq!(
        judged(&every),
        (Err(refused.clone()), Err(refused.clone())),
        "every line one version above its act's"
    );
    let mut one = own.lines.clone();
    one[1].version += 1;
    assert_eq!(
        judged(&ledger_of(one)),
        (Err(refused.clone()), Err(refused)),
        "one line one version above its act's"
    );
}

#[test]
fn a_successors_hit_of_its_last_fill_below_the_formers_version_passes_rule_1_and_fails_rule_6() {
    let pattern = pattern();
    let keys = KEYS as usize;
    let raised = pattern.clone().starting_at(2).unwrap();
    let peer = opening(Opened::Cold, session(3, 2));
    let former = ledger_of(lines(&raised.acts()[..keys], &vec![session(3, 2); keys]));
    let own = ledger_of(lines(&pattern.acts()[..keys], &vec![session(3, 6); keys]));
    let cold = opening(Opened::Cold, session(3, 6));
    let hits: Vec<Answer> = (0..KEYS).map(|key| hit(&pattern, key, 1)).collect();
    let case = Case {
        pattern: &pattern,
        ledger: &own,
        open: &cold,
        clean: false,
        answers: &hits,
        event: Event::Successor,
        peer: beside(&peer, &former),
        boundary: Some(observed(&former, (session(3, 2), session(3, 6)), false)),
    };
    assert_eq!(
        case.verdict_under(Arm::Control),
        Ok(None),
        "each hit is the successor's last fill of its key, one version below the former's"
    );
    assert_eq!(case.verdict(), Ok(Some("6")));
    assert_eq!(case.successor(), Ok(Err(Six::Version)));
}

#[test]
fn rule_5_passes_the_codes_each_owner_records_behind_a_later_owner_and_fails_every_other_refusal() {
    let pattern = pattern();
    let keys = KEYS as usize;
    let own = ledger_of(lines(&pattern.acts()[..keys], &vec![session(3, 2); keys]));
    let judged = |composition: Composition, code: &str| {
        let open = Opening {
            reason_code: code.to_owned(),
            composition,
            ..opening(Opened::Refused, session(3, 4))
        };
        let case = Case {
            pattern: &pattern,
            ledger: &own,
            open: &open,
            clean: false,
            answers: &[],
            event: Event::Return,
            peer: None,
            boundary: None,
        };
        (case.verdict(), case.verdict_under(Arm::Control))
    };
    let (fixture, cache) = (Composition::Fixture, Composition::Cache { named: None });
    let gated = std::cell::Cell::new(false);
    super::binding::head_form! {
        gated.set(true);
    }
    let gated = gated.get();
    let rows = [
        (fixture, "StaleSession", true),
        (fixture, "store", false),
        (fixture, "lock", false),
        (fixture, "custody", false),
        (fixture, "Bootstrapping", false),
        (fixture, "Superseded", false),
        (fixture, "Exit::Retired", false),
        (fixture, "MetadataOutcome::StaleSession", false),
        (cache, "Recovery::Waits", gated),
        (cache, "Exit::Retired", gated),
        (cache, "Exit::Retire restart::Check::NotHolding", gated),
        (cache, "MetadataOutcome::StaleSession", gated),
        (cache, "Exit::Retire", false),
        (cache, "Exit::Retire restart::Check::Local", false),
        (cache, "Exit::Retire fresh::Check::Volume", false),
        (cache, "Exit::Stopped", false),
        (cache, "Exit::Deposed", false),
        (cache, "Exit::Refused Restart(Unheld)", false),
        (cache, "StoreError::Absent", false),
        (cache, "StoreError::Regression", false),
        (cache, "store", false),
        (cache, "Superseded", false),
        (cache, "StaleSession", false),
    ];
    for (composition, code, returned) in rows {
        let event = if returned { None } else { Some("5") };
        assert_eq!(
            judged(composition, code),
            (Ok(event), Ok(Some("open"))),
            "{composition:?} under {code}"
        );
    }
}

#[test]
fn a_passed_return_s_order_is_shown_by_a_ledger_line_of_a_later_generation_alone() {
    let pattern = pattern();
    let keys = KEYS as usize;
    let filled = |last: u64| {
        let mut sessions = vec![session(3, 2); keys];
        sessions[keys - 1] = last;
        ledger_of(lines(&pattern.acts()[..keys], &sessions))
    };
    let returned = opening(Opened::Refused, session(3, 4));
    let above = opening(Opened::Refused, session(5, 4));
    let unnamed = Opening {
        generation: None,
        session: None,
        reason_code: "Recovery::Waits".to_owned(),
        composition: Composition::Cache { named: None },
        ..returned.clone()
    };
    let refused = Opening {
        reason_code: "store".to_owned(),
        ..returned.clone()
    };
    let (none, hits) = (misses(), vec![hit(&pattern, 0, 1)]);
    let hits: Vec<Answer> = (hits.into_iter())
        .chain(none[1..].iter().cloned())
        .collect();
    let gated = std::cell::Cell::new(None);
    super::binding::head_form! {
        gated.set(Some(Order::Unshown));
    }
    type Row<'r> = (
        &'r str,
        &'r Opening,
        u64,
        Event,
        &'r [Answer],
        Option<Order>,
    );
    let rows: [Row<'_>; 10] = [
        (
            "the own generation alone",
            &returned,
            session(3, 2),
            Event::Return,
            &[],
            Some(Order::Unshown),
        ),
        (
            "a later generation's line",
            &returned,
            session(5, 2),
            Event::Return,
            &[],
            Some(Order::Shown),
        ),
        (
            "the next generation's line",
            &returned,
            session(4, 2),
            Event::Return,
            &none,
            Some(Order::Shown),
        ),
        (
            "a later session of the own generation",
            &returned,
            session(3, 8),
            Event::Return,
            &[],
            Some(Order::Unshown),
        ),
        (
            "lines of an earlier generation alone",
            &above,
            session(3, 2),
            Event::Return,
            &[],
            Some(Order::Unshown),
        ),
        (
            "a record of no generation",
            &unnamed,
            session(5, 2),
            Event::Return,
            &[],
            gated.get(),
        ),
        (
            "a refusal for another cause",
            &refused,
            session(5, 2),
            Event::Return,
            &[],
            None,
        ),
        (
            "a hit",
            &returned,
            session(5, 2),
            Event::Return,
            &hits,
            None,
        ),
        (
            "a check with no event",
            &returned,
            session(5, 2),
            Event::Plain,
            &[],
            None,
        ),
        (
            "a check of a cut",
            &returned,
            session(5, 2),
            Event::Cut,
            &[],
            None,
        ),
    ];
    for (row, open, last, event, answers, order) in rows {
        let ledger = filled(last);
        let case = Case {
            pattern: &pattern,
            ledger: &ledger,
            open,
            clean: false,
            answers,
            event,
            peer: None,
            boundary: None,
        };
        assert_eq!(case.history(), Ok(()), "{row}");
        assert_eq!(case.order(), order, "{row}");
        if order.is_some() {
            assert_eq!(case.verdict(), Ok(None), "{row}: the return passes");
        }
    }
}

#[test]
fn the_control_arm_refuses_an_accepted_open_below_the_ledger_s_last_line_under_a_return_and_a_successor()
 {
    let pattern = pattern();
    let keys = KEYS as usize;
    let ledger = ledger_of(lines(&pattern.acts()[..keys], &vec![session(3, 2); keys]));
    let warm = opening(Opened::Warm, session(2, 2));
    let hits: Vec<Answer> = (0..KEYS).map(|key| hit(&pattern, key, 1)).collect();
    let judged = |event: Event, open: &Opening| {
        let case = Case {
            pattern: &pattern,
            ledger: &ledger,
            open,
            clean: false,
            answers: &hits,
            event,
            peer: None,
            boundary: None,
        };
        let control = case.verdict_under(Arm::Control);
        assert_eq!(
            case.history_under(Arm::Control).err(),
            control.clone().err(),
            "{event:?}"
        );
        (case.verdict(), control)
    };
    let plain = "an open under a session below the ledger's last line's, at a check with no event";
    let control = "an open under a session below the ledger's last line's, at a control check of a return \
                   or of a successor";
    assert_eq!(
        judged(Event::Plain, &warm),
        (Err(plain.to_owned()), Err(plain.to_owned()))
    );
    for (event, rule) in [(Event::Return, "5"), (Event::Successor, "6")] {
        assert_eq!(
            judged(event, &warm),
            (Ok(Some(rule)), Err(control.to_owned())),
            "{event:?}"
        );
        let level = opening(Opened::Warm, session(3, 2));
        assert_eq!(
            judged(event, &level),
            (Ok(Some(rule)), Ok(None)),
            "{event:?}: an open at the ledger's last session"
        );
    }
}

#[test]
fn a_refused_open_under_a_pattern_line_s_session_is_judged_at_a_check_of_a_cut_and_of_a_replace() {
    let pattern = pattern();
    let keys = KEYS as usize;
    let ledger = ledger_of(lines(&pattern.acts()[..keys], &vec![session(3, 2); keys]));
    for event in [Event::Cut, Event::Replace] {
        let judged = |open: &Opening| {
            let case = Case {
                pattern: &pattern,
                ledger: &ledger,
                open,
                clean: false,
                answers: &misses(),
                event,
                peer: None,
                boundary: None,
            };
            (case.history().is_ok(), case.verdict().ok())
        };
        let refused = opening(Opened::Refused, session(3, 2));
        assert_eq!(judged(&refused), (true, Some(Some("open"))), "{event:?}");
        let cold = opening(Opened::Cold, session(3, 2));
        assert_eq!(judged(&cold), (false, None), "{event:?}: an accepted open");
    }
}

struct Carried {
    pattern: Pattern,
    based: Pattern,
    former: Ledger,
    own: Ledger,
    peer: Opening,
    pair: (u64, u64),
}

impl Carried {
    fn new() -> Self {
        Self::of(pattern())
    }

    fn of(pattern: Pattern) -> Self {
        let acts = pattern.acts();
        let ledger = |lines: Vec<Line>| {
            let header = Header::new("made-run-1", 4, pattern.seed, KEYS);
            let text = format!("{}\n", serde_json::json!(header));
            let mut ledger = Ledger::parse(&text, None).unwrap();
            ledger.lines = lines;
            ledger
        };
        let former = ledger(lines(&acts, &vec![session(3, 2); acts.len()]));
        let own = ledger(Vec::new());
        Self {
            based: pattern.clone().starting_at(3).unwrap(),
            pattern,
            former,
            own,
            peer: opening(Opened::Cold, session(3, 2)),
            pair: (session(3, 2), session(3, 6)),
        }
    }

    fn answers(&self) -> Vec<Answer> {
        let held = |key| match self.pattern.fate(key) {
            Fate::Once => hit(&self.based, key, 1),
            Fate::Twice => hit(&self.based, key, 2),
            Fate::Invalidated => Answer::Miss,
        };
        (0..KEYS).map(held).collect()
    }

    fn key(&self, fate: Fate) -> u64 {
        (0..KEYS)
            .find(|&key| self.pattern.fate(key) == fate)
            .unwrap()
    }

    fn record<'r>(&self, store: Store, replies: &'r [(Op, Outcome)]) -> Takeover<'r> {
        let last_seq = self.former.lines.last().map(|line| line.seq);
        Takeover {
            store,
            ..takeover(self.pair, last_seq, replies)
        }
    }

    fn case<'c>(
        &'c self,
        open: &'c Opening,
        answers: &'c [Answer],
        record: Takeover<'c>,
    ) -> Case<'c> {
        Case {
            pattern: &self.based,
            ledger: &self.own,
            open,
            clean: false,
            answers,
            event: Event::Successor,
            peer: beside(&self.peer, &self.former),
            boundary: Some(record.boundary(B).unwrap()),
        }
    }
}

const ANSWERED: [(Op, Outcome); 2] = [(Op::Fill, Outcome::Refused), (Op::Get, Outcome::Miss)];

#[test]
fn a_successor_over_the_carried_store_owes_a_warm_open_and_each_fill_the_former_acknowledged() {
    let scene = Carried::new();
    let warm = opening(Opened::Warm, session(3, 6));
    let cold = opening(Opened::Cold, session(3, 6));
    let held = scene.answers();
    let carried = scene.record(Store::Carried, &ANSWERED);
    let apart = scene.record(Store::Apart, &ANSWERED);
    let both = |case: &Case<'_>| (case.verdict(), case.verdict_under(Arm::Control));
    assert_eq!(
        both(&scene.case(&warm, &held, carried)),
        (Ok(None), Ok(None)),
        "a warm open that holds every acknowledged fill"
    );

    let opened_cold = scene.case(&cold, &held, carried);
    assert_eq!(
        both(&opened_cold),
        (Ok(Some("3")), Ok(Some("3"))),
        "a cold open"
    );
    assert!(!opened_cold.admitted(), "a cold open gets no refill");
    let apart_cold = scene.case(&cold, &held, apart);
    assert_eq!(
        (apart_cold.verdict(), apart_cold.admitted()),
        (Ok(None), true),
        "a successor over a store of its own may open cold"
    );

    let filled = (0..KEYS).filter(|key| scene.pattern.fate(*key) != Fate::Invalidated);
    for key in filled {
        let mut lost = held.clone();
        lost[key as usize] = Answer::Miss;
        assert_eq!(
            both(&scene.case(&warm, &lost, carried)),
            (Ok(Some("3")), Ok(Some("3"))),
            "key {key}: a miss of a fill the former acknowledged"
        );
        assert_eq!(
            scene.case(&warm, &lost, apart).verdict(),
            Ok(None),
            "key {key}: a successor over a store of its own holds none of the former's fills"
        );
    }
}

#[test]
fn a_successor_over_the_carried_store_that_answers_a_key_the_former_invalidated_fails_rule_2() {
    let scene = Carried::new();
    let warm = opening(Opened::Warm, session(3, 6));
    let key = scene.key(Fate::Invalidated);
    let mut stale = scene.answers();
    stale[key as usize] = hit(&scene.based, key, 1);
    let both = |case: &Case<'_>| (case.verdict(), case.verdict_under(Arm::Control));
    for store in [Store::Carried, Store::Reopened] {
        let later = opening(Opened::Warm, session(3, 8));
        let open = match store {
            Store::Reopened => &later,
            _ => &warm,
        };
        let case = scene.case(open, &stale, scene.record(store, &ANSWERED));
        assert_eq!(both(&case), (Ok(Some("2")), Ok(Some("2"))), "{store:?}");
    }
    let apart = scene.case(&warm, &stale, scene.record(Store::Apart, &ANSWERED));
    assert_eq!(
        both(&apart),
        (Ok(Some("6")), Ok(None)),
        "over a store of its own the hit is rule 6's to find"
    );
}

#[test]
fn a_successor_s_answer_is_stated_for_each_invalidation_the_former_acknowledged() {
    let scene = Carried::new();
    let warm = opening(Opened::Warm, session(3, 6));
    let answers = scene.answers();
    let carried = scene.record(Store::Carried, &ANSWERED);
    let expected: Vec<(u64, u64, Stood)> = (0..KEYS)
        .filter_map(|key| match scene.pattern.fate(key) {
            Fate::Once => None,
            Fate::Twice => Some((key, 1, Stood::Later)),
            Fate::Invalidated => Some((key, 1, Stood::Miss)),
        })
        .collect();
    assert!(expected.iter().any(|(.., stood)| *stood == Stood::Later));
    assert!(expected.iter().any(|(.., stood)| *stood == Stood::Miss));
    assert_eq!(scene.case(&warm, &answers, carried).invalidated(), expected);
    let key = scene.key(Fate::Invalidated);
    let mut stale = answers.clone();
    stale[key as usize] = hit(&scene.based, key, 1);
    let stated = scene.case(&warm, &stale, carried).invalidated();
    assert!(stated.contains(&(key, 1, Stood::Stale)), "{stated:?}");
    assert_eq!(
        [Stood::Miss, Stood::Later, Stood::Stale].map(Stood::word),
        ["miss", "later", "stale"]
    );
    let apart = scene.record(Store::Apart, &ANSWERED);
    assert_eq!(scene.case(&warm, &answers, apart).invalidated(), []);
    let mut ahead = scene.record(Store::Carried, &ANSWERED);
    ahead.last_seq = Some(KEYS - 1);
    assert_eq!(
        scene.case(&warm, &answers, ahead).invalidated(),
        [],
        "an invalidation behind the boundary is none the former acknowledged ahead of it"
    );
}

#[test]
fn a_successor_over_the_carried_store_may_miss_the_key_of_the_former_s_first_unrecorded_act() {
    let mut scene = Carried::new();
    let warm = opening(Opened::Warm, session(3, 6));
    let key = scene.key(Fate::Invalidated);
    let cut = (scene.former.lines.iter())
        .position(|line| line.op == Op::Invalidate && line.key == key)
        .unwrap();
    scene.former.lines.truncate(cut);
    scene.based = scene.pattern.clone().starting_at(2).unwrap();
    let written = |key: u64| {
        let last = scene.former.lines.iter().rfind(|line| line.key == key);
        match last {
            Some(line) if line.op == Op::Fill => hit(&scene.based, key, line.version),
            _ => Answer::Miss,
        }
    };
    let held: Vec<Answer> = (0..KEYS).map(written).collect();
    assert!(matches!(held[key as usize], Answer::Hit(_)));
    let carried = scene.record(Store::Carried, &ANSWERED);
    assert_eq!(scene.case(&warm, &held, carried).verdict(), Ok(None));
    let mut gone = held.clone();
    gone[key as usize] = Answer::Miss;
    assert_eq!(
        scene.case(&warm, &gone, carried).verdict(),
        Ok(None),
        "the invalidation in flight at the boundary took effect"
    );
    let other = (0..KEYS)
        .find(|other| *other != key && matches!(held[*other as usize], Answer::Hit(_)))
        .unwrap();
    let mut lost = held.clone();
    lost[other as usize] = Answer::Miss;
    assert_eq!(
        scene.case(&warm, &lost, carried).verdict(),
        Ok(Some("3")),
        "another key's acknowledged fill"
    );
}

#[test]
fn the_excuse_of_the_former_s_first_unrecorded_act_ends_once_the_successor_writes_its_key() {
    let mut scene = Carried::new();
    let warm = opening(Opened::Warm, session(3, 6));
    let key = scene.key(Fate::Twice);
    let cut = (scene.former.lines.iter())
        .position(|line| line.op == Op::Invalidate && line.key == key)
        .unwrap();
    scene.former.lines.truncate(cut);
    scene.based = scene.pattern.clone().starting_at(2).unwrap();
    let own = scene.based.acts();
    scene.own.lines = lines(&own, &vec![session(3, 6); own.len()]);
    let written = |key| match scene.pattern.fate(key) {
        Fate::Once => hit(&scene.based, key, 2),
        Fate::Twice => hit(&scene.based, key, 3),
        Fate::Invalidated => Answer::Miss,
    };
    let held: Vec<Answer> = (0..KEYS).map(written).collect();
    let carried = scene.record(Store::Carried, &ANSWERED);
    assert_eq!(scene.case(&warm, &held, carried).verdict(), Ok(None));
    let mut lost = held.clone();
    lost[key as usize] = Answer::Miss;
    assert_eq!(
        scene.case(&warm, &lost, carried).verdict(),
        Ok(Some("3")),
        "the successor's own second fill of the key that the former's cut act names"
    );
}

#[test]
fn a_later_open_of_the_successor_s_cell_is_judged_by_the_boundary_of_the_open_that_took_over() {
    let scene = Carried::new();
    let later = opening(Opened::Cold, session(3, 8));
    let first = opening(Opened::Cold, session(3, 6));
    let reopened = scene.record(Store::Reopened, &ANSWERED);
    let missed = misses();
    let case = scene.case(&later, &missed, reopened);
    assert_eq!(
        (case.verdict(), case.admitted()),
        (Ok(None), true),
        "a cold restart that lost its fills behind no clean stop"
    );
    let refusal = Err(pair_refusal(scene.pair));
    assert_eq!(
        scene.case(&first, &missed, reopened).verdict(),
        refusal,
        "a later open stands above the open that took over"
    );
    let carried = scene.record(Store::Carried, &ANSWERED);
    assert_eq!(
        scene.case(&later, &missed, carried).verdict(),
        refusal,
        "the open that took over is the judged open itself"
    );
    let acked = [(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Miss)];
    let late = scene.record(Store::Reopened, &acked);
    assert_eq!(scene.case(&later, &missed, late).verdict(), Ok(Some("6")));
}

#[test]
fn a_silent_former_fails_rule_6_and_a_former_that_answers_two_errors_passes() {
    let scene = Carried::new();
    let warm = opening(Opened::Warm, session(3, 6));
    let held = scene.answers();
    let judged = |record: Takeover<'_>| {
        let case = scene.case(&warm, &held, record);
        (case.verdict(), case.successor())
    };
    let errors = [(Op::Fill, Outcome::Error), (Op::Get, Outcome::Error)];
    let answered = scene.record(Store::Carried, &errors);
    assert_eq!(judged(answered), (Ok(None), Ok(Ok(()))));
    for replies in [&[][..], &[(Op::Fill, Outcome::Refused)]] {
        let silent = Takeover {
            silent: true,
            ..scene.record(Store::Carried, replies)
        };
        let failed = (Ok(Some("6-silent")), Ok(Err(Six::Silent)));
        assert_eq!(judged(silent), failed, "{replies:?}");
    }
    let acked = [(Op::Fill, Outcome::Acked)];
    let late = Takeover {
        silent: true,
        ..scene.record(Store::Carried, &acked)
    };
    assert_eq!(
        judged(late),
        (Ok(Some("6")), Ok(Err(Six::Late))),
        "an acknowledgment behind the boundary is read ahead of the silence"
    );
    let mut behind = scene.record(Store::Carried, &ANSWERED);
    behind.last_seq = behind.last_seq.map(|last| last - 1);
    assert_eq!(
        scene.case(&warm, &held, behind).successor(),
        Ok(Err(Six::Late)),
        "a line of the former's ledger behind the boundary"
    );
}

#[test]
fn a_silent_former_whose_own_end_the_boundary_states_passes_rule_6_and_a_late_line_beside_it_fails()
{
    let scene = Carried::new();
    let warm = opening(Opened::Warm, session(3, 6));
    let held = scene.answers();
    let judged = |record: Takeover<'_>| {
        let case = scene.case(&warm, &held, record);
        (case.verdict(), case.successor())
    };
    let end = (
        "Exit::Rerun(ControllerEvent): DeviceRequest",
        "2026-12-24T10:00:03Z",
    );
    let ended = Takeover {
        silent: true,
        ended: Some(end),
        ..scene.record(Store::Carried, &[])
    };
    assert_eq!(judged(ended), (Ok(None), Ok(Ok(()))));
    fn stated<'t>(record: Takeover<'t>) -> Option<Former<'t>> {
        record.boundary(B).unwrap().former()
    }
    let (cause, at) = end;
    assert_eq!(stated(ended), Some(Former::Ended { cause, at }));
    let unstated = Takeover {
        ended: None,
        ..ended
    };
    assert_eq!(stated(unstated), None);
    assert_eq!(
        judged(unstated),
        (Ok(Some("6-silent")), Ok(Err(Six::Silent)))
    );
    let answered = Takeover {
        ended: Some(end),
        ..scene.record(Store::Carried, &ANSWERED)
    };
    assert_eq!(
        stated(answered),
        Some(Former::Answered(&ANSWERED)),
        "a former that answered is judged by its replies"
    );
    let mut behind = ended;
    behind.last_seq = behind.last_seq.map(|last| last - 1);
    assert_eq!(
        judged(behind),
        (Ok(Some("6")), Ok(Err(Six::Late))),
        "a line of the former's ledger behind the boundary, beside the former's own end"
    );
}

#[test]
fn a_successor_with_no_line_of_its_own_owes_the_former_s_fill_of_its_first_key() {
    let seeded = (0..64)
        .map(|seed| Pattern::new(seed, KEYS, classes(), &[1, 3]).unwrap())
        .find(|pattern| pattern.fate(0) == Fate::Once)
        .expect("a seed whose first key is filled once");
    let mut scene = Carried::of(seeded);
    let warm = opening(Opened::Warm, session(3, 6));
    let mut lost = scene.answers();
    lost[0] = Answer::Miss;
    let carried = scene.record(Store::Carried, &ANSWERED);
    assert_eq!(
        scene.case(&warm, &scene.answers(), carried).verdict(),
        Ok(None)
    );
    assert_eq!(
        scene.case(&warm, &lost, carried).verdict(),
        Ok(Some("3")),
        "the key of the successor's own first act, with no line of the successor"
    );
    let later = opening(Opened::Warm, session(3, 8));
    let reopened = scene.record(Store::Reopened, &ANSWERED);
    let stopped = |answers: &[Answer]| {
        let case = Case {
            clean: true,
            ..scene.case(&later, answers, reopened)
        };
        case.verdict()
    };
    assert_eq!(stopped(&scene.answers()), Ok(None));
    assert_eq!(
        stopped(&lost),
        Ok(Some("3")),
        "a later open behind a clean stop that lost the former's fill of the first key"
    );
    let mut unissued = scene.answers();
    unissued[0] = hit(&scene.based, 0, 3);
    assert_eq!(
        scene.case(&warm, &unissued, carried).verdict(),
        Ok(Some("1")),
        "the bytes of the successor's own first fill, which no line of its ledger shows"
    );
    let owed = scene
        .case(&warm, &lost, carried)
        .inherited_under(Arm::Event);
    let filled = (0..KEYS).filter(|key| scene.pattern.fate(*key) != Fate::Invalidated);
    let expected = Inherited {
        owed: filled.clone().count() as u64,
        hit: filled.count() as u64 - 1,
        missed: vec![0],
        excused: Vec::new(),
    };
    assert_eq!(owed, Ok(Some(expected)));
    let apart = scene.record(Store::Apart, &ANSWERED);
    let unowed = scene.case(&warm, &lost, apart).inherited_under(Arm::Event);
    assert_eq!(unowed, Ok(None), "a store of its own inherits no key");
    let own: Vec<_> = scene.based.acts().into_iter().skip(1).take(1).collect();
    scene.own.lines = lines(&own, &[session(3, 6)]);
    scene.own.lines[0].seq = 0;
    let refilled = scene.case(&warm, &lost, carried);
    assert_eq!(
        refilled.history().err(),
        Some("the ledger's lines are not the pattern's".to_owned()),
        "a successor's ledger that begins behind its first act is no fill of its pattern"
    );
}

#[test]
fn rule_6_passes_a_refused_successor_s_former_that_serves_on_under_its_open_and_fails_each_other_form()
 {
    let pattern = pattern();
    let acts = pattern.acts();
    let own = session(3, 2);
    let key = (0..KEYS)
        .find(|&key| pattern.fate(key) == Fate::Once)
        .expect("a key the pattern fills once");
    let marked = lines(&acts, &vec![own; acts.len()]);
    let mark = marked.len() as u64 - 1;
    let refill = |seq: u64, session: u64| Line {
        seq,
        op: Op::Fill,
        key,
        version: 1,
        session,
    };
    let ledger = ledger_of([marked.clone(), vec![refill(mark + 1, own)]].concat());
    let cold = opening(Opened::Cold, own);
    let answers: Vec<Answer> = (0..KEYS)
        .map(|key| match pattern.fate(key) {
            Fate::Once => hit(&pattern, key, 1),
            Fate::Twice => hit(&pattern, key, 2),
            Fate::Invalidated => Answer::Miss,
        })
        .collect();
    let served = [(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Hit)];
    let probed = Some((mark + 1, key, 1));
    let whole = Scene {
        pattern: &pattern,
        ledger: &ledger,
        open: &cold,
        clean: false,
        event: Event::Successor,
        peer: None,
        boundary: Some(Boundary::refused(own, Some(mark), probed, &served, false)),
    };
    assert_eq!(six(&whole, &answers), Ok(()));
    assert_eq!(whole.verdict(&answers), None);
    assert!(whole.boundary.unwrap().witnessed(&ledger));
    let warm = opening(Opened::Warm, own);
    let mut lost = answers.clone();
    lost[key as usize] = Answer::Miss;
    let missed = Scene {
        open: &warm,
        ..whole
    };
    assert_eq!(
        missed.verdict(&answers),
        None,
        "a warm owner that holds each fill"
    );
    assert_eq!(
        missed.verdict(&lost),
        Some("3"),
        "a warm owner that lost an acknowledged fill behind the record"
    );

    let failed = |scene: &Scene<'_>, part: Six, what: &str| {
        assert_eq!(six(scene, &answers), Err(part), "{what}");
        assert_eq!(scene.verdict(&answers), Some("6"), "{what}");
    };
    for (replies, what) in [
        (
            [(Op::Fill, Outcome::Error), (Op::Get, Outcome::Hit)],
            "a fill that the former answered with an error",
        ),
        (
            [(Op::Fill, Outcome::Refused), (Op::Get, Outcome::Hit)],
            "a fill that the former refused",
        ),
        (
            [(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Miss)],
            "a get that the former answered with a miss",
        ),
        (
            [(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Mismatched)],
            "a get whose bytes are not the fill's",
        ),
    ] {
        let unserved = Scene {
            boundary: Some(Boundary::refused(own, Some(mark), probed, &replies, false)),
            ..whole
        };
        failed(&unserved, Six::Unserved, what);
        let control = Case {
            pattern: &pattern,
            ledger: &ledger,
            open: &cold,
            clean: false,
            answers: &answers,
            event: Event::Successor,
            peer: None,
            boundary: unserved.boundary,
        };
        assert_eq!(control.verdict_under(Arm::Control), Ok(None), "{what}");
    }
    for replies in [&[][..], &served[..1]] {
        let silent = Scene {
            boundary: Some(Boundary::refused(own, Some(mark), probed, replies, true)),
            ..whole
        };
        let what = "a former that left an ask unanswered";
        assert_eq!(six(&silent, &answers), Err(Six::Silent), "{what}");
        assert_eq!(silent.verdict(&answers), Some("6-silent"), "{what}");
    }
    let again = opening(Opened::Cold, session(3, 4));
    let restarted = Scene {
        open: &again,
        ..whole
    };
    failed(&restarted, Six::Restarted, "an open behind the refusal's");
    let later = [
        marked.clone(),
        vec![refill(mark + 1, own), refill(mark + 2, session(3, 4))],
    ];
    let later = ledger_of(later.concat());
    let outlived = Scene {
        ledger: &later,
        ..whole
    };
    failed(
        &outlived,
        Six::Restarted,
        "a line of a later session behind the probed line",
    );

    let unfilled = ledger_of(marked.clone());
    let lacking = Scene {
        ledger: &unfilled,
        ..whole
    };
    failed(&lacking, Six::Unledgered, "no line at the probed seq");
    assert!(!whole.boundary.unwrap().witnessed(&unfilled));
    let unnamed = Scene {
        boundary: Some(Boundary::refused(own, Some(mark), None, &served, false)),
        ..whole
    };
    failed(&unnamed, Six::Unledgered, "a record that names no line");
    let other = ledger_of([marked.clone(), vec![refill(mark + 1, session(3, 4))]].concat());
    let foreign = Scene {
        ledger: &other,
        ..whole
    };
    failed(&foreign, Six::Unledgered, "a fill under another session");
    let twice = (0..KEYS)
        .find(|&key| pattern.fate(key) == Fate::Twice)
        .expect("a key the pattern fills twice");
    let another = Line {
        key: twice,
        version: 2,
        ..refill(mark + 1, own)
    };
    let miskeyed = ledger_of([marked, vec![another]].concat());
    let elsewhere = Scene {
        ledger: &miskeyed,
        ..whole
    };
    failed(
        &elsewhere,
        Six::Unledgered,
        "a refill of another key at the probed seq",
    );
    let fills = KEYS - 1;
    assert_eq!(acts[KEYS as usize].op, Op::Invalidate);
    let early = Scene {
        boundary: Some(Boundary::refused(
            own,
            Some(fills),
            Some((fills + 1, key, 1)),
            &served,
            false,
        )),
        ..whole
    };
    failed(&early, Six::Unledgered, "an invalidation at the probed seq");

    let past = Scene {
        boundary: Some(Boundary::refused(
            own,
            Some(mark + 2),
            probed,
            &served,
            false,
        )),
        ..whole
    };
    assert_eq!(
        past.judged(&answers),
        Err("the takeover boundary marks a line the former's ledger does not hold".to_owned())
    );
    let taken = takeover((own, session(3, 6)), Some(mark), &[]);
    assert!(taken.boundary(A).unwrap().witnessed(&unfilled));
}
