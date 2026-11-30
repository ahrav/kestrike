use super::ledger::{Book, Header, LEDGER, Ledger, Line};
use super::ops::{Class, Op};
use super::owner::Opened;
use super::owner_tests::Scratch;
use super::pattern::{DEFAULT_KEYS, Fate, Pattern};
use super::rules::{Answer, Case, Event, Opening, admitted, filled, follows, superseded, unjudged};

pub(crate) const SEED: u64 = 11;
pub(crate) const KEYS: u64 = 12;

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

#[test]
fn the_pattern_is_a_function_of_its_seed_and_key() {
    let pattern = pattern();
    for fate in [Fate::Once, Fate::Twice, Fate::Invalidated] {
        assert!((0..KEYS).any(|key| pattern.fate(key) == fate), "{fate:?}");
    }
    let acts = pattern.acts();
    assert!(
        (acts[..KEYS as usize].iter().enumerate())
            .all(|(key, act)| (act.op, act.key, act.version) == (Op::Fill, key as u64, 1))
    );
    let twice = (0..KEYS)
        .filter(|&key| pattern.fate(key) == Fate::Twice)
        .count();
    let invalidated = (0..KEYS)
        .filter(|&key| pattern.fate(key) == Fate::Invalidated)
        .count();
    assert_eq!(acts.len(), KEYS as usize + 2 * twice + invalidated);
    assert_eq!(acts, self::pattern().acts());
    assert_eq!(pattern.content(3, 2), self::pattern().content(3, 2));
    assert_ne!(pattern.content(3, 1), pattern.content(3, 2));
    let other = Pattern::new(SEED + 1, KEYS, classes(), &[1, 3]).unwrap();
    assert_ne!(pattern.content(3, 1), other.content(3, 1));
    assert!(Pattern::new(SEED, 0, classes(), &[1, 3]).is_err());
    assert!(Pattern::new(SEED, KEYS, classes(), &[1]).is_err());
    assert!(Pattern::new(SEED, KEYS, classes(), &[0, 0]).is_err());
    assert!(Pattern::new(SEED, KEYS, classes(), &[u64::MAX, 1]).is_err());
}

#[test]
fn the_rules_judge_a_hit_of_the_unjudged_key_and_rules_5_and_6_each_clause() {
    let pattern = pattern();
    let acts = pattern.acts();
    let line = |seq: usize, session: u64| Line {
        seq: seq as u64,
        op: acts[seq].op,
        key: acts[seq].key,
        version: acts[seq].version,
        session,
    };
    let ledger_of = |lines: Vec<Line>| {
        let header = Header::new("made-run-1", 4, SEED, KEYS);
        let mut ledger = Ledger::parse(&format!("{}\n", serde_json::json!(header)), None).unwrap();
        ledger.lines = lines;
        ledger
    };
    let session = |generation: u64, attempt: u64| (generation << 32) + attempt;
    let opening = |open, session| Opening {
        open,
        reason_code: "Open".to_owned(),
        generation: Some(session >> 32),
        session: Some(session),
        owner_file: true,
    };
    let hit = |key: u64, version: u64| Answer::Hit {
        version,
        bytes: pattern.content(key, version),
        at_us: 0,
    };
    let first = ledger_of(
        (0..KEYS as usize)
            .map(|seq| line(seq, session(3, 2)))
            .collect(),
    );
    let skipped = unjudged(&pattern, &first).unwrap();
    let judged = |answers: &[Answer], open: &Opening, event, peer| {
        Case {
            pattern: &pattern,
            ledger: &first,
            open,
            clean: true,
            answers,
            event,
            peer,
        }
        .verdict()
    };
    let warm = opening(Opened::Warm, session(3, 4));
    let mut answers: Vec<Answer> = (0..KEYS).map(|key| hit(key, 1)).collect();
    assert_eq!(judged(&answers, &warm, Event::Plain, None), None);
    let Answer::Hit { bytes, .. } = &mut answers[skipped as usize] else {
        unreachable!()
    };
    bytes[0] ^= 1;
    assert_eq!(judged(&answers, &warm, Event::Plain, None), Some("1"));
    let judged_key = (0..KEYS).find(|&key| key != skipped).unwrap() as usize;
    let held = std::mem::replace(&mut answers[judged_key], Answer::Other);
    assert_eq!(judged(&answers, &warm, Event::Plain, None), Some("1"));
    answers[skipped as usize] = Answer::Miss;
    assert_eq!(judged(&answers, &warm, Event::Plain, None), Some("3"));
    answers[judged_key] = held;
    let lost = answers.clone();
    assert_eq!(
        judged(&answers, &warm, Event::Plain, None),
        None,
        "rule 3 skips the key"
    );

    let returned = Opening {
        reason_code: superseded(),
        ..opening(Opened::Refused, session(3, 4))
    };
    assert_eq!(judged(&[], &returned, Event::Return, None), None);
    assert_eq!(
        judged(&[hit(0, 1)], &returned, Event::Return, None),
        Some("5")
    );

    let answers: Vec<Answer> = (0..KEYS).map(|key| hit(key, 1)).collect();
    let peer = opening(Opened::Cold, session(3, 1));
    let former = ledger_of(vec![line(0, session(3, 1))]);
    let ok = judged(&answers, &warm, Event::Successor, Some((&peer, &former)));
    assert_eq!(ok, None);
    let late = ledger_of(vec![line(0, session(3, 5))]);
    let behind = judged(&answers, &warm, Event::Successor, Some((&peer, &late)));
    assert_eq!(
        behind,
        Some("6"),
        "the former acknowledged under a session behind the successor's"
    );
    let refused = opening(Opened::Refused, session(3, 1));
    let none = judged(&answers, &warm, Event::Successor, Some((&refused, &former)));
    assert_eq!(none, Some("6"));
    let key = acts[0].key;
    let invalidation = Line {
        seq: 1,
        op: Op::Invalidate,
        key,
        version: 1,
        session: session(3, 1),
    };
    let fill = Line {
        seq: 0,
        op: Op::Fill,
        key,
        version: 1,
        session: session(3, 1),
    };
    let only = ledger_of(Vec::new());
    let theirs = ledger_of(vec![fill, invalidation]);
    let case = Case {
        pattern: &pattern,
        ledger: &only,
        open: &warm,
        clean: false,
        answers: &[hit(key, 1)],
        event: Event::Successor,
        peer: Some((&peer, &theirs)),
    };
    assert_eq!(case.verdict(), Some("6"), "rule 2 holds over both ledgers");
    let again = ledger_of(vec![Line {
        session: session(3, 4),
        ..fill
    }]);
    let mut case = Case {
        ledger: &again,
        ..case
    };
    assert_eq!(case.verdict(), Some("6"), "a later fill clears no cover");
    let filled_only = ledger_of(vec![fill]);
    case.peer = Some((&peer, &filled_only));
    assert_eq!(case.verdict(), None);

    let mut lines = first.lines.clone();
    lines.push(Line {
        seq: KEYS,
        op: Op::Fill,
        key: skipped,
        version: 1,
        session: session(3, 2),
    });
    let refilled = ledger_of(lines);
    let case = Case {
        pattern: &pattern,
        ledger: &refilled,
        open: &warm,
        clean: true,
        answers: &lost,
        event: Event::Plain,
        peer: None,
    };
    assert_eq!(case.verdict(), Some("3"), "a recorded refill ends the skip");
}

#[test]
fn the_ledger_is_read_strictly_and_drops_a_torn_last_line() {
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
    let mut book = Book::unlocked(full, 12, 0);
    let first = book.append(Op::Fill, 3, 1, 4294967298).unwrap_err();
    let second = book.append(Op::Fill, 3, 1, 4294967297).unwrap_err();
    assert!(!first.contains("earlier"), "{first}");
    assert!(second.contains("earlier"), "{second}");
}

#[test]
fn the_event_the_open_record_and_the_ledgers_lines_are_read_strictly() {
    assert_eq!(DEFAULT_KEYS, 2048);
    assert_eq!(pattern().classes(), classes());
    let workload =
        super::inputs::Workload::parse(include_bytes!("fixtures/workload.json")).unwrap();
    let made = Pattern::new(SEED, KEYS, workload.classes().unwrap(), workload.weights());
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
    let line = "{\"form\":1,\"generation\":3,\"open\":\"cold\",\"owner_file\":false,\"reason_code\":\"Open\",\"session\":12884901890}\n";
    let open = Opening::parse(line).unwrap();
    assert_eq!(
        (open.open, open.generation, open.session, open.owner_file),
        (Opened::Cold, Some(3), Some(12_884_901_890), false)
    );
    for other in [
        line.replace("\"form\":1", "\"form\":2"),
        line.replace("cold", "lukewarm"),
        line.replace("false", "0"),
        line.replace("\"generation\":3,", ""),
        line.trim_end().to_owned(),
    ] {
        assert_eq!(Opening::parse(&other), None, "{other}");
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
    let header = Header::new("made-run-1", 4, SEED, KEYS);
    let mut ledger = Ledger::parse(&format!("{}\n", serde_json::json!(header)), None).unwrap();
    let line = |seq: usize, op, key, version| Line {
        seq: seq as u64,
        op,
        key,
        version,
        session: 9,
    };
    ledger.lines = (0..3)
        .map(|seq| line(seq, acts[seq].op, acts[seq].key, acts[seq].version))
        .collect();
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
}
