use std::path::PathBuf;

use serde_json::{Value, json};

use super::super::boundary::{Excluded, INSTANCE, Last, Record, Silent, boundary, read};
use super::super::commands::{ledgered, peer};
use super::super::exercise::{
    composed, composing, open_record, opening, record_name, start_record, tenure_record,
};
use super::super::ledger::{Book, LEDGER, Ledger};
use super::super::ops::{Op, Outcome};
use super::super::owner::{OpenRecord, Opened};
use super::super::pattern::Fate;
use super::super::rules::{Composition, OPENED_COLD, OPENED_WARM, Peer};
use super::super::rules_tests::{KEYS, SEED, pattern};
use super::super::state;
use super::{
    Cell, FORMER, Mem, OWN, gated_cell, gated_former, gated_noted, gated_start, loaded_digest,
    opened, seen,
};

const A: &str = "i-0123456789abcdef0";
const B: &str = "i-0fedcba9876543210";
const ANSWERED: [(Op, Outcome); 2] = [(Op::Fill, Outcome::Refused), (Op::Get, Outcome::Miss)];

fn taken_over(open: Opened, named: bool) -> (Cell, Mem) {
    INSTANCE.set(Some(B.to_owned()));
    let (mut cell, mut mem) = gated_cell(open);
    gated_noted(&cell, &gated_start(&cell, named));
    gated_former(&mut cell);
    let (_, ledger) = cell.exercise.peer.clone().unwrap();
    let header = cell.exercise.header();
    let (_, mut book) = Book::open(ledger.parent().unwrap(), &header)
        .unwrap()
        .unwrap();
    for act in &pattern().acts()[1..] {
        book.append(act.op, act.key, act.version, FORMER).unwrap();
    }
    for key in 0..KEYS {
        match pattern().fate(key) {
            Fate::Once => drop(mem.held.insert(key, 1)),
            Fate::Twice => drop(mem.held.insert(key, 2)),
            Fate::Invalidated => {}
        }
    }
    (cell, mem)
}

fn former(cell: &Cell) -> Ledger {
    peer(&cell.exercise).unwrap().unwrap().0.1
}

fn probed(cell: &Cell, replies: &[(Op, Outcome)]) -> Record {
    let last = former(cell).lines.len() - 1;
    marked_at(cell, last, replies)
}

fn marked_at(cell: &Cell, at: usize, replies: &[(Op, Outcome)]) -> Record {
    let mut lines = former(cell).lines;
    lines.truncate(at + 1);
    let last = lines.last().unwrap();
    Record {
        run: cell.exercise.base.run.clone(),
        cycle: cell.exercise.base.cycle,
        former: (A.to_owned(), FORMER),
        successor: (B.to_owned(), Some(OWN)),
        last_acknowledged: Some(Last {
            seq: last.seq,
            key: last.key,
            at: "2026-12-24T09:59:30Z".to_owned(),
        }),
        invalidated: (lines.iter())
            .filter(|line| line.op == Op::Invalidate)
            .map(|line| (line.key, line.version))
            .collect(),
        excluded: Excluded::Listing {
            asked: "2026-12-24T09:59:58Z".to_owned(),
            detached: "2026-12-24T10:00:00Z".to_owned(),
            at: [
                "2026-12-24T10:05:00Z".to_owned(),
                "2026-12-24T10:10:00Z".to_owned(),
            ],
            marked: "2026-12-24T10:10:05Z".to_owned(),
            listened: true,
            ledger: Some(
                super::super::boundary::closed(&cell.exercise.peer.as_ref().unwrap().1).unwrap(),
            ),
        },
        replies: replies.to_vec(),
        silent: None,
        former_end: None,
        former_end_refused: None,
    }
}

const LOST: &str = "Exit::Rerun(ControllerEvent): DeviceRequest";

/// A record of a former owner that nobody heard at `mark` and at `probe`, whose end record states `cause` and bears the instant `at`.
fn ended_by(record: Record, cause: Option<&str>, at: &str) -> Record {
    let mut record = Record {
        replies: Vec::new(),
        silent: Some(Silent::Ended),
        former_end: Some((cause.map(str::to_owned), at.to_owned())),
        ..record
    };
    *record.listened_mut() = false;
    record
}

fn resulted(cell: &Cell, mem: &mut Mem) -> Value {
    let (exit, out) = cell.check(&seen("b1", true), Some(mem));
    assert_eq!(exit, 0, "{out}");
    super::tagged(&out, "RESULT").expect("the check's result")
}

pub(super) fn given(cell: &mut Cell, record: &Record) -> PathBuf {
    let dir = cell
        .exercise
        .workload
        .parent()
        .unwrap()
        .join("peer-boundary");
    if !dir.exists() {
        std::fs::create_dir(&dir).unwrap();
    }
    let path = dir.join("boundary");
    std::fs::write(&path, record.line()).unwrap();
    cell.exercise.boundary = Some(path.clone());
    path
}

pub(super) fn judged(cell: &Cell, mem: &mut Mem) -> (i32, Option<(bool, String)>, Vec<Value>) {
    let (exit, out) = cell.check(&seen("b1", true), Some(mem));
    let result = super::tagged(&out, "RESULT").map(|result| {
        let reason = result["reason_code"].as_str().unwrap().to_owned();
        (result["ok"].as_bool().unwrap(), reason)
    });
    let invalidated = (out.lines())
        .filter_map(|line| line.strip_prefix("INVALIDATED "))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (exit, result, invalidated)
}

pub(super) fn failed(rule: &str) -> Option<(bool, String)> {
    Some((false, format!("check:{rule}")))
}

fn answers(stale: Option<u64>) -> Vec<Value> {
    let stated = |key| {
        let answer = match pattern().fate(key) {
            Fate::Once => return None,
            _ if stale == Some(key) => "stale",
            Fate::Twice => "later",
            Fate::Invalidated => "miss",
        };
        Some(json!({"key": key, "version": 1, "answer": answer}))
    };
    (0..KEYS).filter_map(stated).collect()
}

fn key_of(fate: Fate) -> u64 {
    (0..KEYS).find(|&key| pattern().fate(key) == fate).unwrap()
}

#[test]
fn a_takeover_passes_where_the_former_answered_no_acknowledgment_and_no_hit_and_the_successor_holds_its_fills()
 {
    let errors = [(Op::Fill, Outcome::Error), (Op::Get, Outcome::Error)];
    for replies in [ANSWERED, errors] {
        for arm in [
            super::super::rules::Arm::Event,
            super::super::rules::Arm::Control,
        ] {
            let (mut cell, mut mem) = taken_over(Opened::Warm, true);
            cell.exercise.arm = arm;
            let record = probed(&cell, &replies);
            given(&mut cell, &record);
            let (exit, result, invalidated) = judged(&cell, &mut mem);
            let passed = Some((true, "opened warm".to_owned()));
            assert_eq!((exit, result), (0, passed), "{replies:?} {arm:?}");
            assert_eq!(invalidated, answers(None), "{replies:?} {arm:?}");
            assert!(invalidated.iter().any(|line| line["answer"] == "miss"));
            assert!(invalidated.iter().any(|line| line["answer"] == "later"));
            assert_eq!(
                mem.asked, KEYS as usize,
                "check reads each key and fills none"
            );
        }
    }
}

#[test]
fn a_former_that_acknowledged_or_served_behind_the_boundary_reads_check_6() {
    for late in [
        (Op::Fill, Outcome::Acked),
        (Op::Get, Outcome::Hit),
        (Op::Get, Outcome::Mismatched),
    ] {
        let (mut cell, mut mem) = taken_over(Opened::Warm, true);
        let mut replies = ANSWERED;
        replies[usize::from(late.0 == Op::Get)] = late;
        let record = probed(&cell, &replies);
        given(&mut cell, &record);
        let (exit, result, _) = judged(&cell, &mut mem);
        assert_eq!((exit, result), (0, failed("6")), "{late:?}");
    }
    let (mut cell, mut mem) = taken_over(Opened::Warm, true);
    let last = former(&cell).lines.len() - 1;
    let record = marked_at(&cell, last - 1, &ANSWERED);
    given(&mut cell, &record);
    let late = former(&cell).lines[last];
    match late.op {
        Op::Fill => drop(mem.held.remove(&late.key)),
        _ => drop(mem.held.insert(late.key, late.version)),
    }
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!(
        (exit, result),
        (0, failed("6")),
        "a line of the former's ledger behind last_seq"
    );
}

#[test]
fn a_silent_former_reads_check_6_whichever_word_its_record_states() {
    for silent in [Silent::Ended, Silent::Unanswered] {
        for replies in [&[][..], &ANSWERED[..1]] {
            let (mut cell, mut mem) = taken_over(Opened::Warm, true);
            let record = Record {
                silent: Some(silent),
                ..probed(&cell, replies)
            };
            given(&mut cell, &record);
            let (exit, result, _) = judged(&cell, &mut mem);
            assert_eq!(
                (exit, result),
                (0, failed("6-silent")),
                "{silent:?} {replies:?}"
            );
        }
    }
}

#[test]
fn a_successor_that_opened_cold_or_lost_an_acknowledged_fill_reads_check_3() {
    let (mut cell, mut mem) = taken_over(Opened::Cold, false);
    let record = probed(&cell, &ANSWERED);
    given(&mut cell, &record);
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!((exit, result), (0, failed("3")), "a cold open");
    assert_eq!(mem.asked, KEYS as usize, "a cold open gets no refill");
    drop(cell);
    let (mut cell, mut mem) = taken_over(Opened::Cold, false);
    cell.pattern_published();
    cell.exercise.boundary = None;
    cell.exercise.peer = None;
    cell.exercise.event = super::Event::Plain;
    mem.held.clear();
    let (exit, result, _) = judged(&cell, &mut mem);
    let cold = Some((true, OPENED_COLD.to_owned()));
    assert_eq!(
        (exit, result),
        (0, cold),
        "with no takeover the same cold open passes"
    );
    drop(cell);

    for key in [key_of(Fate::Once), key_of(Fate::Twice)] {
        let (mut cell, mut mem) = taken_over(Opened::Warm, true);
        let record = probed(&cell, &ANSWERED);
        given(&mut cell, &record);
        mem.held.remove(&key);
        let (exit, result, _) = judged(&cell, &mut mem);
        assert_eq!((exit, result), (0, failed("3")), "key {key}: a lost fill");
    }
}

#[test]
fn a_key_the_former_invalidated_ahead_of_the_boundary_that_answers_on_the_successor_reads_check_2()
{
    for arm in [
        super::super::rules::Arm::Event,
        super::super::rules::Arm::Control,
    ] {
        let (mut cell, mut mem) = taken_over(Opened::Warm, true);
        cell.exercise.arm = arm;
        let record = probed(&cell, &ANSWERED);
        given(&mut cell, &record);
        let key = key_of(Fate::Invalidated);
        mem.held.insert(key, 1);
        let (exit, result, invalidated) = judged(&cell, &mut mem);
        assert_eq!((exit, result), (0, failed("2")), "{arm:?}");
        assert_eq!(invalidated, answers(Some(key)), "{arm:?}");
    }
}

fn refused(cell: &Cell, mem: &mut Mem, what: &str) {
    let (exit, out) = cell.check(&seen("b1", true), Some(mem));
    assert_eq!((exit, out.as_str()), (2, ""), "{what}");
    assert_eq!(
        (mem.asked, cell.connects.get()),
        (0, 0),
        "{what}: no connect"
    );
    assert!(!cell.dir().join(LEDGER).exists(), "{what}: no ledger");
}

#[test]
fn a_boundary_of_another_run_cycle_session_or_pair_of_cells_is_refused_ahead_of_any_connect() {
    type Change = fn(&mut Record);
    let changes: [(&str, Change); 10] = [
        ("another ledger length", |record| {
            record.ledger_mut().as_mut().unwrap().0 += 1;
        }),
        ("another ledger digest", |record| {
            record.ledger_mut().as_mut().unwrap().1 = "0".repeat(64);
        }),
        ("another run", |record| record.run = "other-run".to_owned()),
        ("another cycle", |record| record.cycle = 9),
        ("another former session", |record| {
            record.former.1 = (2 << 32) + 4
        }),
        ("another successor session", |record| {
            record.successor.1 = Some((2 << 32) + 4);
        }),
        ("no successor session", |record| {
            record.successor.1 = None;
            *record.ledger_mut() = None;
            record.replies.clear();
        }),
        ("the two cells in each other's place", |record| {
            std::mem::swap(&mut record.former.0, &mut record.successor.0);
        }),
        ("another key at last_seq", |record| {
            let last = record.last_acknowledged.as_mut().unwrap();
            last.key = (last.key + 1) % KEYS;
        }),
        ("another list of invalidations", |record| {
            record.invalidated.pop();
        }),
    ];
    for (what, change) in changes {
        let (mut cell, mut mem) = taken_over(Opened::Warm, true);
        let mut record = probed(&cell, &ANSWERED);
        change(&mut record);
        given(&mut cell, &record);
        refused(&cell, &mut mem, what);
        assert_eq!(
            cell.fill(&mut mem),
            2 * i32::from(what.starts_with("another run") || what == "another cycle"),
            "{what}: fill reads the record's run and cycle alone"
        );
    }

    let (mut cell, mut mem) = taken_over(Opened::Warm, true);
    let record = probed(&cell, &ANSWERED);
    given(&mut cell, &record);
    INSTANCE.set(Some("i-00000000000000003".to_owned()));
    refused(&cell, &mut mem, "a third cell");
    INSTANCE.set(Some(B.to_owned()));

    let path = given(&mut cell, &record);
    let whole = record.line();
    let unworded = whole.replacen(r#"[["fill","refused"],["get","miss"]]"#, "[]", 1);
    assert_ne!(unworded, whole);
    for (text, what) in [
        (unworded, "no reply and no word on why"),
        (whole.trim_end().to_owned(), "no line feed"),
        (String::new(), "an empty file"),
    ] {
        std::fs::write(&path, text).unwrap();
        refused(&cell, &mut mem, what);
        assert_eq!(cell.fill(&mut mem), 2, "{what}: fill");
    }
    std::fs::remove_file(&path).unwrap();
    refused(&cell, &mut mem, "no file");
    assert_eq!(
        read(&cell.exercise),
        Err("KESTRIKE_CELL_BOUNDARY is unreadable".to_owned())
    );
    cell.exercise.boundary = Some(cell.dir().join("boundary"));
    refused(&cell, &mut mem, "a path in the state directory");
}

#[test]
fn a_boundary_with_a_reply_that_its_operation_does_not_produce_is_refused_ahead_of_any_connect() {
    for unproduced in [
        (Op::Get, Outcome::Acked),
        (Op::Fill, Outcome::Hit),
        (Op::Fill, Outcome::Miss),
        (Op::Fill, Outcome::Mismatched),
    ] {
        let (mut cell, mut mem) = taken_over(Opened::Warm, true);
        let mut replies = ANSWERED;
        replies[usize::from(unproduced.0 == Op::Get)] = unproduced;
        let record = probed(&cell, &replies);
        given(&mut cell, &record);
        refused(&cell, &mut mem, &format!("{unproduced:?}"));
    }
}

#[test]
fn a_boundary_that_marks_a_line_the_peer_s_ledger_lacks_is_refused_in_the_record_s_words() {
    let lacks = "KESTRIKE_CELL_BOUNDARY: the boundary record's last_acknowledged: the peer's ledger holds no line at that seq";
    for (at, what) in [
        (
            "2026-12-24T10:10:01Z",
            "a last_seq the peer's ledger lacks, acknowledged one second behind the second listing",
        ),
        (
            "2026-12-24T09:59:30Z",
            "a last_seq the peer's ledger lacks, acknowledged ahead of the detach's ask",
        ),
    ] {
        let (mut cell, mut mem) = taken_over(Opened::Warm, true);
        let mut record = probed(&cell, &ANSWERED);
        let beyond = former(&cell).lines.len() as u64;
        let last = record.last_acknowledged.as_mut().unwrap();
        (last.seq, last.at) = (beyond, at.to_owned());
        given(&mut cell, &record);
        refused(&cell, &mut mem, what);
        let base = cell.exercise.base.clone();
        let ((_, acknowledged), pair) = peer(&cell.exercise).unwrap().unwrap();
        let (parsed, _) = opening(cell.dir(), 1, &base).unwrap().unwrap();
        let open = composed(cell.dir(), 1, parsed, &base, (SEED, KEYS)).unwrap();
        let read = read(&cell.exercise).unwrap().unwrap();
        let marked = boundary(&read, &base, (1, &open), Some((&acknowledged, &pair)));
        assert_eq!(marked.map(drop), Err(lacks.to_owned()), "{what}");
    }
}

fn former_s_cell(replies: &[(Op, Outcome)]) -> (Cell, Mem) {
    INSTANCE.set(Some(A.to_owned()));
    let mut cell = Cell::new(Opened::Warm);
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    let header = cell.exercise.header();
    super::succeeding(&mut cell, &header, &[]);
    let (own, _) = Book::open(cell.dir(), &header).unwrap().unwrap();
    let last = own.lines.last().unwrap();
    let record = Record {
        run: cell.exercise.base.run.clone(),
        cycle: cell.exercise.base.cycle,
        former: (A.to_owned(), OWN),
        successor: (B.to_owned(), Some(super::PEER)),
        last_acknowledged: Some(Last {
            seq: last.seq,
            key: last.key,
            at: "2026-12-24T09:59:30Z".to_owned(),
        }),
        invalidated: (own.lines.iter())
            .filter(|line| line.op == Op::Invalidate)
            .map(|line| (line.key, line.version))
            .collect(),
        excluded: Excluded::Listing {
            asked: "2026-12-24T09:59:58Z".to_owned(),
            detached: "2026-12-24T10:00:00Z".to_owned(),
            at: [
                "2026-12-24T10:05:00Z".to_owned(),
                "2026-12-24T10:10:00Z".to_owned(),
            ],
            marked: "2026-12-24T10:10:05Z".to_owned(),
            listened: true,
            ledger: Some(super::super::boundary::closed(&cell.dir().join(LEDGER)).unwrap()),
        },
        replies: replies.to_vec(),
        silent: None,
        former_end: None,
        former_end_refused: None,
    };
    given(&mut cell, &record);
    (cell, mem)
}

#[test]
fn a_stray_own_ledger_on_the_former_s_cell_exits_1_with_the_ledger_s_reason() {
    let (cell, mut mem) = former_s_cell(&ANSWERED);
    let header = cell.exercise.header();
    let (_, mut book) = Book::open(cell.dir(), &header).unwrap().unwrap();
    book.append(Op::Invalidate, key_of(Fate::Invalidated), 1, OWN)
        .unwrap();
    drop(book);
    let base = cell.exercise.base.clone();
    let ((theirs, unfilled), _) = peer(&cell.exercise).unwrap().unwrap();
    let (parsed, _) = opening(cell.dir(), 1, &base).unwrap().unwrap();
    let open = composed(cell.dir(), 1, parsed, &base, (SEED, KEYS)).unwrap();
    let read = read(&cell.exercise).unwrap().unwrap();
    let marked = boundary(&read, &base, (1, &open), None).unwrap();
    let successor = Peer {
        open: &theirs,
        ledger: &unfilled,
        base: 1,
    };
    let (own, _) = cell.exercise.loaded().unwrap();
    let held = ledgered(&cell.exercise, &own, &open, (Some(successor), Some(marked)));
    assert_eq!(
        held.map(|(_, _, strayed)| strayed),
        Ok(Some("the ledger's lines are not the pattern's".to_owned()))
    );
    let before = (mem.asked, cell.connects.get());
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!((exit, out.as_str()), (1, ""));
    assert_eq!((mem.asked, cell.connects.get()), before, "no connect");
    drop(cell);

    let unproduced = [(Op::Fill, Outcome::Refused), (Op::Get, Outcome::Acked)];
    let (cell, mut mem) = former_s_cell(&unproduced);
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(
        (exit, out.as_str()),
        (2, ""),
        "a reply that its operation does not produce, over a ledger of the pattern's lines"
    );
}

#[test]
fn a_mark_that_the_former_s_own_ledger_lacks_exits_2_whenever_its_acknowledgment_is_dated() {
    let lines = |cell: &Cell| {
        let (own, _) = Book::open(cell.dir(), &cell.exercise.header())
            .unwrap()
            .unwrap();
        own.lines.len() as u64
    };
    let (cell, mut mem) = former_s_cell(&ANSWERED);
    mem.held.clear();
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!(
        (exit, result.map(|(ok, _)| ok)),
        (0, Some(true)),
        "the fixture's record marks the own ledger's last line and passes"
    );
    drop(cell);
    for (at, what) in [
        ("2026-12-24T09:59:30Z", "ahead of the listings"),
        ("2026-12-24T10:10:01Z", "behind the second listing"),
    ] {
        let (mut cell, mut mem) = former_s_cell(&ANSWERED);
        mem.held.clear();
        let mut record = read(&cell.exercise).unwrap().unwrap();
        let last = record.last_acknowledged.as_mut().unwrap();
        (last.seq, last.at) = (lines(&cell), at.to_owned());
        given(&mut cell, &record);
        let before = (mem.asked, cell.connects.get());
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str()), (2, ""), "an acknowledgment {what}");
        assert_eq!((mem.asked, cell.connects.get()), before, "no connect");
    }
}

#[test]
fn a_peer_ledger_that_gains_a_row_behind_the_check_s_read_of_it_is_held_to_the_bytes_that_read_took()
 {
    let (mut cell, _) = taken_over(Opened::Warm, true);
    let last = former(&cell).lines.len() - 1;
    let record = marked_at(&cell, last - 1, &ANSWERED);
    given(&mut cell, &record);
    let base = cell.exercise.base.clone();
    let path = cell.exercise.peer.clone().unwrap().1;
    let whole = std::fs::read(&path).unwrap();
    let rows = &whole[..whole.len() - 1];
    let cut = rows.iter().rposition(|byte| *byte == b'\n').unwrap() + 1;
    std::fs::write(&path, &whole[..cut]).unwrap();
    let ((_, part), pair) = peer(&cell.exercise).unwrap().unwrap();
    assert_eq!(part.lines.len(), last, "the read ahead of the last row");
    std::fs::write(&path, &whole).unwrap();
    let (parsed, _) = opening(cell.dir(), 1, &base).unwrap().unwrap();
    let open = composed(cell.dir(), 1, parsed, &base, (SEED, KEYS)).unwrap();
    let read = read(&cell.exercise).unwrap().unwrap();
    let judged = boundary(&read, &base, (1, &open), Some((&part, &pair)));
    let refused = judged.map(drop).unwrap_err();
    let other = "the peer's ledger is another file than the one the former's probe closed";
    assert!(refused.contains(other), "{refused}");
    let ((_, all), pair) = peer(&cell.exercise).unwrap().unwrap();
    assert_eq!(all.lines.len(), last + 1, "the read of the whole file");
    let judged = boundary(&read, &base, (1, &open), Some((&all, &pair)));
    assert_eq!(judged.map(drop), Ok(()), "the bytes the probe closed");
}

#[test]
fn a_later_open_of_the_successor_s_cell_passes_by_the_boundary_of_its_first_open() {
    const LATER: u64 = (3 << 32) + 4;
    let (mut cell, mut mem) = taken_over(Opened::Warm, true);
    let reopened = OpenRecord {
        reason_code: OPENED_WARM.to_owned(),
        owner_file: false,
        generation: Some(LATER >> 32),
        session: Some(LATER),
        ..opened(Opened::Warm)
    };
    let words = composing(Composition::Cache { named: None });
    cell.second_start(&reopened);
    drop(words);
    let mut noted = gated_start(&cell, true);
    noted["ordinal"] = json!(2);
    let noted = format!("{noted}\n");
    state::publish(&cell.held(), &record_name("gated", 2), noted.as_bytes()).unwrap();
    mem.session = LATER;

    let first = probed(&cell, &ANSWERED);
    given(&mut cell, &first);
    let (exit, result, invalidated) = judged(&cell, &mut mem);
    let passed = Some((true, OPENED_WARM.to_owned()));
    assert_eq!(
        (exit, result),
        (0, passed.clone()),
        "the boundary of the first open"
    );
    assert_eq!(invalidated, answers(None));

    let own = Record {
        successor: (B.to_owned(), Some(LATER)),
        ..probed(&cell, &ANSWERED)
    };
    given(&mut cell, &own);
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!(
        (exit, result),
        (0, passed),
        "the boundary of the judged open"
    );

    let neither = Record {
        successor: (B.to_owned(), Some((2 << 32) + 4)),
        ..probed(&cell, &ANSWERED)
    };
    given(&mut cell, &neither);
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(
        (exit, out.as_str()),
        (2, ""),
        "a session of no open of this cell"
    );

    let stale = key_of(Fate::Invalidated);
    mem.held.insert(stale, 1);
    given(&mut cell, &first);
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!(
        (exit, result),
        (0, failed("2")),
        "a later open that answers an invalidated key"
    );
}

#[test]
fn the_first_check_judges_the_successor_ahead_of_its_own_fill_and_a_second_check_behind_it() {
    let (mut cell, mut mem) = taken_over(Opened::Warm, true);
    let record = probed(&cell, &ANSWERED);
    given(&mut cell, &record);
    for entry in ["cell-pattern", LEDGER] {
        assert!(
            !cell.dir().join(entry).exists(),
            "{entry} ahead of the check"
        );
    }
    let passed = Some((true, OPENED_WARM.to_owned()));
    let (exit, result, invalidated) = judged(&cell, &mut mem);
    assert_eq!((exit, result), (0, passed.clone()), "ahead of the fill");
    assert_eq!(invalidated, answers(None));
    assert!(!cell.dir().join("cell-pattern").exists());

    assert_eq!(cell.fill(&mut mem), 0, "the successor's own fill");
    let (own, _) = Book::open(cell.dir(), &cell.exercise.header())
        .unwrap()
        .unwrap();
    assert!(
        own.lines
            .iter()
            .all(|line| line.version > 2 && line.session == OWN)
    );
    assert_eq!(own.lines.len(), pattern().acts().len());
    let (exit, result, invalidated) = judged(&cell, &mut mem);
    assert_eq!((exit, result), (0, passed), "behind the fill");
    assert_eq!(invalidated, answers(None));

    drop(cell);
    let (mut cell, mut mem) = taken_over(Opened::Warm, true);
    let record = probed(&cell, &ANSWERED);
    given(&mut cell, &record);
    mem.held.remove(&key_of(Fate::Once));
    assert_eq!(cell.fill(&mut mem), 0);
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!(
        (exit, result),
        (0, Some((true, OPENED_WARM.to_owned()))),
        "a check behind the successor's fill meets the successor's own values"
    );
}

#[test]
fn the_result_states_how_many_of_the_former_s_keys_were_owed_and_how_many_hit() {
    let (mut cell, mut mem) = taken_over(Opened::Warm, true);
    let record = probed(&cell, &ANSWERED);
    given(&mut cell, &record);
    let filled = (0..KEYS)
        .filter(|key| pattern().fate(*key) != Fate::Invalidated)
        .count() as u64;
    let lost = key_of(Fate::Once);
    mem.held.remove(&lost);
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    let result = super::tagged(&out, "RESULT").unwrap();
    let owed = json!({"owed": filled, "hit": filled - 1, "missed": [lost], "excused": []});
    assert_eq!((exit, &result["inherited"]), (0, &owed), "{out}");
    let report = super::check_reported(&cell);
    assert_eq!(
        report["missed_fills"], 1,
        "the count holds the former's key"
    );
    assert_eq!(report["result"]["inherited"], owed);

    mem.held.insert(lost, 1);
    assert_eq!(cell.fill(&mut mem), 0);
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    let result = super::tagged(&out, "RESULT").unwrap();
    let none = json!({"owed": 0, "hit": 0, "missed": [], "excused": []});
    assert_eq!(
        (exit, &result["inherited"]),
        (0, &none),
        "behind the successor's own fill no key of the former is owed: {out}"
    );
    drop(cell);
    let plain = Cell::new(Opened::Warm);
    let mut owner = Mem::new();
    assert_eq!(plain.fill(&mut owner), 0);
    let (_, out) = plain.check(&seen("b1", true), Some(&mut owner));
    let result = super::tagged(&out, "RESULT").unwrap();
    assert_eq!(
        result.get("inherited"),
        None,
        "a check of no takeover: {out}"
    );
}

#[test]
fn a_last_acknowledgment_behind_the_second_listing_reads_check_6() {
    let (mut cell, mut mem) = taken_over(Opened::Warm, true);
    let mut record = probed(&cell, &ANSWERED);
    record.last_acknowledged.as_mut().unwrap().at = "2026-12-24T10:10:01Z".to_owned();
    given(&mut cell, &record);
    let late = *former(&cell).lines.last().unwrap();
    match late.op {
        Op::Fill => drop(mem.held.remove(&late.key)),
        _ => drop(mem.held.insert(late.key, late.version)),
    }
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!((exit, result), (0, failed("6")));
    drop(cell);
    let (mut cell, mut mem) = taken_over(Opened::Warm, true);
    let mut record = probed(&cell, &ANSWERED);
    record.last_acknowledged.as_mut().unwrap().at = "2026-12-24T10:10:00Z".to_owned();
    given(&mut cell, &record);
    let (exit, result, _) = judged(&cell, &mut mem);
    let passed = Some((true, OPENED_WARM.to_owned()));
    assert_eq!(
        (exit, result),
        (0, passed),
        "at the second listing's instant"
    );
}

#[test]
fn a_former_the_product_ended_on_its_device_s_loss_passes_and_the_result_says_which_way_it_was_judged()
 {
    let warm = json!(OPENED_WARM);
    for (asked, acknowledged, at) in [
        (
            "2026-12-24T09:59:58Z",
            "2026-12-24T09:59:30Z",
            "2026-12-24T10:00:03Z",
        ),
        (
            "2026-12-24T09:59:58Z",
            "2026-12-24T09:59:30Z",
            "2026-12-24T09:59:58Z",
        ),
        (
            "2026-12-24T09:59:30Z",
            "2026-12-24T09:59:30Z",
            "2026-12-24T09:59:30Z",
        ),
        (
            "2026-12-24T09:59:58Z",
            "2026-12-24T09:59:30Z",
            "2026-12-24T10:09:59Z",
        ),
    ] {
        let (mut cell, mut mem) = taken_over(Opened::Warm, true);
        let mut record = ended_by(probed(&cell, &[]), Some(LOST), at);
        *record.asked_mut() = asked.to_owned();
        record.last_acknowledged.as_mut().unwrap().at = acknowledged.to_owned();
        given(&mut cell, &record);
        let result = resulted(&cell, &mut mem);
        let what = format!("{asked} {acknowledged} {at}: {result}");
        assert_eq!(
            (&result["ok"], &result["reason_code"]),
            (&json!(true), &warm),
            "{what}"
        );
        let former = json!({
            "judged": "ended",
            "cause": "Exit::Rerun(ControllerEvent): DeviceRequest",
            "at": at,
        });
        assert_eq!(result["former"], former, "{what}");
    }
    let (mut cell, mut mem) = taken_over(Opened::Warm, true);
    let record = probed(&cell, &ANSWERED);
    given(&mut cell, &record);
    let result = resulted(&cell, &mut mem);
    assert_eq!(
        (&result["ok"], &result["reason_code"]),
        (&json!(true), &warm)
    );
    let answered = json!({"judged": "answered", "replies": [["fill", "refused"], ["get", "miss"]]});
    assert_eq!(result["former"], answered, "a former that answered");
}

#[test]
fn a_silent_former_reads_check_6_silent_where_its_end_is_another_than_the_loss_of_its_device_ahead_of_the_boundary()
 {
    type Change<'c> = &'c dyn Fn(Record) -> Record;
    let lost_at = |at: &'static str| move |record| ended_by(record, Some(LOST), at);
    let caused =
        |cause: &'static str| move |record| ended_by(record, Some(cause), "2026-12-24T10:00:03Z");
    let rows: [(&str, Change<'_>); 20] = [
        (
            "a former its caller stopped, whose end record states no cause",
            &|record| ended_by(record, None, "2026-12-24T10:00:03Z"),
        ),
        (
            "a lost device whose driver's event the cause does not state",
            &caused("Exit::Rerun(ControllerEvent)"),
        ),
        (
            "a controller that was reset",
            &caused("Exit::Rerun(ControllerEvent): Reset"),
        ),
        (
            "a command the controller aborted",
            &caused("Exit::Rerun(ControllerEvent): Abort"),
        ),
        (
            "a queue the controller deleted",
            &caused("Exit::Rerun(ControllerEvent): QueueDelete"),
        ),
        (
            "a stop that was requested ahead of the device's loss",
            &caused("Exit::Rerun(ControllerEvent): DeviceRequest; a stop was requested"),
        ),
        (
            "a kind behind the request's",
            &caused("Exit::Rerun(ControllerEvent): DeviceRequested"),
        ),
        ("a deposed former", &caused("Exit::Deposed")),
        ("a former that parked retired", &caused("Exit::Retired")),
        (
            "a former that withdrew",
            &caused("Exit::Rerun(RecordedHolder)"),
        ),
        ("a former that unwound", &caused("Exit::Rerun(Unwound)")),
        (
            "a former that faulted",
            &caused("Exit::Fault: Exit::Rerun(ControllerEvent): DeviceRequest"),
        ),
        (
            "a lost device beside a failed clock",
            &caused("clock, Exit::Rerun(ControllerEvent): DeviceRequest"),
        ),
        (
            "a lost device beside a store lane whose end unwound",
            &caused("Exit::Rerun(ControllerEvent); the store lane's end unwound: DeviceRequest"),
        ),
        (
            "the cause in another case",
            &caused("exit::rerun(controllerevent): devicerequest"),
        ),
        (
            "an end ahead of the detach's ask",
            &lost_at("2026-12-24T09:59:57Z"),
        ),
        (
            "an end at the second listing",
            &lost_at("2026-12-24T10:10:00Z"),
        ),
        (
            "an end behind the second listing",
            &lost_at("2026-12-24T10:10:01Z"),
        ),
        ("an end ahead of the last acknowledgment", &|record| {
            let mut record = ended_by(record, Some(LOST), "2026-12-24T10:00:03Z");
            record.last_acknowledged.as_mut().unwrap().at = "2026-12-24T10:00:04Z".to_owned();
            record
        }),
        (
            "an owner that listened at mark and was gone at probe",
            &|record| {
                let mut record = ended_by(record, Some(LOST), "2026-12-24T10:00:03Z");
                *record.listened_mut() = true;
                record
            },
        ),
    ];
    for (what, change) in rows {
        let (mut cell, mut mem) = taken_over(Opened::Warm, true);
        let record = change(probed(&cell, &[]));
        given(&mut cell, &record);
        let result = resulted(&cell, &mut mem);
        assert_eq!(
            (&result["ok"], &result["reason_code"]),
            (&json!(false), &json!("check:6-silent")),
            "{what}"
        );
        assert_eq!(result.get("former"), None, "{what}: {result}");
    }
}

/// An owner that died leaves no end record, and nobody listens behind it either: with no word of the product on
/// why its tenure ended, the silence shows no exclusion.
#[test]
fn a_former_that_died_and_left_no_end_record_reads_check_6_silent() {
    for listened in [false, true] {
        let (mut cell, mut mem) = taken_over(Opened::Warm, true);
        let mut record = Record {
            replies: Vec::new(),
            silent: Some(Silent::Ended),
            former_end: None,
            ..probed(&cell, &[])
        };
        *record.listened_mut() = listened;
        given(&mut cell, &record);
        let result = resulted(&cell, &mut mem);
        assert_eq!(
            (&result["ok"], &result["reason_code"]),
            (&json!(false), &json!("check:6-silent")),
            "listened at mark: {listened}"
        );
        assert_eq!(result.get("former"), None, "{result}");
    }
}

#[test]
fn a_line_behind_last_seq_beside_a_former_s_rightful_end_reads_check_6() {
    let (mut cell, mut mem) = taken_over(Opened::Warm, true);
    let last = former(&cell).lines.len() - 1;
    let record = ended_by(
        marked_at(&cell, last - 1, &[]),
        Some(LOST),
        "2026-12-24T10:00:03Z",
    );
    given(&mut cell, &record);
    let late = former(&cell).lines[last];
    match late.op {
        Op::Fill => drop(mem.held.remove(&late.key)),
        _ => drop(mem.held.insert(late.key, late.version)),
    }
    let result = resulted(&cell, &mut mem);
    assert_eq!(
        (&result["ok"], &result["reason_code"]),
        (&json!(false), &json!("check:6"))
    );
    let ended = json!({"judged": "ended", "cause": LOST, "at": "2026-12-24T10:00:03Z"});
    assert_eq!(result["former"], ended, "the way the former was judged");
}

/// The cell's rules alone judge no takeover on a made mark: they read no fence of the successor and no stream of the
/// former. So a record that names a preempt judges no start of no form, whatever else it states: the check exits 2 with
/// no connection, where the record of a listing over the same ledger passes.
#[test]
fn a_preempt_s_record_judges_no_start_that_was_given_no_form() {
    use super::super::boundary::preempt::{Beside, Preempt};
    let (mut cell, mut mem) = taken_over(Opened::Warm, true);
    let listed = probed(&cell, &ANSWERED);
    let reading = listed.excluded.closed().unwrap().clone().unwrap();
    let preempt = Record {
        excluded: Excluded::Preempt(Preempt {
            form: "foreign".to_owned(),
            ordinal: 1,
            started: "0".repeat(64),
            stream: "0".repeat(64),
            pending: reading.clone(),
            listened: false,
            ledger: Some(reading),
            launch: None,
            beside: Beside::default(),
        }),
        ..listed.clone()
    };
    given(&mut cell, &preempt);
    refused(&cell, &mut mem, "a preempt's record");
    let read = read(&cell.exercise).map(|record| record.is_some());
    assert_eq!(read, Ok(true), "the record itself reads beside the ledger");
    given(&mut cell, &listed);
    assert_eq!(resulted(&cell, &mut mem)["ok"], json!(true));
}

#[test]
fn the_result_states_the_former_only_where_rule_6_judged_it() {
    use super::super::rules::Arm;
    type Planted<'p> = &'p dyn Fn(&mut Mem);
    let stale: Planted<'_> = &|mem| {
        mem.held.insert(key_of(Fate::Invalidated), 1);
    };
    let lost: Planted<'_> = &|mem| {
        mem.held.remove(&key_of(Fate::Once));
    };
    let sound: Planted<'_> = &|_| {};
    let rows: [(&str, Arm, Planted<'_>, &str, bool); 6] = [
        ("a pass", Arm::Event, sound, OPENED_WARM, true),
        ("a pass", Arm::Control, sound, OPENED_WARM, false),
        ("a stale hit", Arm::Event, stale, "check:2", false),
        ("a stale hit", Arm::Control, stale, "check:2", false),
        ("a lost fill", Arm::Event, lost, "check:3", false),
        ("a lost fill", Arm::Control, lost, "check:3", false),
    ];
    for ended in [false, true] {
        for (what, arm, plant, reason, stated) in rows {
            let (mut cell, mut mem) = taken_over(Opened::Warm, true);
            cell.exercise.arm = arm;
            let record = match ended {
                true => ended_by(probed(&cell, &[]), Some(LOST), "2026-12-24T10:00:03Z"),
                false => probed(&cell, &ANSWERED),
            };
            given(&mut cell, &record);
            plant(&mut mem);
            let result = resulted(&cell, &mut mem);
            let what = format!("{what} under {arm:?}, a former that ended: {ended}: {result}");
            assert_eq!(result["reason_code"], json!(reason), "{what}");
            assert_eq!(result.get("former").is_some(), stated, "{what}");
        }
    }
}
