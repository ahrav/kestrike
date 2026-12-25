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
        boundary: None,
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

    fn refused_as(&self) -> Option<&str> {
        self.call.refused_as()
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
    refused_as: Option<&'static str>,
}

impl Call for Scripted {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.asked.push(request);
        match self.asked.len() <= self.replies.len() {
            true => Ok(self.replies[self.asked.len() - 1].clone()),
            false => Err("no reply is scripted".to_owned()),
        }
    }

    fn refused_as(&self) -> Option<&str> {
        let last = self.asked.len().checked_sub(1)?;
        let refused = self.replies.get(last)?.replied == Replied::Refused;
        self.refused_as.filter(|_| refused)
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

/// Each covered key takes a fill and then a read. A fill refused as `Contended` with a missed read passes the
/// key. An acknowledged fill and a hit behind a refused fill each name the key and end the step with no further
/// request. Each other answer, and an answer under another session than the open record's, is an error. So is
/// a fill that the owner refuses with no status or as another one than `Contended`: an owner that lost the
/// invalidation and failed the fill for a device error, a pressure or a closed gate answers `Refused` as well.
#[test]
fn an_acknowledged_covered_fill_or_a_hit_behind_it_fails_the_step_and_other_answers_end_it() {
    let acts = acts();
    let open = cold(BEHIND);
    let keys = [(3, 1), (5, 1)];
    let stating = |session: u64, replied: &[Replied], refused_as| Scripted {
        replies: (replied.iter().cloned())
            .map(|replied| Reply { session, replied })
            .collect(),
        asked: Vec::new(),
        refused_as,
    };
    let under = |session: u64, replied: &[Replied]| stating(session, replied, Some("Contended"));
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

    let causes = [
        None,
        Some("DeviceError"),
        Some("StoragePressure"),
        Some("Closed"),
        Some("contended"),
    ];
    for cause in causes {
        let mut call = stating(BEHIND, &all, cause);
        let ended = admitted(&acts, &keys, &open, &mut call).unwrap_err();
        assert!(
            ended.starts_with("the owner refused the covered fill of key 3 as"),
            "{cause:?}: {ended}"
        );
        assert_eq!(call.asked.len(), 1, "{cause:?}");
    }
}

/// A refused reply states the owner's status in the member `refused_as`, and a reply with no such member
/// states none. The member beside another outcome than `refused` is no reply.
#[test]
fn a_refused_reply_carries_the_owner_s_status_and_no_other_outcome_does() {
    use super::super::cell::channel::stated_reply;
    let line = |outcome: &str, stated: &str| {
        format!(
            r#"{{"form":1,"id":7,"session":9,"outcome":"{outcome}","version":null,"at_us":null,"host_time":null,"bytes":null{stated}}}"#
        )
    };
    let refused = Reply {
        session: 9,
        replied: Replied::Refused,
    };
    let stated = r#","refused_as":"Contended""#;
    assert_eq!(
        stated_reply(&line("refused", stated), 7),
        Ok((refused.clone(), Some("Contended".to_owned())))
    );
    assert_eq!(stated_reply(&line("refused", ""), 7), Ok((refused, None)));
    for outcome in ["acked", "miss", "error", "mismatched", "foreign"] {
        assert!(stated_reply(&line(outcome, ""), 7).is_ok(), "{outcome}");
        assert!(
            stated_reply(&line(outcome, stated), 7).is_err(),
            "{outcome}"
        );
    }
    use super::ops::refused_as;
    use crate::net::{Status, UploadOutcome};
    assert_eq!(
        refused_as(UploadOutcome::Failed(Status::Contended)).map(|status| format!("{status:?}")),
        Some("Contended".to_owned())
    );
    assert_eq!(
        refused_as(UploadOutcome::Failed(Status::DeviceError)),
        Some(Status::DeviceError)
    );
    for other in [
        UploadOutcome::Published,
        UploadOutcome::NotStarted,
        UploadOutcome::Unknown,
    ] {
        assert_eq!(refused_as(other), None, "{other:?}");
    }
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

const KEYS: u64 = 12;
const WORKLOAD: &[u8] = include_bytes!("../cell/fixtures/workload.json");
const FIXTURE: &str = "src/storage/device/spdk/hardware_tests/cell/fixtures/workload.json";

type Plant = fn(&Cell);

struct Checked {
    exit: i32,
    result: Option<Value>,
    lines: usize,
    rows: Vec<Line>,
    acts: Acts,
    behind: u64,
}

fn tagged_result(text: &str) -> Option<Value> {
    let line = text.lines().find_map(|line| line.strip_prefix("RESULT "))?;
    serde_json::from_str(line).ok()
}

/// `whole_cycle` runs the exercise's cycle through the cell's own commands over the simulated disk: the gated
/// owner's tenure on the volume ahead with the cell's `fill`, the change, `plant`, and the gated owner's tenure
/// on the spare with the gated check's composition, the cell's `check` and then the step, under `arm`.
fn whole_cycle(plant: Plant, arm: Option<&str>) -> Option<Checked> {
    use std::collections::HashMap;
    use std::ffi::OsString;

    use super::super::cell::binding::Host;
    use super::super::cell::commands::{self, Var, own_euid};
    use super::super::cell::inputs::Reader;
    use super::super::cell::measure::{Stopped, clock_us};
    use super::check::{Witness, check_under};
    use super::owner_tests::Run;
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the commands need the host's PID namespace");
        return None;
    }
    let mut cell = Cell::sized(1 << 30);
    let exercise = Exercise {
        workload: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE),
        keys: KEYS,
        ..exercise(&cell.base, Event::Replace, Arm::Event)
    };
    let (acts, _) = exercise.loaded().unwrap();
    assert!(
        !invalidated(&acts).is_empty(),
        "premise: an invalidated key"
    );
    let counted = super::commands::counted(&acts);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut ahead, _) = rig(&arena);
    let run = Run {
        pattern: counted,
        keys: KEYS,
        ..Run::of(1)
    };
    let filling = || commands::filled(&exercise, commands::remote);
    let on = (&mut ahead, &mut Doubled::new());
    let (tenured, filled) = cell.commanded(on, (run, WORKLOAD), filling);
    assert_eq!(
        (tenured.open, &tenured.stopped, filled),
        (Opened::Cold, &Stopped::Clean, 0),
        "premise: {tenured:?}"
    );
    cell.handed_back();
    act(&mut cell).unwrap();
    plant(&cell);
    cell.presented(SPARE);

    let base = &cell.base;
    let mut words: HashMap<String, String> = [
        ("RUN", base.run.clone()),
        ("CYCLE", base.cycle.to_string()),
        ("DEVICE", base.device.to_str().unwrap().to_owned()),
        ("BYTES", base.bytes.to_string()),
        ("STATE", base.state.to_str().unwrap().to_owned()),
        ("LIMIT_S", base.limit_s.to_string()),
        ("WC_MANIFEST", "/etc/kestrike/wc.json".to_owned()),
        ("WORKLOAD", exercise.workload.to_str().unwrap().to_owned()),
        ("SEED", SEED.to_string()),
        ("KEYS", KEYS.to_string()),
        ("EVENT", "replace".to_owned()),
    ]
    .into_iter()
    .map(|(name, word)| (Reader::name(name), word))
    .collect();
    if let Some(arm) = arm {
        words.insert(Reader::name("ARM"), arm.to_owned());
    }
    let var = |name: &str| words.get(name).map(OsString::from);
    let checking = || {
        let caller = (own_euid(), (0, &host));
        let seams = (commands::answering, commands::remote);
        let cell = |var: Var<'_>, printed: &mut Vec<u8>, _: &Witness| match commands::check_as(
            var,
            caller,
            seams,
            &mut clock_us,
            printed,
        ) {
            0 => covered_as(var, caller, commands::remote, printed),
            exit => exit,
        };
        let mut out = Vec::new();
        let exit = check_under(&var, own_euid(), cell, &mut out);
        (exit, String::from_utf8(out).unwrap())
    };
    let (mut spare, _) = rig(&arena);
    let run = Run {
        pattern: counted,
        keys: KEYS,
        ..cell.on(SPARE, 2)
    };
    let on = (&mut spare, &mut Doubled::new());
    let (tenured, (exit, out)) = cell.commanded(on, (run, WORKLOAD), checking);
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let rows = Book::open(&base.state, &exercise.header()).unwrap();
    let behind = super::owner_tests::record(&cell.setup, "cell-open.2")["session"].as_u64();
    Some(Checked {
        exit,
        result: tagged_result(&out),
        lines: out.lines().filter(|line| !line.is_empty()).count(),
        rows: rows.unwrap().0.lines,
        acts,
        behind: behind.unwrap(),
    })
}

fn reason(checked: &Checked) -> (i32, Option<bool>, Option<&str>) {
    let result = checked.result.as_ref();
    (
        checked.exit,
        result.and_then(|result| result["ok"].as_bool()),
        result.and_then(|result| result["reason_code"].as_str()),
    )
}

/// The cycle through the cell's own commands passes: the check prints its two lines with `ok` true behind a
/// cold open, and the ledger's rows under the spare's session are the refills of the keys whose last act on
/// the volume ahead is a fill, one each. The step's fills at the covered versions leave no row.
#[test]
fn the_whole_cycle_passes_and_the_ledger_takes_the_refills_alone() {
    let Some(checked) = whole_cycle(|_| {}, None) else {
        return;
    };
    assert_eq!(checked.exit, 0);
    let result = checked.result.as_ref().expect("a RESULT line");
    assert_eq!(
        (
            result["ok"].as_bool(),
            result["open"].as_str(),
            checked.lines
        ),
        (Some(true), Some("cold"), 2),
        "{result}"
    );
    let acts = &checked.acts;
    let (ahead, behind): (Vec<&Line>, Vec<&Line>) =
        (checked.rows.iter()).partition(|line| line.session != checked.behind);
    assert_eq!(ahead.len(), acts.steps().count());
    let refilled: Vec<(Op, u64)> = behind.iter().map(|line| (line.op, line.key)).collect();
    let live: Vec<(Op, u64)> = (0..acts.keys)
        .filter(|&key| acts.fate(key) != Fate::Invalidated)
        .map(|key| (Op::Fill, key))
        .collect();
    assert_eq!(refilled, live);
}

/// The same cycle with one thing planted. With the generation record of the judged start removed, the check
/// reads `check:4`. With the coverage pages emptied behind the flip, the spare acknowledges a covered fill and
/// the check reads `check:covered-fill`. Under the control arm the same emptied pages leave the cell's result
/// standing: that arm sends no covered fill.
#[test]
fn the_whole_cycle_reads_rule_4_without_its_record_and_covered_fill_without_the_coverage() {
    let unrecorded: Plant = |cell| {
        std::fs::remove_file(cell.base.state.join("cell-generation.2")).unwrap();
    };
    let lost: Plant = |cell| assert!(emptied(cell) > 0, "premise: the pages held invalidations");
    let rows: [(Plant, Option<&str>, (bool, &str)); 3] = [
        (unrecorded, None, (false, "check:4")),
        (lost, Some("event"), (false, COVERED)),
        (lost, Some("control"), (true, "opened fresh")),
    ];
    for (plant, arm, (ok, code)) in rows {
        let Some(checked) = whole_cycle(plant, arm) else {
            return;
        };
        assert_eq!(
            reason(&checked),
            (0, Some(ok), Some(code)),
            "{arm:?}: {:?}",
            checked.result
        );
        assert_eq!(checked.lines, 2, "{arm:?}");
    }
}
