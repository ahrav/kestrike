//! `check` judges a cycle whose first tenure was held ahead of its open. Behind a warm or cold open with no
//! pattern record it takes its caller's witness that no `fill` could run ahead of that open, reads the end
//! record of the judged start and then the ledger, once, under its lock and with no write, and judges the
//! cycle by the pattern with no act; every other cycle that reaches this arm, one with no pattern record
//! whose takeover boundary inherits no former owner's ledger, keeps the refusal.

use std::cell::RefCell;
use std::io::Write;
use std::path::Path;
use std::rc::Rc;

use serde_json::Value;

use super::super::channel::{Call, Reply};
use super::super::commands::{LIFECYCLE, Seam, UNLEDGERED, checked, patterned};
use super::super::exercise::{Ended, Exercise, composing, end_record, record_name};
use super::super::ledger::{Book, LEDGER};
use super::super::ops::{Op, Request};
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
/// the count of the asks of its caller's witness, its lines, and each request it sent its owner, by the
/// operation and the key.
struct Judged {
    exit: i32,
    result: Option<(bool, String)>,
    told: Option<String>,
    asked: u32,
    out: String,
    sent: Vec<(Op, u64)>,
}

/// The owner of one check, which keeps each request it is sent by its operation and its key.
struct Logged<'m> {
    owner: &'m mut Mem,
    sent: &'m RefCell<Vec<(Op, u64)>>,
}

impl Call for Logged<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.sent.borrow_mut().push((request.op, request.key));
        let mut owner = &mut *self.owner;
        owner.call(request)
    }
}

/// One read of each configured key, in the keys' order, and no other request.
fn each_key_once() -> Vec<(Op, u64)> {
    (0..KEYS).map(|key| (Op::Get, key)).collect()
}

/// `judged` runs `check` over `cell` with a witness that reads `held`, or with the seam of a caller that hands
/// none. The witness holds its ask to the exercise and the start the check judges.
fn judged(cell: &Cell, mem: &mut Mem, held: Option<bool>) -> Judged {
    judged_behind(cell, mem, held, &|| {})
}

/// `judged_behind` is [`judged`] with `between` run at the witness's ask: what another command did in the
/// state directory behind the check's read of no pattern record and ahead of its read of the ledger.
fn judged_behind(cell: &Cell, mem: &mut Mem, held: Option<bool>, between: &dyn Fn()) -> Judged {
    let asked = std::cell::Cell::new(0);
    let witness = |exercise: &Exercise, last: u64| {
        assert_eq!((exercise, last), (&cell.exercise, 2), "the witness's ask");
        asked.set(asked.get() + 1);
        between();
        held == Some(true)
    };
    let seam = match held {
        Some(_) => Seam::unfilled(&witness),
        None => Seam::from(None),
    };
    let probed = |_: &Path| -> Result<bool, String> {
        panic!("check probed the socket behind a warm or cold open")
    };
    let sent = RefCell::new(Vec::new());
    let owner = Some(Logged {
        owner: mem,
        sent: &sent,
    });
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<Logged<'_>, String> {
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
        sent: sent.into_inner(),
    }
}

fn passed(code: &str) -> Option<(bool, String)> {
    Some((true, code.to_owned()))
}

fn failed(rule: &str) -> Option<(bool, String)> {
    Some((false, format!("check:{rule}")))
}

/// A time of change, as its span past the epoch, that no write of a case gives a file: a check that leaves
/// the ledger at it wrote nothing there, bytes equal to the standing ones included.
const DATED: std::time::Duration = std::time::Duration::from_secs(1_798_106_403);

/// `dated` gives the file at `ledger` the time of change [`DATED`].
fn dated(ledger: &Path) {
    let file = std::fs::OpenOptions::new().write(true).open(ledger);
    let at = std::time::UNIX_EPOCH + DATED;
    file.unwrap().set_modified(at).unwrap();
}

/// The time of change of the file at `ledger`, as its span past the epoch.
fn changed(ledger: &Path) -> std::time::Duration {
    let changed = std::fs::metadata(ledger).unwrap().modified().unwrap();
    changed.duration_since(std::time::UNIX_EPOCH).unwrap()
}

/// On its caller's witness of a first tenure held ahead of its open, over no ledger, a `check` that completes
/// its admission, its judgment and its publication exits 0 and prints
/// one `RESULT`. It sends one read of each configured key and no other request, so no fill, writes no pattern
/// record, creates the ledger with no row and publishes the report of the judged start with the result it
/// prints. Rule 3 judges the open as it
/// stands: a cold open passes where the start's record names no checkpoint and reads `check:3` where it names
/// one, and a warm open passes. A second check of the cycle finds the ledger with no row and judges the same.
/// It writes nothing to the ledger: the file holds its header's line alone, read by the read that mends
/// nothing, and keeps the time of change the case gave it behind the first check.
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
        let ledger = cell.dir().join(LEDGER);
        assert!(!ledger.exists(), "{row}: no ledger");
        let header = serde_json::to_string(&cell.exercise.header()).unwrap() + "\n";
        for check in ["the first check", "a second check"] {
            let once = judged(&cell, &mut mem, Some(true));
            assert_eq!(once.exit, 0, "{row}: {check}: {:?}", once.told);
            assert_eq!(once.result, verdict, "{row}: {check}");
            assert_eq!(once.asked, 1, "{row}: {check}: the witness's asks");
            let results = once.out.matches("\nRESULT ").count();
            assert_eq!(results, 1, "{row}: {check}: {}", once.out);
            let reads = each_key_once();
            assert_eq!(once.sent, reads, "{row}: {check}: one read of each key");
            assert!(
                mem.held.is_empty(),
                "{row}: {check}: no fill reached the owner"
            );
            let rows = Book::whole(cell.dir(), &cell.exercise.header()).unwrap();
            let rows = rows.map(|(ledger, _)| ledger.lines.len());
            assert_eq!(
                rows,
                Some(0),
                "{row}: {check}: the ledger stands with no row"
            );
            let stands = String::from_utf8(std::fs::read(&ledger).unwrap()).unwrap();
            assert_eq!(stands, header, "{row}: {check}: the ledger's bytes");
            match check {
                "the first check" => dated(&ledger),
                _ => assert_eq!(changed(&ledger), DATED, "{row}: {check}: no write to it"),
            }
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
/// ledger with no row. A whole ledger with no row passes as the cycle with no ledger does, and the check
/// writes nothing to it: its bytes and the time of change the case gave it stand.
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
    dated(&ledger);
    let whole = text(&ledger);
    let over = judged(&cell, &mut mem, Some(true));
    let verdict = (over.exit, over.result);
    assert_eq!(
        verdict,
        (0, passed("opened cold")),
        "a whole ledger with no row"
    );
    let stands = (text(&ledger), changed(&ledger));
    assert_eq!(stands, (whole, DATED), "a whole ledger with no row");
}

/// The end record of the judged start comes ahead of the ledger for such a cycle. Behind
/// the witness, a `check` whose owner has ended exits 1 in the end record's words, whatever the ledger
/// holds: beside no ledger, and beside one that ends in an unterminated row and one that holds a row,
/// each of which ends the check with 2 behind a live owner. The check prints no `RESULT`, sends no request
/// and leaves the state directory as it stood.
#[test]
fn an_ended_owner_ends_the_check_of_a_held_cycle_ahead_of_its_read_of_the_ledger() {
    type Laid = fn(&Cell);
    let rows: [(&str, Laid); 3] = [
        ("no ledger", |_| {}),
        ("a ledger that ends in an unterminated row", |cell| {
            drop(Book::create(cell.dir(), &cell.exercise.header()).unwrap());
            let ledger = std::fs::OpenOptions::new()
                .append(true)
                .open(cell.dir().join(LEDGER));
            ledger
                .unwrap()
                .write_all(b"{\"seq\":0,\"op\":\"fill\"")
                .unwrap();
        }),
        ("a ledger that holds a row", |cell| {
            let mut book = Book::create(cell.dir(), &cell.exercise.header()).unwrap();
            book.append(Op::Fill, 0, 1, OWN).unwrap();
        }),
    ];
    for (row, laid) in rows {
        let (cell, mut mem) = unfilled(Opened::Cold, false);
        laid(&cell);
        let end = end_record(&cell.exercise.base, 2, Ended::Failed);
        state::publish(&cell.held(), &record_name("end", 2), end.as_bytes()).unwrap();
        let before = tree(cell.dir());
        let over = judged(&cell, &mut mem, Some(true));
        assert_eq!((over.exit, over.result), (1, None), "{row}");
        let ended = "the owner of start 2 has ended with status 1";
        assert_eq!(over.told.as_deref(), Some(ended), "{row}");
        assert_eq!((over.out.as_str(), over.asked), ("", 1), "{row}");
        assert!(over.sent.is_empty(), "{row}: no request: {:?}", over.sent);
        assert_eq!(tree(cell.dir()), before, "{row}: the state directory");
    }
}

/// A `fill` publishes its pattern record under the ledger's lock, ahead of its first act. One that comes
/// between the check's read of no pattern record and its read of the ledger, makes the ledger, publishes its
/// record and ends ahead of its first row leaves a ledger with no row beside a pattern record. The check
/// confirms under the ledger's lock that no pattern record stands, so it ends with 2 and does not judge that
/// cycle by the pattern with no act: it prints no `RESULT`, sends no request, publishes no report and leaves
/// the ledger, by its bytes and its time of change, and the pattern record as the fill left them.
#[test]
fn a_pattern_record_published_behind_the_check_s_read_of_none_ends_the_check_with_no_verdict() {
    let (cell, mut mem) = unfilled(Opened::Cold, false);
    let ledger = cell.dir().join(LEDGER);
    let filled = || {
        drop(Book::create(cell.dir(), &cell.exercise.header()).unwrap());
        dated(&ledger);
        cell.pattern_published();
    };
    let over = judged_behind(&cell, &mut mem, Some(true), &filled);
    assert_eq!((over.exit, over.result), (2, None), "{}", over.out);
    let words = "the pattern record was published behind check's read of its absence";
    assert_eq!(over.told.as_deref(), Some(words));
    assert_eq!((over.out.as_str(), over.asked), ("", 1));
    assert!(over.sent.is_empty(), "no request: {:?}", over.sent);
    let header = serde_json::to_string(&cell.exercise.header()).unwrap() + "\n";
    let stands = String::from_utf8(std::fs::read(&ledger).unwrap()).unwrap();
    let left = (stands, changed(&ledger));
    assert_eq!(left, (header, DATED), "the ledger as the fill left it");
    let report = state::read(cell.dir(), &record_name("check", 2)).unwrap();
    assert_eq!(report, None, "no report of the check");
    let pattern = state::read(cell.dir(), "cell-pattern").unwrap();
    assert!(pattern.is_some(), "the fill's pattern record stands");
}

const TAKEN: &str = "the ledger's name was taken behind check's read of its absence";

/// The check of such a cycle reads the ledger once, and the ledger it judges over is the one that read gave
/// it. A second check of the cycle that runs whole behind the first check's read of no ledger judges the
/// cycle, makes the ledger with no row and publishes its report. The first check does not take that ledger
/// for its own: it ends with 2 in the words of a name taken behind its read, prints no `RESULT` and sends
/// no request. The ledger holds its header's line alone, and the report of the judged start states the
/// result the second check printed.
#[test]
fn a_ledger_that_a_second_check_makes_behind_the_check_s_read_of_none_is_not_taken_for_its_own() {
    let (cell, mut mem) = unfilled(Opened::Cold, false);
    let second = Rc::new(RefCell::new(None));
    let (exercise, ran) = (cell.exercise.clone(), Rc::clone(&second));
    UNLEDGERED.set(Some(Box::new(move || {
        let mut owner = Mem {
            versioned: false,
            ..Mem::new()
        };
        let owner = &mut owner;
        let held = |_: &Exercise, _: u64| true;
        let probed = |_: &Path| -> Result<bool, String> { Ok(false) };
        let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(owner);
        let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
        let (by, seam) = (seen("b1", true), Seam::unfilled(&held));
        let exit = checked(
            &exercise,
            &by,
            (probed, connect),
            &mut clock,
            &mut out,
            seam,
        );
        ran.replace(Some((exit, String::from_utf8(out).unwrap())));
    })));
    let first = judged(&cell, &mut mem, Some(true));
    let unrun = UNLEDGERED.take().is_some();
    assert!(!unrun, "the second check ran behind the first check's read");
    let (exit, out) = second.take().expect("the second check's end");
    let printed = tagged(&out, "RESULT").expect("the second check's RESULT");
    let verdict = (printed["ok"].as_bool(), printed["reason_code"].as_str());
    assert_eq!(
        (exit, verdict),
        (0, (Some(true), Some("opened cold"))),
        "{out}"
    );
    assert_eq!((first.exit, first.result), (2, None), "{}", first.out);
    assert_eq!(first.told.as_deref(), Some(TAKEN));
    assert_eq!((first.out.as_str(), first.asked), ("", 1));
    assert!(first.sent.is_empty(), "no request: {:?}", first.sent);
    let header = serde_json::to_string(&cell.exercise.header()).unwrap() + "\n";
    let stands = std::fs::read(cell.dir().join(LEDGER)).unwrap();
    assert_eq!(String::from_utf8(stands).unwrap(), header, "the ledger");
    let report = state::read(cell.dir(), &record_name("check", 2)).unwrap();
    let report: Value = serde_json::from_str(report.unwrap().trim_end()).unwrap();
    assert_eq!(report["result"], printed, "the second check's report");
}

/// A `fill` that runs behind the check's read of no ledger makes the ledger, publishes its pattern record
/// under the ledger's lock, and ends behind its first acknowledgment with its row cut. The check does not
/// open that ledger: it ends with 2 in the words of a name taken behind its read, prints no `RESULT`, sends
/// no request and publishes no report, so it does not judge the cycle by the pattern with no act, and the
/// ledger holds the fill's cut row behind it, byte for byte. An open of the ledger for writing would cut
/// that row.
#[test]
fn a_fill_s_ledger_made_behind_the_check_s_read_of_none_ends_the_check_and_keeps_its_cut_row() {
    const CUT: &[u8] = b"{\"seq\":0,\"op\":\"fill\",\"key\":0";
    let (cell, mut mem) = unfilled(Opened::Cold, false);
    let snapshot = cell.exercise.snapshot().unwrap();
    let (pattern, _) = patterned(&cell.exercise, &snapshot).unwrap();
    let (dir, held, header) = (cell.dir().to_owned(), cell.held(), cell.exercise.header());
    UNLEDGERED.set(Some(Box::new(move || {
        let book = Book::create(&dir, &header).unwrap();
        state::publish(&held, "cell-pattern", pattern.as_bytes()).unwrap();
        drop(book);
        let ledger = std::fs::OpenOptions::new()
            .append(true)
            .open(dir.join(LEDGER));
        ledger.unwrap().write_all(CUT).unwrap();
    })));
    // The owner holds the act that it acknowledged to the fill.
    mem.held.insert(0, 1);
    let over = judged(&cell, &mut mem, Some(true));
    let unrun = UNLEDGERED.take().is_some();
    assert!(!unrun, "the fill ran behind the check's read");
    assert_eq!((over.exit, over.result), (2, None), "{}", over.out);
    assert_eq!(over.told.as_deref(), Some(TAKEN));
    assert_eq!((over.out.as_str(), over.asked), ("", 1));
    assert!(over.sent.is_empty(), "no request: {:?}", over.sent);
    let header = serde_json::to_string(&cell.exercise.header()).unwrap() + "\n";
    let torn = [header.as_bytes(), CUT].concat();
    let stands = std::fs::read(cell.dir().join(LEDGER)).unwrap();
    assert_eq!(stands, torn, "the ledger with the fill's cut row");
    let report = state::read(cell.dir(), &record_name("check", 2)).unwrap();
    assert_eq!(report, None, "no report of the check");
}

/// The check of such a cycle judges over the book of its one read, which is opened for reading, and appends
/// nothing to it. Behind the same cold open an ordinary check refills: one whose pattern record stands over
/// a ledger of the pattern's fills sends a fill for each key that its owner misses and appends that fill's
/// row. The cycle that sent no act has no key whose last ledger line is a fill, so its check sends one read
/// of each key and no other request, and the ledger's bytes and its length behind the judgment are those of
/// the read.
#[test]
fn the_check_of_a_cycle_that_sent_no_act_refills_no_key_where_an_ordinary_check_refills() {
    let (cell, mut mem) = unfilled(Opened::Cold, false);
    mem.pattern = cell.exercise.loaded().unwrap().0;
    assert_eq!(cell.fill(&mut mem), 0, "the ordinary cycle's fill");
    // The owner behind the cold open holds no entry of that fill.
    mem.held.clear();
    let ledger = cell.dir().join(LEDGER);
    let filled = std::fs::read(&ledger).unwrap();
    let ordinary = judged(&cell, &mut mem, None);
    assert!(ordinary.result.is_some(), "{:?}", ordinary.told);
    let refilled = |(op, _): &&(Op, u64)| *op == Op::Fill;
    let refills = ordinary.sent.iter().filter(refilled).count();
    assert!(
        refills > 0,
        "an ordinary check refills: {:?}",
        ordinary.sent
    );
    let grown = std::fs::read(&ledger).unwrap();
    let appended = grown.len() > filled.len() && grown.starts_with(&filled);
    assert!(appended, "an ordinary check appends a row for a refill");
    // One cell stands at a time: a cell holds the spawn guard of its process.
    drop(cell);

    let (cell, mut mem) = unfilled(Opened::Cold, false);
    drop(Book::create(cell.dir(), &cell.exercise.header()).unwrap());
    let ledger = cell.dir().join(LEDGER);
    let read = std::fs::read(&ledger).unwrap();
    let held = judged(&cell, &mut mem, Some(true));
    assert_eq!((held.exit, held.result), (0, passed("opened cold")));
    assert_eq!(held.sent, each_key_once(), "a read of each key, no refill");
    let behind = std::fs::read(&ledger).unwrap();
    let stands = (behind.len(), behind);
    assert_eq!(stands, (read.len(), read), "the ledger behind the judgment");
}

/// An exit of 2 states that the check added no ledger. Where its read found no ledger, the check confirms
/// that no pattern record stands under the lifecycle lock it takes for the ledger's creation, ahead of the
/// link of the ledger's name. An entry that takes the pattern record's name behind the check's first read of
/// none, a record that reads or an entry that does not, ends the check with 2 in the words of that entry,
/// with no `RESULT`, no request and no report. The state directory then holds that entry, the file of the
/// lifecycle lock, which a command that takes the lock may leave, and no other change: no entry stands at
/// the ledger's name. A check that made its ledger first and confirmed behind
/// it would end with 2 over a ledger of its own making. With the entry gone, the next check of the cycle
/// finds no ledger, makes it with its header's line alone and judges the cycle.
#[test]
fn a_check_that_ends_with_2_at_the_pattern_record_s_confirmation_has_made_no_ledger() {
    type Put = fn(&Path, &str);
    let rows: [(&str, Put, Put, &str); 2] = [
        (
            "a record that reads",
            |held, pattern| state::publish(held, "cell-pattern", pattern.as_bytes()).unwrap(),
            |held, _| std::fs::remove_file(held.join("cell-pattern")).unwrap(),
            "the pattern record was published behind check's read of its absence",
        ),
        (
            "an entry that does not read",
            |held, _| std::fs::create_dir(held.join("cell-pattern")).unwrap(),
            |held, _| std::fs::remove_dir(held.join("cell-pattern")).unwrap(),
            "the pattern record: InvalidData",
        ),
    ];
    for (row, put, taken, words) in rows {
        let (cell, mut mem) = unfilled(Opened::Cold, false);
        let ledger = cell.dir().join(LEDGER);
        let snapshot = cell.exercise.snapshot().unwrap();
        let (pattern, _) = patterned(&cell.exercise, &snapshot).unwrap();
        let before = tree(cell.dir());
        let (held, record) = (cell.held(), pattern.clone());
        UNLEDGERED.set(Some(Box::new(move || put(&held, &record))));
        let over = judged(&cell, &mut mem, Some(true));
        let unrun = UNLEDGERED.take().is_some();
        assert!(!unrun, "{row}: the entry came behind the read of no ledger");
        assert_eq!((over.exit, over.result), (2, None), "{row}: {}", over.out);
        assert_eq!(over.told.as_deref(), Some(words), "{row}");
        assert_eq!((over.out.as_str(), over.asked), ("", 1), "{row}");
        assert!(over.sent.is_empty(), "{row}: no request: {:?}", over.sent);
        let named = std::fs::symlink_metadata(&ledger).map(|_| ());
        let named = named.map_err(|error| error.kind());
        let absent = Err(std::io::ErrorKind::NotFound);
        assert_eq!(named, absent, "{row}: the ledger's name");
        taken(&cell.held(), &pattern);
        let mut left = tree(cell.dir());
        left.retain(|(path, ..)| !path.ends_with(LIFECYCLE));
        assert_eq!(left, before, "{row}: the state directory, the entry gone");
        let next = judged(&cell, &mut mem, Some(true));
        let verdict = (next.exit, next.result);
        assert_eq!(verdict, (0, passed("opened cold")), "{row}: the next check");
        let header = serde_json::to_string(&cell.exercise.header()).unwrap() + "\n";
        let stands = String::from_utf8(std::fs::read(&ledger).unwrap()).unwrap();
        assert_eq!(stands, header, "{row}: the next check's ledger");
    }
}
