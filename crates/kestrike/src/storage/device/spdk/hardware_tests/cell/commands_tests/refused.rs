//! `check` judges a refused successor's record on the former owner's own cell, with no peer.

use super::super::binding::Record as Mappings;
use super::super::boundary::{Excluded, INSTANCE, Last, Probe, Record, Silent};
use super::super::exercise::{
    GATED_SUCCESSOR, open_record, record_name, start_record, tenure_record,
};
use super::super::ledger::{Book, LEDGER};
use super::super::ops::{Op, Outcome};
use super::super::owner::{OpenRecord, Opened};
use super::super::pattern::Fate;
use super::super::rules::{Arm, Event};
use super::super::rules_tests::{KEYS, pattern};
use super::super::state;
use super::takeover::{failed, given, judged};
use super::{
    Cell, FORMER, Mem, OWN, gated_cell, gated_former, gated_noted, gated_start, loaded_digest,
    opened, tree,
};

const A: &str = "i-0123456789abcdef0";
const B: &str = "i-0fedcba9876543210";
const SERIAL: &str = "vol0123456789abcdef0";
const VOLUME: &str = "vol-0123456789abcdef0";
const SERVED: [(Op, Outcome); 2] = [(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Hit)];

/// `one_host` is a cell of the fixture owner over a mappings record of kind `hdd` on the EBS controller, with
/// its pattern record. The start form's record holds no kind, so `one_host` returns `None` there.
fn one_host() -> Option<Cell> {
    let mappings = Mappings::sample().of_one_host()?;
    INSTANCE.set(Some(A.to_owned()));
    let cell = Cell {
        _quiet: Some(super::super::binding::spawn_quiet()),
        ..Cell::identified(Opened::Cold, SERIAL)
    };
    mappings.write(&cell.held());
    cell.pattern_published();
    Some(cell)
}

/// `served` is `one_host` whose owner holds the cycle's pattern. Its ledger holds the pattern under the open's
/// session, and with `refilled` the fill that the case `refused` appends behind them.
fn served(refilled: bool) -> Option<(Cell, Mem)> {
    let cell = one_host()?;
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    if refilled {
        let (key, version) = asked();
        let (_, mut book) = Book::open(cell.dir(), &cell.exercise.header())
            .unwrap()
            .unwrap();
        book.append(Op::Fill, key, version, OWN).unwrap();
    }
    Some((cell, mem))
}

/// `restarted` is the cell of `served` behind a later start of its owner: every ledger line, the refill among
/// them, stands under `FORMER`, a session below the open's, and the owner holds the pattern's values.
fn restarted() -> Option<(Cell, Mem)> {
    let cell = one_host()?;
    let mut book = Book::create(cell.dir(), &cell.exercise.header()).unwrap();
    for act in pattern().acts() {
        book.append(act.op, act.key, act.version, FORMER).unwrap();
    }
    let (key, version) = asked();
    book.append(Op::Fill, key, version, FORMER).unwrap();
    let mut mem = Mem::new();
    for key in 0..KEYS {
        match pattern().fate(key) {
            Fate::Once => drop(mem.held.insert(key, 1)),
            Fate::Twice => drop(mem.held.insert(key, 2)),
            Fate::Invalidated => {}
        }
    }
    Some((cell, mem))
}

/// The case asks for the first ledger row that is a fill and its key's last row: the lowest key the pattern
/// fills once, at version 1, or the lowest it fills twice, at version 2, where it fills none once.
fn asked() -> (u64, u64) {
    let lowest = |fate: Fate| (0..KEYS).find(|&key| pattern().fate(key) == fate);
    let once = lowest(Fate::Once).map(|key| (key, 1));
    once.or(lowest(Fate::Twice).map(|key| (key, 2))).unwrap()
}

/// `recorded` is the record the case leaves over the pattern's lines: `last_seq` is the pattern's last line, and
/// the probe names the line behind it where `replies` open with an acknowledged fill.
fn recorded(cell: &Cell, replies: &[(Op, Outcome)]) -> Record {
    let acts = pattern().acts();
    let last = acts.last().unwrap();
    let mark = acts.len() as u64 - 1;
    let (key, version) = asked();
    let acked = replies.first() == Some(&(Op::Fill, Outcome::Acked));
    Record {
        run: cell.exercise.base.run.clone(),
        cycle: cell.exercise.base.cycle,
        former: (A.to_owned(), OWN),
        successor: (B.to_owned(), None),
        last_acknowledged: Some(Last {
            seq: mark,
            key: last.key,
            at: "2026-12-24T09:59:30Z".to_owned(),
        }),
        invalidated: Vec::new(),
        excluded: Excluded::Refused {
            asked: "2026-12-24T10:00:00Z".to_owned(),
            volume: VOLUME.to_owned(),
            laid: true,
            probe: Probe {
                key,
                version,
                seq: acked.then_some(mark + 1),
            },
        },
        replies: replies.to_vec(),
        silent: None,
        former_end: None,
    }
}

/// `stood` puts `record` at `cell-boundary.1` of the state directory, where the case leaves it.
fn stood(cell: &Cell, record: &Record) {
    let name = record_name("boundary", 1);
    state::publish(&cell.held(), &name, record.line().as_bytes()).unwrap();
}

/// `successor` gives `check` the event and a copy of `record`, which also stands in the state directory.
fn successor(mut cell: Cell, record: &Record) -> Cell {
    cell.exercise.event = Event::Successor;
    given(&mut cell, record);
    stood(&cell, record);
    cell
}

fn passed() -> Option<(bool, String)> {
    Some((true, "Open".to_owned()))
}

/// `refused` runs `check` and holds it to exit 2 with nothing printed, no request and the state directory as it
/// stood.
fn refused(cell: &Cell, mem: &mut Mem, what: &str) {
    let before = (tree(cell.dir()), mem.asked, cell.connects.get());
    let (exit, result, _) = judged(cell, mem);
    assert_eq!((exit, result), (2, None), "{what}");
    let after = (tree(cell.dir()), mem.asked, cell.connects.get());
    assert_eq!(after, before, "{what}");
}

#[test]
fn a_refused_successor_passes_where_the_owner_acknowledged_the_fill_hit_the_get_and_serves_under_its_open()
 {
    let Some((cell, mut mem)) = served(true) else {
        return;
    };
    let record = recorded(&cell, &SERVED);
    let cell = successor(cell, &record);
    let filled = mem.asked;
    let (exit, result, invalidated) = judged(&cell, &mut mem);
    assert_eq!((exit, result), (0, passed()));
    assert_eq!(invalidated, Vec::<serde_json::Value>::new());
    assert_eq!(
        mem.asked - filled,
        KEYS as usize,
        "check reads each key and fills none"
    );
}

#[test]
fn an_owner_that_answered_the_fill_with_an_error_or_the_get_with_a_miss_reads_check_6() {
    for (replies, what) in [
        (
            [(Op::Fill, Outcome::Error), (Op::Get, Outcome::Hit)],
            "an error to the fill",
        ),
        (
            [(Op::Fill, Outcome::Refused), (Op::Get, Outcome::Hit)],
            "a refusal of the fill",
        ),
        (
            [(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Miss)],
            "a miss of the get",
        ),
        (
            [(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Mismatched)],
            "other bytes than the fill's",
        ),
        (
            [(Op::Fill, Outcome::Error), (Op::Get, Outcome::Error)],
            "two errors",
        ),
    ] {
        let acked = replies[0].1 == Outcome::Acked;
        let Some((cell, mut mem)) = served(acked) else {
            return;
        };
        let record = recorded(&cell, &replies);
        let mut cell = successor(cell, &record);
        let (exit, result, _) = judged(&cell, &mut mem);
        assert_eq!((exit, result), (0, failed("6")), "{what}");
        cell.exercise.arm = Arm::Control;
        let (exit, result, _) = judged(&cell, &mut mem);
        assert_eq!((exit, result), (0, passed()), "{what}: the control arm");
    }
    for silent in [Silent::Ended, Silent::Unanswered] {
        for replies in [&[][..], &SERVED[..1]] {
            let Some((cell, mut mem)) = served(!replies.is_empty()) else {
                return;
            };
            let record = Record {
                silent: Some(silent),
                ..recorded(&cell, replies)
            };
            let cell = successor(cell, &record);
            let (exit, result, _) = judged(&cell, &mut mem);
            let unanswered = failed("6-silent");
            assert_eq!((exit, result), (0, unanswered), "{silent:?} {replies:?}");
        }
    }
}

#[test]
fn an_owner_started_again_behind_the_refusal_and_a_ledger_without_the_probed_line_read_check_6() {
    let Some((cell, mut mem)) = restarted() else {
        return;
    };
    let earlier = Record {
        former: (A.to_owned(), FORMER),
        ..recorded(&cell, &SERVED)
    };
    let cell = successor(cell, &earlier);
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!(
        (exit, result),
        (0, failed("6")),
        "an open of a later session than the record's former and the ledger's lines"
    );
    drop(cell);

    let Some((cell, mut mem)) = served(false) else {
        return;
    };
    let record = recorded(&cell, &SERVED);
    let cell = successor(cell, &record);
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!(
        (exit, result),
        (0, failed("6")),
        "no line at the probed seq"
    );
    drop(cell);

    let Some((cell, mut mem)) = served(false) else {
        return;
    };
    let (key, version) = asked();
    let other = (0..KEYS)
        .find(|&other| other != key && pattern().fate(other) != Fate::Invalidated)
        .unwrap();
    let held = mem.held[&other];
    let (_, mut book) = Book::open(cell.dir(), &cell.exercise.header())
        .unwrap()
        .unwrap();
    book.append(Op::Fill, other, held, OWN).unwrap();
    drop(book);
    let record = recorded(&cell, &SERVED);
    let cell = successor(cell, &record);
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!(
        (exit, result),
        (0, failed("6")),
        "a refill of key {other} where the record names key {key} at version {version}"
    );
}

/// `check` appends no refill while the probed line is missing, so its own repair of the probed key is no
/// witness for it or for a later check.
#[test]
fn a_check_that_finds_the_probed_line_missing_refills_no_key_and_reads_check_6_again() {
    let Some((cell, mut mem)) = served(false) else {
        return;
    };
    let (key, _) = asked();
    mem.held.remove(&key);
    let record = recorded(&cell, &SERVED);
    let mut cell = successor(cell, &record);
    let ledger = |cell: &Cell| state::read(cell.dir(), LEDGER).unwrap().unwrap();
    let (before, asked) = (ledger(&cell), mem.asked);
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!((exit, result), (0, failed("6")));
    assert_eq!(mem.asked - asked, KEYS as usize, "each key is read once");
    assert_eq!(ledger(&cell), before, "check appends no refill");
    cell.exercise.arm = Arm::Control;
    let (exit, _, _) = judged(&cell, &mut mem);
    assert_eq!(
        (exit, ledger(&cell) == before),
        (0, true),
        "the control arm"
    );
    cell.exercise.arm = Arm::Event;
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!((exit, result), (0, failed("6")), "a second check");
    assert_eq!(ledger(&cell), before);
}

#[test]
fn a_refused_successor_s_record_is_refused_beside_a_peer_on_shared_reach_and_under_the_gated_owner()
{
    let Some((cell, mut mem)) = served(true) else {
        return;
    };
    let record = recorded(&cell, &SERVED);
    let mut cell = successor(cell, &record);
    gated_former(&mut cell);
    refused(
        &cell,
        &mut mem,
        "a former owner's records beside the record",
    );
    let (open, _) = cell.exercise.peer.clone().unwrap();
    let later = OpenRecord {
        generation: Some((OWN >> 32) + 1),
        session: Some(OWN + (1 << 32)),
        ..opened(Opened::Warm)
    };
    let line = open_record(&cell.exercise.base, 1, &later);
    state::publish(
        &cell.held_at(open.parent().unwrap()),
        "open",
        line.as_bytes(),
    )
    .unwrap();
    refused(&cell, &mut mem, "a later owner's records beside the record");
    cell.exercise.peer = None;

    INSTANCE.set(Some(B.to_owned()));
    refused(
        &cell,
        &mut mem,
        "a record of another former cell than this host",
    );
    INSTANCE.set(Some(A.to_owned()));

    let lodged = recorded(&cell, &[]);
    given(&mut cell, &lodged);
    stood(&cell, &lodged);
    refused(&cell, &mut mem, "a record with no reply and no word");
    let other = Record {
        cycle: record.cycle + 1,
        ..record.clone()
    };
    given(&mut cell, &other);
    refused(&cell, &mut mem, "a record of another cycle");
    let path = given(&mut cell, &record);
    stood(&cell, &record);
    let sessioned =
        record
            .line()
            .replacen(r#""session":null"#, &format!(r#""session":{}"#, OWN + 2), 1);
    std::fs::write(&path, sessioned).unwrap();
    refused(&cell, &mut mem, "a session of a successor");
    let coded = record.line().replacen("VolumeInUse", "IncorrectState", 1);
    std::fs::write(&path, coded).unwrap();
    refused(&cell, &mut mem, "another code of the provider");
    let varied = record.line().replacen("SingleReach", "Conflict", 1);
    std::fs::write(&path, varied).unwrap();
    refused(&cell, &mut mem, "another variant of the product");
    given(&mut cell, &record);

    let mut elsewhere = record.clone();
    if let Excluded::Refused { asked, .. } = &mut elsewhere.excluded {
        *asked = "2026-12-24T10:00:01Z".to_owned();
    }
    stood(&cell, &elsewhere);
    refused(&cell, &mut mem, "another record than the state directory's");
    let name = record_name("boundary", 1);
    std::fs::remove_file(cell.held().join(&name)).unwrap();
    refused(&cell, &mut mem, "no record in the state directory");
    let mut moved = record.clone();
    if let Excluded::Refused { volume, .. } = &mut moved.excluded {
        *volume = "vol-0fedcba9876543210".to_owned();
    }
    given(&mut cell, &moved);
    stood(&cell, &moved);
    refused(&cell, &mut mem, "another volume than the mappings record's");
    given(&mut cell, &record);
    stood(&cell, &record);

    let shared = Mappings::sample().restated(SERIAL).unwrap();
    shared.write(&cell.held());
    refused(&cell, &mut mem, "a volume of shared reach");
    std::fs::remove_file(super::super::binding::mappings_path(&cell.held())).unwrap();
    refused(&cell, &mut mem, "no mappings record");
    Mappings::sample()
        .of_one_host()
        .unwrap()
        .write(&cell.held());
    std::fs::remove_file(cell.held().join("cell-pattern")).unwrap();
    refused(&cell, &mut mem, "no pattern record");
    cell.pattern_published();
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!(
        (exit, result),
        (0, passed()),
        "the record on one host's reach"
    );
    drop(cell);

    let (mut gated, mut mem) = gated_cell(Opened::Warm);
    gated_noted(&gated, &gated_start(&gated, true));
    gated.pattern_published();
    let record = recorded(&gated, &SERVED);
    gated.exercise.event = Event::Successor;
    given(&mut gated, &record);
    let workload = gated.exercise.snapshot().unwrap();
    assert_eq!(
        super::super::commands::last_open(&gated.exercise, &workload).map(drop),
        Err(GATED_SUCCESSOR.to_owned())
    );
    refused(&gated, &mut mem, "a gated open");
}

#[test]
fn a_takeover_s_record_with_no_peer_is_refused() {
    let Some((cell, mut mem)) = served(true) else {
        return;
    };
    let listed = Record {
        successor: (B.to_owned(), Some(OWN + (1 << 32))),
        excluded: Excluded::Listing {
            asked: "2026-12-24T09:59:58Z".to_owned(),
            detached: "2026-12-24T10:00:00Z".to_owned(),
            at: [
                "2026-12-24T10:05:00Z".to_owned(),
                "2026-12-24T10:10:00Z".to_owned(),
            ],
            marked: "2026-12-24T10:10:05Z".to_owned(),
            listened: true,
            ledger: Some((0, "0".repeat(64))),
        },
        replies: vec![(Op::Fill, Outcome::Refused), (Op::Get, Outcome::Miss)],
        ..recorded(&cell, &[])
    };
    let mut cell = cell;
    cell.exercise.event = Event::Successor;
    given(&mut cell, &listed);
    refused(&cell, &mut mem, "a takeover's record with no peer");
    assert!(state::read(cell.dir(), LEDGER).unwrap().is_some());
}

#[test]
fn a_record_that_marks_a_line_the_ledger_does_not_hold_is_refused() {
    let Some((cell, mut mem)) = served(true) else {
        return;
    };
    let refilled = [(Op::Fill, Outcome::Refused), (Op::Get, Outcome::Hit)];
    let mut record = recorded(&cell, &refilled);
    let (ledger, book) = Book::open(cell.dir(), &cell.exercise.header())
        .unwrap()
        .unwrap();
    drop(book);
    record.last_acknowledged.as_mut().unwrap().seq = ledger.lines.len() as u64;
    let cell = successor(cell, &record);
    refused(&cell, &mut mem, "a last_seq the ledger does not hold");
}

#[test]
fn an_owner_under_a_later_start_than_the_refusal_s_reads_check_6_by_the_record_of_that_start() {
    const LATER: u64 = OWN + (1 << 32);
    let Some((cell, mut mem)) = served(true) else {
        return;
    };
    let record = recorded(&cell, &SERVED);
    let cell = successor(cell, &record);
    let (base, held) = (cell.exercise.base.clone(), cell.held());
    let publish = |kind: &str, line: String| {
        state::publish(&held, &record_name(kind, 2), line.as_bytes()).unwrap();
    };
    publish(
        "start",
        start_record(&base, 2, "b1", (2_000_000, None, None), true),
    );
    publish("tenure", tenure_record(&base, 2));
    let ready = super::super::inputs::Base {
        state: held.clone(),
        ..base.clone()
    };
    super::readied(&ready, 2, &loaded_digest()).unwrap();
    let later = OpenRecord {
        generation: Some(LATER >> 32),
        session: Some(LATER),
        ..opened(Opened::Cold)
    };
    publish("open", open_record(&base, 2, &later));
    mem.session = LATER;
    let (exit, result, _) = judged(&cell, &mut mem);
    assert_eq!(
        (exit, result),
        (0, failed("6")),
        "the record of start 1 behind an accepted open of start 2"
    );
}

/// `fill` takes no record of a refused successor: it exits 2 ahead of its connect over a cell whose ledger
/// holds no act, where a `fill` with no event runs to exit 0.
#[test]
fn fill_refuses_a_refused_successor_s_record_ahead_of_its_connect() {
    let Some(cell) = one_host() else {
        return;
    };
    let record = recorded(&cell, &SERVED);
    let mut cell = successor(cell, &record);
    let mut mem = Mem::new();
    let before = tree(cell.dir());
    assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0));
    assert_eq!((cell.connects.get(), tree(cell.dir())), (0, before));
    cell.exercise.event = Event::Plain;
    cell.exercise.boundary = None;
    assert_eq!(cell.fill(&mut mem), 0, "the same cell with no event");
}
