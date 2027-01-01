//! `check` judges a cycle whose first tenure was held ahead of its open. Behind a warm or cold open with no
//! pattern record it takes its caller's witness that no `fill` could run ahead of that open, reads the ledger
//! for a row with no write, and judges the cycle by the pattern with no act; every other cycle that reaches
//! this arm, one with no pattern record whose takeover boundary inherits no former owner's ledger, keeps the
//! refusal.

use std::path::Path;

use serde_json::Value;

use super::super::commands::{Seam, checked};
use super::super::exercise::{Exercise, composing, record_name};
use super::super::ledger::{Book, LEDGER};
use super::super::ops::Op;
use super::super::owner::{OpenRecord, Opened};
use super::super::pattern::Pattern;
use super::super::rules::{Composition, Event, OPENED_COLD, OPENED_WARM, Opening};
use super::super::rules_tests::KEYS;
use super::super::said::{Deferred, waiting};
use super::super::state;
use super::{Cell, Mem, OWN, gated_cell, gated_start, opened, seen, tagged, tree};

const REFUSAL: &str = "the owner of start 2 opened and no pattern record stands";

/// A cycle of the cache's own owner as a hold ahead of its first open leaves it to the check: the start 1
/// entered its tenure and left no open record, and the start 2 opened, `open` by its open record and with a
/// named checkpoint or none by its gated start's record. No pattern record and no ledger stand, and the owner
/// holds no entry.
fn unfilled(open: Opened, named: bool) -> (Cell, Mem) {
    let (cell, mem) = gated_cell(open);
    let cell = cell.unannounced();
    let code = match open {
        Opened::Warm => OPENED_WARM,
        Opened::Cold | Opened::Refused => OPENED_COLD,
    };
    let record = OpenRecord {
        reason_code: code.to_owned(),
        owner_file: false,
        ..opened(open)
    };
    let _words = composing(Composition::Cache { named: None });
    cell.second_start(&record);
    let mut gated = gated_start(&cell, named);
    gated["ordinal"] = 2.into();
    let line = format!("{gated}\n");
    state::publish(&cell.held(), &record_name("gated", 2), line.as_bytes()).unwrap();
    (cell, mem)
}

/// What one check of `cell` gave: its exit, the verdict of the `RESULT` it printed, the first line it told,
/// and the count of the asks of its caller's witness.
struct Judged {
    exit: i32,
    result: Option<(bool, String)>,
    told: Option<String>,
    asked: u32,
    out: String,
}

/// `judged` runs `check` over `cell` with a witness that reads `held`, or with the seam of a caller that hands
/// none. The witness holds its ask to the exercise and the start the check judges.
fn judged(cell: &Cell, mem: &mut Mem, held: Option<bool>) -> Judged {
    let asked = std::cell::Cell::new(0);
    let witness = |exercise: &Exercise, last: u64| {
        assert_eq!((exercise, last), (&cell.exercise, 2), "the witness's ask");
        asked.set(asked.get() + 1);
        held == Some(true)
    };
    let seam = match held {
        Some(_) => Seam::unfilled(&witness),
        None => Seam::from(None),
    };
    let probed = |_: &Path| -> Result<bool, String> {
        panic!("check probed the socket behind a warm or cold open")
    };
    let owner = Some(mem);
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        cell.connects.set(cell.connects.get() + 1);
        owner.ok_or_else(|| "no owner answers".to_owned())
    };
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let queued = Deferred::begin();
    let seen = seen("b1", true);
    let seams = (probed, connect);
    let exit = checked(&cell.exercise, &seen, seams, &mut clock, &mut out, seam);
    let told = waiting().first().and_then(|told| {
        let line = told.lines().next()?.strip_prefix("cell: ")?;
        Some(line.to_owned())
    });
    drop(queued);
    let out = String::from_utf8(out).unwrap();
    let result = tagged(&out, "RESULT").map(|result| {
        let reason = result["reason_code"].as_str().unwrap().to_owned();
        (result["ok"].as_bool().unwrap(), reason)
    });
    Judged {
        exit,
        result,
        told,
        asked: asked.get(),
        out,
    }
}

fn passed(code: &str) -> Option<(bool, String)> {
    Some((true, code.to_owned()))
}

fn failed(rule: &str) -> Option<(bool, String)> {
    Some((false, format!("check:{rule}")))
}

/// On its caller's witness of a first tenure held ahead of its open, over no ledger, a `check` that completes
/// its admission, its judgment and its publication exits 0 and prints
/// one `RESULT`. It reads each key once, sends no fill, writes no pattern record, creates the ledger with no
/// row and publishes the report of the judged start with the result it prints. Rule 3 judges the open as it
/// stands: a cold open passes where the start's record names no checkpoint and reads `check:3` where it names
/// one, and a warm open passes. A second check of the cycle finds the ledger with no row and judges the same.
#[test]
fn check_judges_a_cycle_that_no_fill_could_run_in_by_its_open_and_sends_no_fill() {
    let rows = [
        (Opened::Cold, false, passed("opened cold")),
        (Opened::Cold, true, failed("3")),
        (Opened::Warm, true, passed("opened warm")),
    ];
    for (open, named, verdict) in rows {
        let row = format!("{open:?}, named {named}");
        let (cell, mut mem) = unfilled(open, named);
        assert!(!cell.dir().join(LEDGER).exists(), "{row}: no ledger");
        for check in ["the first check", "a second check"] {
            let requests = mem.asked;
            let once = judged(&cell, &mut mem, Some(true));
            assert_eq!(once.exit, 0, "{row}: {check}: {:?}", once.told);
            assert_eq!(once.result, verdict, "{row}: {check}");
            assert_eq!(once.asked, 1, "{row}: {check}: the witness's asks");
            let results = once.out.matches("\nRESULT ").count();
            assert_eq!(results, 1, "{row}: {check}: {}", once.out);
            let reads = mem.asked - requests;
            assert_eq!(reads, KEYS as usize, "{row}: {check}: one read a key");
            assert!(
                mem.held.is_empty(),
                "{row}: {check}: no fill reached the owner"
            );
            let rows = Book::open(cell.dir(), &cell.exercise.header()).unwrap();
            let rows = rows.map(|(ledger, _)| ledger.lines.len());
            assert_eq!(
                rows,
                Some(0),
                "{row}: {check}: the ledger stands with no row"
            );
            let pattern = state::read(cell.dir(), "cell-pattern").unwrap();
            assert_eq!(pattern, None, "{row}: {check}: no pattern record");
            let report = state::read(cell.dir(), &record_name("check", 2)).unwrap();
            let report: Value = serde_json::from_str(report.unwrap().trim_end()).unwrap();
            let printed = tagged(&once.out, "RESULT").unwrap();
            assert_eq!(report["result"], printed, "{row}: {check}");
            let stated = (&report["ordinal"], &report["missed_fills"]);
            assert_eq!(stated, (&2.into(), &0.into()), "{row}: {check}");
        }
    }
}

/// The cycle is judged by the pattern with no act, so rule 1 credits none: a hit of any key reads `check:1`.
/// The pattern's first act fills key 0 at version 1. In a cycle whose pattern record stands, over a ledger
/// with no row, rule 1 credits a hit of that act as one whose row a cut `fill` lost, and the check passes;
/// in the cycle that sent no act the same hit fails. A hit of another key's first fill fails in both.
#[test]
fn a_hit_in_a_cycle_that_sent_no_act_reads_check_1_also_at_the_pattern_s_first_act() {
    let rows = [
        (0, passed("opened cold"), failed("1")),
        (5, failed("1"), failed("1")),
    ];
    // One cell stands at a time: a cell holds the spawn guard of its process.
    let hit = |key: u64, patterned: bool| {
        let (cell, mut mem) = unfilled(Opened::Cold, false);
        if patterned {
            cell.pattern_published();
        }
        mem.held.insert(key, 1);
        let judged = judged(&cell, &mut mem, (!patterned).then_some(true));
        (judged.exit, judged.result)
    };
    for (key, filled, unsent) in rows {
        assert_eq!(hit(key, false), (0, unsent), "key {key}");
        let row = format!("key {key}, behind a pattern record");
        assert_eq!(hit(key, true), (0, filled), "{row}");
    }
}

/// In a cycle that reaches this arm, one whose takeover boundary inherits no former owner's ledger, `check`
/// keeps its refusal of a warm or cold open with no pattern record wherever the three readings of its
/// arm do not hold: with no witness, with a witness that reads false, under each event, whose rule the
/// witness is not asked for, and over a ledger that holds a row. Each exits 2 with the refusal's words and no
/// `RESULT`, sends no request, and leaves the state directory as it stood.
#[test]
fn check_keeps_its_refusal_of_an_open_with_no_pattern_record_without_a_hold_s_witness_and_an_empty_ledger()
 {
    let refused = |cell: &Cell, mem: &mut Mem, held: Option<bool>, asks: u32, row: &str| {
        let before = (tree(cell.dir()), mem.asked, cell.connects.get());
        let kept = judged(cell, mem, held);
        assert_eq!((kept.exit, kept.result), (2, None), "{row}");
        assert_eq!(kept.told.as_deref(), Some(REFUSAL), "{row}");
        assert_eq!((kept.out.as_str(), kept.asked), ("", asks), "{row}");
        let after = (tree(cell.dir()), mem.asked, cell.connects.get());
        assert_eq!(after, before, "{row}");
    };
    let (mut cell, mut mem) = unfilled(Opened::Cold, false);
    refused(&cell, &mut mem, None, 0, "no witness");
    refused(
        &cell,
        &mut mem,
        Some(false),
        1,
        "a witness that reads false",
    );
    for event in [Event::Replace, Event::Return, Event::Cut] {
        cell.exercise.event = event;
        refused(&cell, &mut mem, Some(true), 0, &format!("{event:?}"));
    }
    cell.exercise.event = Event::Plain;
    let mut book = Book::create(cell.dir(), &cell.exercise.header()).unwrap();
    book.append(Op::Fill, 0, 1, OWN).unwrap();
    drop(book);
    refused(&cell, &mut mem, Some(true), 1, "a ledger that holds a row");
}

/// Ahead of its judgment `check` reads the ledger of such a cycle for a row and writes nothing. A ledger whose
/// header stands whole with an unterminated row behind it, and one with a whole row that is no UTF-8 text, are
/// each refused with status 2 in words of their own, with no `RESULT` and no request, and the ledger holds the
/// same bytes behind the check: an open of the ledger for writing would cut the unterminated row and leave a
/// ledger with no row. A whole ledger with no row passes as the cycle with no ledger does.
#[test]
fn check_reads_the_ledger_of_a_held_cycle_with_no_write_and_refuses_a_torn_or_unread_one() {
    let rows: [(&str, &[u8], &str); 2] = [
        (
            "an unterminated row behind the header",
            b"{\"op\":\"fill\",\"key\":0",
            "the ledger ends in an unterminated row, and no pattern record stands",
        ),
        (
            "a whole row that is no UTF-8 text",
            b"\xff\xfe\n",
            "the ledger's lines are no UTF-8 text",
        ),
    ];
    let text =
        |ledger: &Path| String::from_utf8_lossy(&std::fs::read(ledger).unwrap()).into_owned();
    for (row, tail, words) in rows {
        let (cell, mut mem) = unfilled(Opened::Cold, false);
        drop(Book::create(cell.dir(), &cell.exercise.header()).unwrap());
        let ledger = cell.dir().join(LEDGER);
        let whole = std::fs::read(&ledger).unwrap();
        assert_eq!(whole.last(), Some(&b'\n'), "{row}: the header's line");
        std::fs::write(&ledger, [&whole[..], tail].concat()).unwrap();
        let before = (text(&ledger), tree(cell.dir()), mem.asked);
        let kept = judged(&cell, &mut mem, Some(true));
        let after = (text(&ledger), tree(cell.dir()), mem.asked);
        assert_eq!(after, before, "{row}: the ledger behind the check");
        assert_eq!((kept.exit, kept.result), (2, None), "{row}");
        assert_eq!(kept.told.as_deref(), Some(words), "{row}");
        assert_eq!((kept.out.as_str(), kept.asked), ("", 1), "{row}");
    }
    let (cell, mut mem) = unfilled(Opened::Cold, false);
    drop(Book::create(cell.dir(), &cell.exercise.header()).unwrap());
    let ledger = cell.dir().join(LEDGER);
    let whole = text(&ledger);
    let over = judged(&cell, &mut mem, Some(true));
    let verdict = (over.exit, over.result);
    assert_eq!(
        verdict,
        (0, passed("opened cold")),
        "a whole ledger with no row"
    );
    assert_eq!(text(&ledger), whole, "a whole ledger with no row");
}
