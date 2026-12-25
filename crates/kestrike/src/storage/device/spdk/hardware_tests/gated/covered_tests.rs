use std::path::PathBuf;

use serde_json::{Value, json};

use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::exercise::Exercise;
use super::super::cell::inputs::Base;
use super::super::cell::ledger::{Book, Header, LEDGER, Ledger, Line};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Fate, Pattern as Acts};
use super::super::cell::rules::{Arm, Composition, Event, Opening};
use super::super::cell::sim::{CYCLE, RUN};
use super::super::cell::state;
use super::covered::{COVERED, admitted, covered, covered_as, covered_over};
use super::owner_tests::{Doubled, SEED, rig, shape, shard_record};
use super::replace_tests::{Cell, SPARE, act, acts, filled_and_stopped, opening_of};
use crate::failover::records::CoveragePage;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;

const AHEAD: u64 = (1 << 32) + 2;
const BEHIND: u64 = (2 << 32) + 2;

fn exercise(base: &Base, event: Event, arm: Arm) -> Exercise {
    Exercise {
        base: base.clone(),
        workload: PathBuf::new(),
        seed: SEED,
        keys: acts().keys,
        event,
        arm,
        peer: None,
    }
}

fn invalidated(acts: &Acts) -> Vec<u64> {
    (0..acts.keys)
        .filter(|&key| acts.fate(key) == Fate::Invalidated)
        .collect()
}

fn booked(base: &Base, ledger: &Ledger) -> Vec<u8> {
    let mut book = Book::create(&base.state, &ledger.header).unwrap();
    for line in &ledger.lines {
        (book.append(line.op, line.key, line.version, line.session)).unwrap();
    }
    drop(book);
    std::fs::read(base.state.join(LEDGER)).unwrap()
}

struct Lent<'c> {
    call: &'c mut dyn Call,
    asked: Vec<(Request, Replied)>,
}

impl Call for &mut Lent<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.call.call(request)?;
        self.asked.push((request, reply.replied.clone()));
        Ok(reply)
    }
}

fn pairs(acts: &Acts, keys: &[u64], answers: [Replied; 2]) -> Vec<(Request, Replied)> {
    let asked = |op, key, version| Request {
        op,
        key,
        version,
        class: acts.class(key),
    };
    (keys.iter())
        .flat_map(|&key| {
            [
                (asked(Op::Fill, key, 1), answers[0].clone()),
                (asked(Op::Get, key, 0), answers[1].clone()),
            ]
        })
        .collect()
}

fn emptied(cell: &Cell) -> usize {
    let pages = shard_record(&cell.setup).pages.get();
    let (mut client, (shard, ..)) = crate::soak::gated_client(&cell.setup.lock).unwrap();
    let mut covering = 0;
    for page in 0..pages {
        let read = client.read::<CoveragePage>(Key::Page(shard, page)).unwrap();
        covering += read.value().entries.len();
        let emptied = CoveragePage {
            entries: Vec::new(),
            ..read.value().clone()
        };
        client.replace(&read, emptied).unwrap();
    }
    covering
}

/// The volume ahead takes the pattern and stops, the change runs, and the spare opens cold at generation 2. The
/// check's step then sends each key the pattern leaves invalidated one fill at version 1, the version the
/// invalidation of the volume ahead covers, and one read. The owner refuses each fill, each read misses, the step
/// passes, and the ledger's bytes stand as they stood. With the coverage pages emptied behind the flip, the
/// planted loss, the owner acknowledges the first such fill: the step reads `check:covered-fill` and sends no
/// further request.
#[test]
fn the_spare_refuses_each_covered_fill_and_a_spare_that_lost_the_coverage_reads_covered_fill() {
    for lost in [false, true] {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        let (acts, ledger) = filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        let gone = invalidated(&acts);
        assert!(gone.len() > 1, "premise: {gone:?}");
        act(&mut cell).unwrap();
        if lost {
            assert!(emptied(&cell) > 0, "premise: the pages held invalidations");
        }
        let rows = booked(&cell.base, &ledger);

        cell.presented(SPARE);
        let (mut spare, _) = rig(&arena);
        let base = cell.base.clone();
        let step = |call: &mut dyn Call| {
            let exercise = exercise(&base, Event::Replace, Arm::Event);
            let open = opening_of(&base, 2);
            let mut lent = Lent {
                call,
                asked: Vec::new(),
            };
            let judged = covered_over(&exercise, (2, &open), &acts, |_, _, _| Ok(&mut lent));
            (judged, lent.asked)
        };
        let run = cell.on(SPARE, 2);
        let (tenured, (judged, asked)) = cell.called((&mut spare, &mut Doubled::new()), run, step);
        assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
        match lost {
            false => {
                assert_eq!(judged, Ok(None));
                let expected = pairs(&acts, &gone, [Replied::Refused, Replied::Miss]);
                assert_eq!(asked, expected);
            }
            true => {
                assert_eq!(judged, Ok(Some(COVERED)));
                let expected = pairs(&acts, &gone[..1], [Replied::Acked, Replied::Miss]);
                assert_eq!(asked, expected[..1]);
            }
        }
        assert_eq!(std::fs::read(cell.base.state.join(LEDGER)).unwrap(), rows);
    }
}

fn lines(acts: &Acts, session: u64) -> Vec<Line> {
    let line = |(seq, act): (usize, super::super::cell::pattern::Act)| Line {
        seq: seq as u64,
        op: act.op,
        key: act.key,
        version: act.version,
        session,
    };
    acts.steps().enumerate().map(line).collect()
}

fn ledgered(acts: &Acts, lines: Vec<Line>) -> Ledger {
    Ledger {
        header: Header::new(RUN, CYCLE, SEED, acts.keys),
        lines,
    }
}

fn cold(session: u64) -> Opening {
    Opening {
        open: Opened::Cold,
        reason_code: "opened fresh".to_owned(),
        generation: Some(session >> 32),
        session: Some(session),
        owner_file: false,
        run: RUN.to_owned(),
        cycle: CYCLE,
        format_version: crate::storage::recovery::BLOCK_VERSION,
        composition: Composition::Cache { named: Some(false) },
    }
}

/// The step takes the keys whose last row is an invalidation of the tenure ahead, each with that row's version:
/// for this pattern, the keys of fate `Invalidated` at version 1. Fill rows under the judged open's session, as
/// the cell's check appends for its refills, change nothing, and an invalidation under the judged session names
/// no key of the tenure ahead. Rows ahead that are short of the pattern's last act, or stand in another order,
/// end the check with exit 1, and a pattern that leaves no key invalidated ends it with exit 2.
#[test]
fn the_covered_keys_are_those_the_tenure_ahead_left_invalidated_over_its_whole_pattern() {
    let acts = acts();
    let (gone, open) = (invalidated(&acts), cold(BEHIND));
    let expected: Vec<(u64, u64)> = gone.iter().map(|&key| (key, 1)).collect();
    let whole = lines(&acts, AHEAD);
    assert_eq!(
        covered(&acts, &ledgered(&acts, whole.clone()), &open),
        Ok(expected.clone())
    );

    let row = |op, key, version| Line {
        seq: 0,
        op,
        key,
        version,
        session: BEHIND,
    };
    let kept = (0..acts.keys).find(|&key| acts.fate(key) == Fate::Once);
    let kept = kept.expect("premise: a key of fate once");
    let mut refilled = whole.clone();
    refilled.push(row(Op::Fill, kept, 1));
    refilled.push(row(Op::Invalidate, kept, 1));
    assert_eq!(
        covered(&acts, &ledgered(&acts, refilled), &open),
        Ok(expected)
    );

    let mut short = whole.clone();
    short.pop();
    let mut swapped = whole.clone();
    let last = swapped.len() - 1;
    swapped.swap(0, last);
    for (rows, why) in [(short, "short"), (swapped, "swapped"), (Vec::new(), "none")] {
        let ended = covered(&acts, &ledgered(&acts, rows), &open).unwrap_err();
        assert_eq!(ended.0, 1, "{why}: {ended:?}");
    }
    let mut under_own = whole;
    for line in &mut under_own {
        line.session = BEHIND;
    }
    let ended = covered(&acts, &ledgered(&acts, under_own), &open).unwrap_err();
    assert_eq!(ended.0, 1, "rows under the judged session are none ahead");

    let seed = (0..64).find(|&seed| {
        let one = Acts::new(seed, 1, shape().classes.clone(), &[3, 1]).unwrap();
        one.fate(0) != Fate::Invalidated
    });
    let one = Acts::new(seed.unwrap(), 1, shape().classes.clone(), &[3, 1]).unwrap();
    let ended = covered(&one, &ledgered(&one, lines(&one, AHEAD)), &open).unwrap_err();
    assert_eq!(ended.0, 2, "{ended:?}");
}

struct Scripted {
    replies: Vec<Reply>,
    asked: Vec<Request>,
}

impl Call for Scripted {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.asked.push(request);
        match self.asked.len() <= self.replies.len() {
            true => Ok(self.replies[self.asked.len() - 1].clone()),
            false => Err("no reply is scripted".to_owned()),
        }
    }
}

fn hit() -> Replied {
    Replied::Hit {
        version: 0,
        bytes: vec![7; 8],
        at_us: None,
        judged_error: false,
    }
}

/// Each covered key takes a fill and then a read. A refused fill with a missed read passes the key. An
/// acknowledged fill and a hit behind a refused fill each name the key and end the step with no further
/// request. Each other answer, and an answer under another session than the open record's, is an error.
#[test]
fn an_acknowledged_covered_fill_or_a_hit_behind_it_fails_the_step_and_other_answers_end_it() {
    let acts = acts();
    let open = cold(BEHIND);
    let keys = [(3, 1), (5, 1)];
    let under = |session: u64, replied: &[Replied]| Scripted {
        replies: (replied.iter().cloned())
            .map(|replied| Reply { session, replied })
            .collect(),
        asked: Vec::new(),
    };
    let (refused, miss) = (Replied::Refused, Replied::Miss);
    let all = [refused.clone(), miss.clone(), refused.clone(), miss.clone()];
    let mut call = under(BEHIND, &all);
    assert_eq!(admitted(&acts, &keys, &open, &mut call), Ok(None));
    let asked = |op, key, version| Request {
        op,
        key,
        version,
        class: acts.class(key),
    };
    assert_eq!(
        call.asked,
        [
            asked(Op::Fill, 3, 1),
            asked(Op::Get, 3, 0),
            asked(Op::Fill, 5, 1),
            asked(Op::Get, 5, 0)
        ]
    );

    let failing: [(&[Replied], usize, &str); 3] = [
        (&[Replied::Acked], 1, "key 3"),
        (&[refused.clone(), hit()], 2, "key 3"),
        (&[refused.clone(), miss.clone(), Replied::Acked], 3, "key 5"),
    ];
    for (replied, sent, named) in failing {
        let mut call = under(BEHIND, replied);
        let failed = admitted(&acts, &keys, &open, &mut call).unwrap().unwrap();
        assert!(failed.starts_with(named), "{failed}");
        assert_eq!(call.asked.len(), sent, "{failed}");
    }
    let erring: [&[Replied]; 6] = [
        &[Replied::Error],
        &[Replied::Foreign],
        &[Replied::Miss],
        &[hit()],
        &[refused.clone(), Replied::Refused],
        &[refused.clone(), Replied::Acked],
    ];
    for replied in erring {
        let mut call = under(BEHIND, replied);
        let ended = admitted(&acts, &keys, &open, &mut call);
        assert!(ended.is_err(), "{replied:?}: {ended:?}");
        assert_eq!(call.asked.len(), replied.len(), "{replied:?}");
    }
    let mut call = under(AHEAD, &all);
    let ended = admitted(&acts, &keys, &open, &mut call);
    assert!(ended.is_err() && call.asked.len() == 1, "{ended:?}");
}

fn generation_record(successor: u64) -> String {
    let value = json!({
        "form": super::super::cell::owner::FORM,
        "run": RUN,
        "cycle": CYCLE,
        "ordinal": 2,
        "successor": {"generation": successor},
    });
    format!("{value}\n")
}

/// The step runs behind a cold open that the generation record of the judged start explains: the record stands
/// and names the open's generation as its successor's. With no record, with a record of another generation and
/// behind a warm open, the step reads `check:4` and connects to no owner. A record that does not parse ends the
/// check with exit 2. Behind an explained open, an absent ledger ends it with exit 1, and so does an owner that
/// does not connect.
#[test]
fn the_step_runs_behind_a_cold_open_that_the_generation_record_explains_and_reads_rule_4_otherwise()
{
    let cell = Cell::new();
    let (acts, base) = (acts(), &cell.base);
    let exercise = exercise(base, Event::Replace, Arm::Event);
    let name = "cell-generation.2";
    let connected = std::cell::Cell::new(0);
    let unanswered = |_: &Exercise, _: &Acts, _: &Opening| {
        connected.set(connected.get() + 1);
        Err::<Scripted, _>("no owner answers".to_owned())
    };
    let step = |open: &Opening| covered_over(&exercise, (2, open), &acts, unanswered);
    let open = cold(BEHIND);
    assert_eq!(step(&open), Ok(Some("check:4")), "no record");
    state::publish(&base.state, name, generation_record(3).as_bytes()).unwrap();
    assert_eq!(step(&open), Ok(Some("check:4")), "another generation");
    state::publish(&base.state, name, generation_record(2).as_bytes()).unwrap();
    let warm = Opening {
        open: Opened::Warm,
        reason_code: "opened warm".to_owned(),
        ..open.clone()
    };
    assert_eq!(step(&warm), Ok(Some("check:4")), "a warm open");
    let ended = step(&open).unwrap_err();
    assert_eq!(ended.0, 1, "no ledger: {ended:?}");
    assert_eq!(connected.get(), 0);

    booked(base, &ledgered(&acts, lines(&acts, AHEAD)));
    let ended = step(&open).unwrap_err();
    assert_eq!(
        (ended.0, ended.1.as_str(), connected.get()),
        (1, "no owner answers", 1)
    );
    state::publish(&base.state, name, b"{}\n").unwrap();
    let ended = step(&open).unwrap_err();
    assert_eq!((ended.0, connected.get()), (2, 1), "{ended:?}");
}

const PASSED: &str = "\nRESULT {\"first_hit_ms\":null,\"format_version\":32772,\"ok\":true,\"open\":\"cold\",\
                      \"order\":\"shown\",\"reason_code\":\"opened fresh\",\"refill_s\":3}\n\nCLOCK \
                      {\"source\":\"none\"}\n";

/// A failing rule of the step replaces the cell's `RESULT` line and leaves its `CLOCK` line: the result reads
/// `ok` false under the rule's code and holds no `order`.
#[test]
fn a_failing_rule_restates_the_cell_s_result_line_and_keeps_its_clock_line() {
    let mut printed = PASSED.as_bytes().to_vec();
    let result: Value = super::check::stated(&printed).unwrap();
    super::covered::failed(&mut printed, result, COVERED);
    let expected = "\nRESULT {\"first_hit_ms\":null,\"format_version\":32772,\"ok\":false,\"open\":\"cold\",\
                    \"reason_code\":\"check:covered-fill\",\"refill_s\":3}\n\nCLOCK {\"source\":\"none\"}\n";
    assert_eq!(String::from_utf8(printed).unwrap(), expected);
}

/// The command's step, where the case runs in the host's PID namespace. Under another event than `replace`,
/// under the control arm and behind a cell's result that did not pass, it returns 0, connects to no owner and
/// leaves the cell's lines as they stood. Under `replace` in the event arm behind a passed result it reads the
/// state directory, and one with no start ends the check with exit 2 and no connect.
#[test]
fn the_step_runs_for_a_passed_replace_in_the_event_arm_alone() {
    use super::super::cell::binding::Host;
    use super::super::cell::commands::own_euid;
    use super::super::cell::inputs::Reader;
    use super::commands_tests::custody::Cycle;
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    let failed = PASSED.replace("\"ok\":true", "\"ok\":false");
    let rows = [
        (Some("replace"), Some("event"), PASSED, 2),
        (Some("replace"), None, PASSED, 2),
        (Some("replace"), Some("control"), PASSED, 0),
        (Some("return"), Some("event"), PASSED, 0),
        (None, None, PASSED, 0),
        (Some("replace"), Some("event"), failed.as_str(), 0),
    ];
    for (event, arm, cell, exit) in rows {
        let mut cycle = Cycle::new();
        for (name, word) in [("EVENT", event), ("ARM", arm)] {
            if let Some(word) = word {
                cycle.vars.insert(Reader::name(name), word.to_owned());
            }
        }
        let connected = std::cell::Cell::new(0);
        let connect = |_: &Exercise, _: &Acts, _: &Opening| {
            connected.set(connected.get() + 1);
            Err::<Scripted, _>("no owner answers".to_owned())
        };
        let mut printed = cell.as_bytes().to_vec();
        let caller = (own_euid(), (0, &host));
        let ended = covered_as(&cycle.var(), caller, connect, &mut printed);
        assert_eq!((ended, connected.get()), (exit, 0), "{event:?} {arm:?}");
        assert_eq!(
            String::from_utf8(printed).unwrap(),
            cell,
            "{event:?} {arm:?}"
        );
    }
}

/// The gated check's command hands a status 0 of the cell's check to the step with the words, the caller and
/// the buffer of that check, and each other status passes through.
#[test]
fn the_command_runs_the_step_behind_a_status_0_of_the_cell_s_check() {
    let source = include_str!("check.rs");
    let command = &source[source.find("\npub(crate) fn check_command(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    let cell = command
        .find("match commands::check_as(var, caller, (answers, calls), &mut clock_us, printed) {");
    let step = command.find("0 => super::covered::covered_as(var, caller, remote, printed),");
    let other = command.find("exit => exit,");
    assert!(cell < step && step < other && cell.is_some(), "{command}");
}
