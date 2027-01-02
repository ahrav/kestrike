super::super::binding::head_form! {
use std::path::Path;

use serde_json::{Value, json};

use super::super::loads::{Answer, Ask, End, Flags, Load, Planned, Rows, Sealed, Tenure, clock, turns};
use super::super::loads_tape::{Road, Round, Section, taken as converted, written};
use super::super::loads_tests::{STORAGE_PRESSURE, answered};
use super::super::ops::{BLOCK, BLOCKS, Class, Compare, Op, Pool, key_bytes};
use super::super::owner::Shape;
use super::super::owner_tests::Scratch;
use super::super::peer::TTL_MS;
use super::super::phases::{PHASES, Plan as Phases};
use super::super::samples::{FILE_LIMIT, Samples};
use super::super::shipped::{Control, Report, uncheckpointed};
use super::super::tape::Tape;
use super::super::{measure_tests as measure, shipped_ebs_tests as volume, shipped_tests as drive};
use super::sealed::{Cell, Lived, Order, Played, READING, UNREAD, VOID, counted, played, targeted};
use super::{Judge, Turned, asked, logged, said, unattended};
use crate::bind::DeviceKind;
use crate::storage::CpuSet;

const KEYS: u64 = 64;
const RATE: u64 = 200;
const MOST: u32 = 4;
const SPAN_S: u64 = 3;
const GETS: u64 = 200_000;
const SECOND_NS: u64 = 1_000_000_000;
const STEP_NS: u64 = 50_000;
const SLOWS_NS: u64 = 40_000_000;

fn tape(kind: &str) -> Tape {
    Tape::parse(&tape_text(kind)).expect("the tape")
}

fn tape_text(kind: &str) -> String {
    let zeros = "0".repeat(64);
    let mut text = format!(
        "{{\"form\":1,\"kind\":\"{kind}\",\"seed\":7,\"workload_sha256\":\"{zeros}\"}}\n{{\"section\":\"load\",\"rows\":{KEYS}}}\n"
    );
    text.extend((0..KEYS).map(|key| format!("[null,\"fill\",{key},{},1]\n", key % 2)));
    let rows = RATE * (SPAN_S + 1);
    text += &format!("{{\"section\":\"open\",\"rows\":{rows},\"rate\":{RATE}}}\n");
    text.extend((0..rows).map(|row| {
        let key = match row % 10 {
            9 => KEYS + row / 10,
            _ => row * 7 % KEYS,
        };
        let due = row * 1_000_000 / RATE;
        format!("[{due},\"get\",{key},{},1]\n", key % 2)
    }));
    text += &format!("{{\"section\":\"saturation\",\"rows\":{KEYS}}}\n");
    text.extend((0..KEYS).map(|row| {
        let key = row * 11 % KEYS;
        format!("[null,\"get\",{key},{},1]\n", key % 2)
    }));
    text
}

fn phases(classes: &[Class]) -> Phases {
    Phases {
        shape: Shape {
            bytes: 1 << 30,
            keys: KEYS,
            classes: classes.to_vec(),
            concurrency: MOST,
            record: None,
            cpus: None,
        },
        run: "one".to_owned(),
        population: KEYS,
        rate: RATE,
        steady_s: 1,
        saturation_s: 1,
        restart_span_s: SPAN_S,
        refill_cap_s: 60,
        limit_us: u64::MAX,
        samples_limit: FILE_LIMIT,
        fills: None,
        full: false,
    }
}

fn targets(kind: &str) -> Vec<String> {
    let names = ["hit-latency-p50", "origin-load", "refill-time", "made-up"];
    names.map(|name| format!("{kind}.{name}")).to_vec()
}

fn lines(kind: &str) -> Vec<String> {
    let line = |(name, value): (&str, &str)| {
        format!(
            "MEASURE {{\"target\": \"{kind}.{name}\", \"value\": {value}, \"low\": 0, \"high\": 9}}"
        )
    };
    [("hit-latency-p50", "0.347"), ("origin-load", "1")]
        .map(line)
        .to_vec()
}

type Fault = fn(&mut Value);
type Words = (String, u32, Option<u64>, bool);

struct Scripted {
    fault: (u64, Fault),
    refused: Option<u64>,
    uncleared: bool,
    judge: Result<Vec<String>, String>,
    asked: Vec<Vec<Words>>,
    cleared_behind: Option<usize>,
    judged: Option<String>,
    restart_end: u64,
    ttl_ms: u32,
}

impl Scripted {
    fn new(fault: (u64, Fault)) -> Self {
        Self {
            fault,
            refused: None,
            uncleared: false,
            judge: Ok(lines("ebs")),
            asked: Vec::new(),
            cleared_behind: None,
            judged: None,
            restart_end: 3 * SECOND_NS,
            ttl_ms: TTL_MS,
        }
    }
}

fn whole(life: u64) -> Value {
    let phase = |name: &str| json!({"phase": name, "failed": null});
    let (start, names) = match life {
        1 => ("fresh", &PHASES[..3]),
        2 => ("warm", &PHASES[3..4]),
        _ => ("cold", &PHASES[4..]),
    };
    let phases: Vec<Value> = names.iter().map(|name| phase(name)).collect();
    json!({"start": start, "loaded": [0, 0], "phases": phases, "cut": null, "exit": 0})
}

fn one(get: bool, (begin, end): (u64, u64)) -> Round {
    let send = Planned {
        at: 0,
        class: 0,
        op: if get { Op::Get } else { Op::Fill },
        key: key_bytes(0),
        body: (0, 4_160),
        compare: Compare::Whole,
        behind: false,
        laid: true,
    };
    let answer = Answer {
        sent: begin,
        end,
        ..answered(&send, 0, 0)
    };
    Round {
        phase: 1,
        begin,
        sends: vec![send],
        answers: vec![answer],
    }
}

impl Cell for Scripted {
    fn live(&mut self, life: u64, asks: &[Ask<'_>]) -> Result<Lived, String> {
        let read = |ask: &Ask<'_>| {
            let Ask::Sealed(sealed) = ask else {
                panic!("{ask:?} is no phase of the sealed order");
            };
            let Sealed {
                name,
                most,
                span_ns,
                commanded,
                ..
            } = *sealed;
            (name.to_owned(), most, span_ns, commanded)
        };
        self.asked.push(asks.iter().map(read).collect());
        if self.refused == Some(life) {
            return Err("no life".to_owned());
        }
        let begin = life * SECOND_NS;
        let end = match life {
            2 => self.restart_end,
            _ => begin + 1_000,
        };
        Ok(Lived {
            tenure: Tenure {
                report: Err("scripted".to_owned()),
                phases: Vec::new(),
                cut: None,
            },
            rounds: vec![one(life == 2, (begin, end))],
            ahead: begin,
            command: Some(begin),
        })
    }

    fn uncheckpointed(&mut self) -> Result<(), String> {
        self.cleared_behind = Some(self.asked.len());
        let refused = || "the store refused".to_owned();
        (!self.uncleared).then_some(()).ok_or_else(refused)
    }

    fn stated(&self, life: u64, _: Tenure<Report>) -> Value {
        let mut record = whole(life);
        let (at, fault) = self.fault;
        if at == life {
            fault(&mut record);
        }
        record
    }

    fn judged(&mut self, text: &str) -> Result<Vec<String>, String> {
        self.judged = Some(text.to_owned());
        self.judge.clone()
    }
}

fn scripted(cell: &mut Scripted) -> Played {
    let (tape, classes) = (tape("ebs"), drive::CLASSES);
    let phases = phases(&classes);
    let order = Order::of(&phases, &tape, GETS, cell.ttl_ms).expect("the order");
    let to = ("one", FILE_LIMIT, &classes[..]);
    played(&order, to, (json!({"seed": 7}), &targets("ebs")), cell)
}

fn unfaulted(_: &mut Value) {}

#[test]
fn a_whole_order_states_each_target_by_the_judge_s_line_and_names_the_one_with_none() {
    let mut cell = Scripted::new((0, unfaulted));
    let records = scripted(&mut cell).records;
    let reading = records.last().expect("the reading");
    assert_eq!(
        (records.len(), &reading["failed"], &reading["exit"]),
        (4, &Value::Null, &json!(0))
    );
    assert_eq!(reading["counted"], json!({"seed": 7}));
    let measures = &reading["measures"];
    let hit = &measures["ebs.hit-latency-p50"];
    assert_eq!(
        [&hit["value"], &hit["low"], &hit["high"]],
        [&json!(0.347), &json!(0), &json!(9)]
    );
    let instants = |name: &str| measures[name]["instants"].as_str().expect("the instants");
    assert!(instants("ebs.hit-latency-p50").starts_with("steady, life 1: "));
    assert!(
        instants("ebs.origin-load")
            .starts_with("restart, life 2: from the instant of the owner's start")
    );
    for (name, why) in [
        ("ebs.refill-time", "measure-judge printed no line for it"),
        (
            "ebs.made-up",
            "the sealed order takes no instants for a measure of this name",
        ),
    ] {
        assert_eq!(measures[name], json!({"absent": UNREAD, "why": why}));
    }
    let text = cell.judged.expect("the judge read the samples");
    assert!(
        text.contains("{\"phase\":\"restart\",\"begin_us\":2000000,\"command_us\":2000000}"),
        "{text}"
    );

    for (judge, named) in [
        (
            Err("measure-judge exited 1".to_owned()),
            "the judge: measure-judge exited 1",
        ),
        (
            Ok(vec!["MEASURE {".to_owned()]),
            "a line of the judge does not read",
        ),
    ] {
        let mut cell = Scripted::new((0, unfaulted));
        cell.judge = judge;
        let records = scripted(&mut cell).records;
        let reading = records.last().expect("the reading");
        assert_eq!(
            (&reading["failed"], &reading["exit"]),
            (&json!(named), &json!(1))
        );
        let absent = json!({"absent": UNREAD, "why": named});
        assert_eq!(reading["measures"]["ebs.origin-load"], absent);
    }
}

#[test]
fn the_order_takes_its_words_its_spans_and_its_one_count_from_the_workload() {
    let mut cell = Scripted::new((0, unfaulted));
    scripted(&mut cell);
    let span = |seconds: u64| Some(seconds * SECOND_NS);
    let phase = |at: usize, span_ns, commanded| (PHASES[at].to_owned(), MOST, span_ns, commanded);
    let asked = [
        vec![
            phase(0, None, false),
            phase(1, None, false),
            phase(2, span(1), false),
        ],
        vec![phase(3, span(SPAN_S), true)],
        vec![phase(4, span(60), true)],
    ];
    assert_eq!(cell.asked, asked);

    let (tape, classes) = (tape("ebs"), drive::CLASSES);
    let refused = |change: fn(&mut Phases)| {
        let mut phases = phases(&classes);
        change(&mut phases);
        Order::of(&phases, &tape, GETS, TTL_MS).err()
    };
    assert_eq!(refused(|_| {}), None);
    assert!(
        refused(|phases| phases.steady_s = SPAN_S + 2).is_some(),
        "a tape shorter than steady"
    );
    assert!(
        refused(|phases| phases.restart_span_s = 0).is_some(),
        "a restart of no span"
    );
    assert!(
        refused(|phases| phases.full = true).is_some(),
        "a workload that fills its volume"
    );
}

const VALUE_RULES: &str = "verification/measurement/targets";

#[test]
fn the_record_of_what_counts_quotes_the_value_rules_and_holds_each_digest() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = |name: &str| {
        let path = top.join(VALUE_RULES).join(name);
        let read = std::fs::read_to_string(&path);
        read.unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    };
    let (rules, paired) = (text("value-rules.md"), text("value-rules-paired.md"));
    assert!(rules.contains(VOID) && rules.contains(READING));
    let tape = tape("ebs");
    let read = counted(
        tape.header(),
        &[1, 2, 3],
        [617_860, 637_860],
        ("tools", "targets"),
        json!({"program_sha256": "program"}),
        &top,
    );
    let read = read.expect("both files of value rules");
    let keys = json!({"tape": 617_860, "above": 20_000, "keys_max": 637_860});
    assert_eq!(read["keys"], keys);
    let digests = [
        &read["build"]["program_sha256"],
        &read["tools_sha256"],
        &read["targets_sha256"],
    ];
    assert_eq!(digests, ["program", "tools", "targets"]);
    assert_eq!(read["workload_sha256"], "0".repeat(64));
    assert_eq!(
        (&read["seed"], &read["seeds"]),
        (&json!(7), &json!([1, 2, 3]))
    );
    let sha256 = |text: &str| super::super::tools::sha256_of(text.as_bytes());
    assert_eq!(read["value_rules_sha256"], sha256(&rules));
    assert_eq!(read["value_rules_paired_sha256"], sha256(&paired));
    assert_eq!(
        (&read["void"], &read["reading"]),
        (&json!(VOID), &json!(READING))
    );
}

fn named(more: &[(&'static str, &str)]) -> Result<Option<Turned>, String> {
    let words = [
        ("OWNER", "product"),
        ("SINCE_TRIM_BYTES", "0"),
        ("PLAYS", "sealed:200000"),
    ];
    let words = words.iter().chain(more);
    let words: Vec<_> = words
        .map(|(name, word)| (*name, (*word).to_owned()))
        .collect();
    asked(&drive::words(&words))
}

const TARGETS: (&str, &str) = ("TARGETS", "/targets.json");
const ABOVE: (&str, &str) = ("KEYS_ABOVE", "0");

fn turned() -> Turned {
    let turned = named(&[TARGETS, ABOVE]).expect("the words read");
    turned.expect("the product's owner is named")
}

#[test]
fn a_targets_file_of_another_kind_or_with_an_id_twice_is_refused_ahead_of_the_first_life() {
    let read = |ids: &str| targeted(format!("{{\"targets\": [{ids}]}}").as_bytes(), "ebs");
    let (hit, fill) = (r#"{"id": "ebs.hit"}"#, r#"{"id": "ebs.fill"}"#);
    assert_eq!(
        read(&format!("{hit}, {fill}")).unwrap(),
        ["ebs.hit", "ebs.fill"]
    );
    let refused = |ids: &str| read(ids).expect_err("a refusal");
    assert!(refused(&format!("{hit}, {hit}")).contains("ebs.hit stands twice"));
    for other in [r#"{"id": "nvme.hit"}"#, r#"{"id": "ebsy.hit"}"#] {
        assert!(
            refused(other).contains("of another kind than ebs"),
            "{other}"
        );
    }
    for unread in ["", "{}"] {
        assert!(refused(unread).contains("no list of ids"), "{unread}");
    }
}

#[test]
fn the_word_of_the_sealed_order_stands_with_a_targets_file_and_the_whole_compare_alone() {
    let sealed = turned();
    assert_eq!(sealed.road, Some(Road::Sealed { gets: GETS }));
    assert_eq!(sealed.compare, Compare::Whole);
    let refused = |more: &[(&'static str, &str)]| named(more).err().expect("a refusal");
    assert!(refused(&[ABOVE]).starts_with("KESTRIKE_CELL_TARGETS: unset"));
    assert!(refused(&[TARGETS]).starts_with("KESTRIKE_CELL_KEYS_ABOVE: unset"));
    let beside = |name, word| refused(&[TARGETS, ABOVE, (name, word)]);
    assert!(beside("COMPARE", "edges").starts_with("KESTRIKE_CELL_COMPARE: edges: whole"));
    for (name, word) in [
        ("YOUNG_KEYS", "9"),
        ("ANSWERS", "/answers"),
        ("CHANGED_BYTE", "1"),
        ("OWNERS", "2"),
        ("PEER", "client"),
        ("WATCH", "second"),
        ("STEP", "3,4"),
        ("SENDS", "9"),
    ] {
        assert!(
            beside(name, word).starts_with(&format!("KESTRIKE_CELL_{name}: no word beside")),
            "{name}"
        );
    }
}

enum Ground {
    Drive(drive::Ground),
    Volume(volume::Ground),
}

struct Simulated {
    ground: Ground,
    load: Load,
    turned: Turned,
    text: String,
    late: bool,
}

impl Simulated {
    fn over(kind: DeviceKind, tape: &Tape, classes: &[Class]) -> Self {
        let largest = classes.iter().map(Class::staged).max().unwrap();
        let pool = Pool::drawn(7, largest, 4 * BLOCKS * BLOCK).expect("a pool");
        let (laid, gets) = (tape.load(), tape.saturation());
        let permitted = CpuSet::current().expect("the permitted processors");
        let permitted: Vec<usize> = permitted.cpus().collect();
        let own = permitted[std::process::id() as usize % permitted.len()];
        let recovery = CpuSet::from_cpus(&[own]).expect("one processor");
        let load = Load::new(
            laid,
            gets,
            classes.to_vec(),
            pool,
            Compare::Whole,
            SECOND_NS,
        );
        Self {
            ground: match kind {
                DeviceKind::Ebs => Ground::Volume(volume::ground_on(recovery)),
                _ => Ground::Drive(drive::ground_on(recovery, kind, 0)),
            },
            load: load.expect("a load"),
            turned: turned(),
            text: String::new(),
            late: false,
        }
    }
}

impl Cell for Simulated {
    fn live(&mut self, life: u64, asks: &[Ask<'_>]) -> Result<Lived, String> {
        let mut lived = match &mut self.ground {
            Ground::Drive(ground) => {
                ground.slows_ns = if self.late && life == 2 { SLOWS_NS } else { 0 };
                drive::lived_keeping(ground, life, &mut self.load, (asks, false), true)
            }
            Ground::Volume(ground) => {
                let loaded = (&mut self.load, asks, unattended());
                volume::lived_keeping(ground, loaded, None, true).0
            }
        };
        if let Ok(report) = &lived.tenure.report {
            logged(report, &mut lived.tenure.phases);
        }
        Ok(lived)
    }

    fn uncheckpointed(&mut self) -> Result<(), String> {
        match &self.ground {
            Ground::Drive(ground) => uncheckpointed(&ground.plan, (&ground.store, &ground.marks)),
            Ground::Volume(ground) => uncheckpointed(&ground.plan, (&ground.store, &ground.marks)),
        }
    }

    fn stated(&self, life: u64, tenure: Tenure<Report>) -> Value {
        said(&self.turned, (life, None, drive::BOOT), tenure)
    }

    fn judged(&mut self, text: &str) -> Result<Vec<String>, String> {
        self.text = text.to_owned();
        Ok(Vec::new())
    }
}

struct Taken {
    intended: u64,
    start: u64,
    end: u64,
    op: String,
    key: u64,
    outcome: String,
}

fn taken(text: &str, phase: &str) -> (Value, Vec<Taken>) {
    let mut lines = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let opening = lines
        .find(|line| line["phase"] == phase)
        .expect("the phase's opening line");
    let row = |row: Value| {
        let of = |at: usize| row[at].as_u64().unwrap();
        let word = |at: usize| row[at].as_str().unwrap().to_owned();
        Taken {
            intended: of(0),
            start: of(1),
            end: of(2),
            op: word(3),
            key: of(4),
            outcome: word(6),
        }
    };
    let mut rows: Vec<Taken> = lines.take_while(Value::is_array).map(row).collect();
    rows.sort_by_key(|row| (row.start, row.key));
    (opening, rows)
}

fn at_once(rows: &[Taken]) -> usize {
    let held = |at: &Taken| {
        let stands = |row: &&Taken| row.start <= at.start && at.start < row.end;
        rows.iter().filter(stands).count()
    };
    rows.iter().take(2_000).map(held).max().unwrap_or(0)
}

/// `replays` returns how many gets of the tape `rows` holds, and how many of their misses have no fill. It does not show that
/// the peer had no place for such a fill: the rows do not say when the peer took a place back. The peer's own cases hold
/// that a fill starts in a free place ahead of its phase's end.
fn replays(
    tape: &Tape,
    rows: &[Taken],
    (from, count, slack): (u64, usize, usize),
) -> (usize, usize) {
    let mut gets: Vec<&Taken> = rows.iter().filter(|row| row.op == "get").collect();
    gets.sort_by_key(|get| get.intended);
    let read: Vec<(u64, u64)> = gets
        .iter()
        .map(|get| (get.intended - from, get.key))
        .collect();
    assert!(
        (count - slack..=count).contains(&read.len()),
        "{} gets of {count}",
        read.len()
    );
    let taped = tape.open()[..read.len()].iter();
    let taped: Vec<_> = taped
        .map(|row| (row.offset_us.unwrap(), row.request.key))
        .collect();
    assert_eq!(read, taped);
    assert!(
        gets.is_sorted_by_key(|get| get.start),
        "the gets begin in the tape's order"
    );
    let mut unfilled = 0;
    for get in gets {
        let fills = rows
            .iter()
            .filter(|row| row.op == "fill" && row.key == get.key);
        let fills: Vec<_> = fills
            .map(|fill| (fill.intended, fill.start >= get.end))
            .collect();
        let asked = match get.outcome.as_str() {
            "miss" if fills.is_empty() => {
                unfilled += 1;
                continue;
            }
            "miss" => vec![(get.intended, true)],
            _ => Vec::new(),
        };
        assert_eq!(fills, asked, "key {}", get.key);
    }
    (read.len(), unfilled)
}

fn ordered(kind: DeviceKind, late: bool) -> (Tape, Simulated, Played) {
    let (tape, classes) = (
        tape(kind.name()),
        match kind {
            DeviceKind::Ebs => [16_000, 253_824].map(|body| Class { metadata: 64, body }),
            _ => drive::CLASSES,
        },
    );
    let phases = phases(&classes);
    let order = Order::of(&phases, &tape, GETS, TTL_MS).expect("the order");
    let mut cell = Simulated::over(kind, &tape, &classes);
    cell.late = late;
    let to = ("one", FILE_LIMIT, &classes[..]);
    let read = played(&order, to, (json!({}), &targets(kind.name())), &mut cell);
    (tape, cell, read)
}

fn plays_whole(kind: DeviceKind) {
    let _turns = turns::begin(STEP_NS);
    let _supplied = crate::storage::device::assume_supplies(kind);
    let (tape, mut cell, read) = ordered(kind, false);
    let lives = &read.records;
    assert_eq!(
        lives.last().unwrap()["failed"],
        Value::Null,
        "{lives:?}"
    );
    let kept = KEYS + RATE / 10;
    let starts = [("fresh", 0), ("warm", kept), ("cold", 0)];
    for (life, (start, loaded)) in lives.iter().zip(starts) {
        assert_eq!(
            (&life["start"], &life["loaded"]),
            (&json!(start), &json!([loaded, loaded]))
        );
    }
    if matches!(kind, DeviceKind::Ebs) {
        let journal = &lives[1]["journal"][0];
        assert_eq!(
            journal["begin"]["open"], false,
            "the restart waits for no journal"
        );
    }
    let span = &lives[0]["phases"][2]["span"];
    assert!(span["left_out"].as_u64().is_some_and(|left| left > 0));
    assert_eq!(span["overdue"], 0, "a closed phase has no due get");
    let published = read.samples.expect("the samples");
    assert_eq!(
        published.text(),
        cell.text,
        "the judge reads the file that is published"
    );

    let us = |opening: &Value, name: &str| opening[name].as_u64().unwrap();
    let phase = |name: &str| {
        let (opening, rows) = taken(&cell.text, name);
        assert!(
            at_once(&rows) <= MOST as usize,
            "{name}: {}",
            at_once(&rows)
        );
        (opening, rows)
    };
    for name in ["load", "refill"] {
        let (_, rows) = phase(name);
        assert!(
            rows.iter().map(|row| row.key).eq(0..KEYS),
            "{name}: one fill a key in its order"
        );
        assert!(rows.iter().all(|row| row.outcome == "acked"), "{name}");
        assert_eq!(at_once(&rows), MOST as usize, "{name}");
    }
    let (opening, rows) = phase("steady");
    let (_, unfilled) = replays(&tape, &rows, (us(&opening, "begin_us"), RATE as usize, 0));
    assert_eq!(unfilled, 0, "a phase with no span fills each miss");
    let (opening, rows) = phase("saturation");
    let mut cycle = (0..).map(|row| row % KEYS * 11 % KEYS);
    for together in rows.chunk_by(|row, next| row.start == next.start) {
        let mut taped: Vec<u64> = cycle.by_ref().take(together.len()).collect();
        taped.sort_unstable();
        assert!(
            together.iter().map(|row| row.key).eq(taped),
            "the gets begin in the tape's order"
        );
    }
    let span = opening["begin_us"].as_u64().unwrap() + 1_000_000;
    let behind = rows.iter().filter(|row| row.start > span).count();
    assert!(
        rows.len() as u64 > KEYS && behind <= MOST as usize,
        "{behind} gets behind the span"
    );
    let (opening, rows) = phase("restart");
    let command = us(&opening, "command_us");
    assert!(us(&opening, "begin_us") <= command);
    let second = RATE as usize;
    let planned = second * SPAN_S as usize;
    let (sent, unfilled) = replays(&tape, &rows, (command, planned, second));
    // The span's end cuts a fill that waits behind its miss as it cuts a get, and the record counts both.
    assert_eq!(
        lives[1]["phases"][0]["span"]["left_out"],
        planned - sent + unfilled
    );
    let missed = rows.iter().filter(|row| row.outcome == "miss");
    assert!(missed.map(|row| row.key).eq(kept..KEYS + sent as u64 / 10));
    assert!(us(&taken(&cell.text, "refill").0, "command_us") > command);

    cell.uncheckpointed()
        .expect("the third life's stop named a checkpoint");
    assert!(cell.uncheckpointed().is_err(), "a record that names none");
    let steady = Sealed {
        name: "steady",
        rows: Rows::Open(&tape.open()[..RATE as usize]),
        most: MOST,
        span_ns: None,
        commanded: false,
        patience_ns: 0,
    };
    let lived = cell.live(4, &[Ask::Sealed(steady)]).expect("a cold life");
    let round = &lived.rounds[0];
    let sent: Vec<_> = round.sends.iter().zip(&round.answers).collect();
    let pairs = || {
        sent.chunks(2).map(|pair| {
            let [(get, answer), (fill, stored)] = pair else {
                panic!("a get stands ahead of its fill");
            };
            assert_eq!((get.op, fill.op, fill.key), (Op::Get, Op::Fill, get.key));
            (get.key, *answer, *stored)
        })
    };
    let mut filled = std::collections::BTreeMap::new();
    for (key, answer, stored) in pairs().filter(|(.., stored)| stored.end_kind != End::Unsent) {
        assert!(answer.end_kind.missed(), "a lost key: {answer:?}");
        assert_eq!(stored.end_kind, End::Stored, "one fill follows the miss");
        assert!(stored.sent >= answer.end);
        assert_eq!(
            filled.insert(key, (stored.sent, stored.end)),
            None,
            "one fill a key"
        );
    }
    // Two gets of one key can be out together where the host stands still between them. Then the later one can miss as well,
    // the peer sends one fill for both, and the load cuts the life by the fill that the peer left out. A get that went behind
    // that fill's end hits, and none hits ahead of the fill.
    let mut behind = 0;
    let mut covered = None;
    for (at, (key, answer, stored)) in pairs().enumerate() {
        if stored.end_kind != End::Unsent {
            continue;
        }
        let (sent, end) = filled.get(&key).expect("the key's one fill");
        let beside = answer.sent <= *end;
        let missed = answer.end_kind.missed();
        assert!(
            answer.end_kind == End::Hit && answer.end >= *sent || beside && missed,
            "beside the key's fill, sent at {sent} and ended at {end}: {answer:?}"
        );
        if missed && covered.is_none() {
            covered = Some(format!("steady: the peer left send {} out", 2 * at + 1));
        }
        behind += usize::from(!beside);
    }
    assert_eq!(lived.tenure.cut, covered);
    assert!(behind > 0, "no get went behind its key's fill");
    assert!(
        filled.len() > KEYS as usize,
        "laid keys and new ones were lost"
    );
}

#[test]
fn a_restart_whose_owner_takes_40_ms_a_turn_fails_by_the_rows_that_had_not_begun() {
    let _turns = turns::begin(STEP_NS);
    let _supplied = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (_, _, read) = ordered(DeviceKind::Nvme, true);
    let failed = read.records.last().unwrap()["failed"].as_str();
    let failed = failed.expect("a late load fails the order");
    assert!(
        failed.starts_with("restart: ") && failed.ends_with(" had not begun"),
        "{failed}"
    );
    assert_eq!(read.records.len(), 3, "two lives and the reading");
}

#[test]
fn a_thread_outside_a_scene_reads_the_host_s_monotonic_clock() {
    let host = || crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC).expect("a reading");
    let stamped = || {
        let control = Control::default();
        control.commanded();
        control.command().expect("the command's instant")
    };
    let read = || [host(), clock().expect("a reading"), stamped(), host()];
    assert!(read().is_sorted());
    let _turns = turns::begin(STEP_NS);
    let beside = std::thread::scope(|threads| threads.spawn(read).join().expect("the thread"));
    assert!(beside.is_sorted(), "{beside:?}");
    assert!(stamped() < beside[0], "the thread of the scene reads the scene's clock");
}

/// A peer's thread that gets no processor between a get's whole answer and its receipt leaves the owner with no receipt
/// for longer than the owner sends that answer again. The owner of a scene keeps the scene's clock, which stands with that
/// thread, so it ends no get that its client counts as a hit, and the order runs whole. The peer's thread stands until the
/// owner has looked at its clock through a stretch of the host's time. That stretch is longer than all tries of one answer
/// where the owner polls without a break. A pause inside a turn can count for less.
#[test]
fn the_owner_of_a_scene_ends_no_get_whose_client_stands_still_ahead_of_its_receipt() {
    // 50 tries and the end behind the last, each due at most 16 ms behind the one ahead of it and met at a look at most
    // one gap later.
    const TRIES: std::time::Duration = std::time::Duration::from_millis(51 * 32);
    for kind in [DeviceKind::Nvme, DeviceKind::Ebs] {
        let _turns = turns::begin(STEP_NS);
        turns::plant(TRIES);
        let _supplied = crate::storage::device::assume_supplies(kind);
        let (_, _, read) = ordered(kind, false);
        let stood = turns::stood();
        assert!(
            stood.is_some_and(|(through, met)| met && through >= TRIES),
            "premise: {kind:?}: the owner looked at its clock through {TRIES:?} of the host's time beside a peer's thread \
             that stood: {stood:?}"
        );
        // A red shows that the two counts of a phase differ. It does not say how the get ended.
        let lives = &read.records;
        let phases = lives.iter().filter_map(|life| life["phases"].as_array()).flatten();
        let phases: Vec<&Value> = phases.collect();
        let counted = |phase: &&Value| {
            ["client", "owner"].map(|side| phase["turned_away"][side].as_u64())
        };
        let counts: Vec<_> = phases.iter().map(counted).collect();
        assert!(
            !counts.is_empty() && counts.iter().flatten().all(Option::is_some),
            "{kind:?}: the phases that were judged, each by two numbers: {counts:?} in {lives:?}"
        );
        let members = ["phase", "failed", "turned_away", "refused", "owner_refused"];
        let apart: Vec<_> = (phases.iter().zip(&counts))
            .filter(|(_, [client, owner])| client != owner)
            .map(|(phase, _)| members.map(|member| format!("{member}: {}", phase[member])))
            .collect();
        assert!(
            apart.is_empty(),
            "{kind:?}: the phases in which the owner counts other refusals than the client: {apart:#?} in {lives:?}"
        );
        assert_eq!(
            lives.last().unwrap()["failed"],
            Value::Null,
            "{kind:?}: {lives:?}"
        );
    }
}

#[test]
fn the_sealed_order_runs_whole_on_a_simulated_nvme_drive() {
    plays_whole(DeviceKind::Nvme);
}

#[test]
fn the_sealed_order_runs_whole_on_a_simulated_rotating_volume() {
    plays_whole(DeviceKind::Hdd);
}

#[test]
fn the_sealed_order_runs_whole_on_a_simulated_volume_under_reservations() {
    plays_whole(DeviceKind::Ebs);
}

#[test]
fn the_conversion_writes_each_row_of_the_samples_file_that_the_judge_s_cases_read() {
    let golden = include_str!("../../../../../../../../kestrike-tools/tests/measure/samples.jsonl");
    let tape = include_str!("../../../../../../../../kestrike-tools/tests/measure/tape.jsonl");
    let tape = Tape::parse(tape).expect("the golden tape");
    let ns = |value: &Value| value.as_u64().expect("microseconds") * 1_000;
    let (mut sections, mut rounds): (Vec<Section>, Vec<Round>) = (Vec::new(), Vec::new());
    for line in golden.lines().skip(1) {
        let line: Value = serde_json::from_str(line).expect("a line of the file");
        if let Some(row) = line.as_array() {
            let round = rounds.last_mut().expect("a phase stands open");
            let (mut round_of_one, key) =
                (one(row[3] == "get", (ns(&row[1]), ns(&row[2]))), &row[4]);
            let (mut send, mut answer) =
                (round_of_one.sends.remove(0), round_of_one.answers.remove(0));
            send.key = key_bytes(key.as_u64().expect("a key"));
            send.at = ns(&row[0]) - round.begin;
            answer.end_kind = match row[6].as_str().expect("an outcome") {
                "hit" => End::Hit,
                "acked" => End::Stored,
                "miss" => End::Miss,
                "refused" => End::Refused(STORAGE_PRESSURE),
                _ => End::Unanswered,
            };
            round.sends.push(send);
            round.answers.push(answer);
        } else if let Some(end) = line.get("end_us") {
            let begin = rounds.last().expect("a phase stands open").begin;
            sections.last_mut().expect("a phase stands open").until = Some(ns(end) - begin);
        } else {
            let at = sections.len();
            let command = line.get("command_us").map(ns);
            sections.push(Section {
                name: PHASES[at],
                due: matches!(PHASES[at], "steady" | "restart"),
                command: command.map(|command| (ns(&line["begin_us"]), command)),
                until: None,
            });
            rounds.push(Round {
                phase: at as u32 + 1,
                begin: command.unwrap_or_else(|| ns(&line["begin_us"])),
                sends: Vec::new(),
                answers: Vec::new(),
            });
        }
    }
    let classes = [Class {
        metadata: 64,
        body: 1 << 20,
    }];
    let mut samples = Samples::bounded(FILE_LIMIT);
    let headed = samples.header(tape.header(), "made-run-1");
    assert!(headed.is_ok());
    let writes = written(&rounds).expect("the writes");
    converted(&mut samples, &sections, (&classes, &writes), &rounds).expect("the rows");
    let phases = |text: &str| -> Vec<Vec<String>> {
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let mut phases: Vec<_> = lines
            .split_inclusive(|line| line.contains("end_us"))
            .map(<[_]>::to_vec)
            .collect();
        phases.iter_mut().for_each(|phase| phase.sort_unstable());
        phases
    };
    assert_eq!(sections.len(), PHASES.len());
    assert_eq!(phases(samples.text()), phases(golden));
}

#[test]
fn a_life_short_of_the_order_fails_the_run_by_the_phase_s_name_and_no_measure_is_stated() {
    let faults: [(u64, Fault, &str, usize); 12] = [
        (
            1,
            |life| drop(life["phases"].as_array_mut().unwrap().remove(1)),
            "steady: the phase is missing",
            1,
        ),
        (
            1,
            |life| life["phases"].as_array_mut().unwrap().truncate(2),
            "saturation: the phase is missing",
            1,
        ),
        (
            1,
            |life| life["phases"][0]["failed"] = "refused".into(),
            "load: refused",
            1,
        ),
        (
            1,
            |life| (life["exit"], life["cut"]) = (1.into(), "unclean".into()),
            "restart: unclean",
            1,
        ),
        (
            2,
            |life| life["start"] = "cold".into(),
            "restart: the owner started cold, and the order asks warm",
            2,
        ),
        (
            2,
            |life| life["phases"][0]["failed"] = "late".into(),
            "restart: late",
            2,
        ),
        (
            2,
            |life| (life["exit"], life["cut"]) = (1.into(), "unclean".into()),
            "refill: unclean",
            2,
        ),
        (
            3,
            |life| life["start"] = "warm".into(),
            "refill: the owner started warm, and the order asks cold",
            3,
        ),
        (
            3,
            |life| life["loaded"] = json!([0, 5]),
            "refill: a cold owner holds and loads no object, and this one reads [0,5]",
            3,
        ),
        (
            3,
            |life| life["loaded"] = Value::Null,
            "refill: a cold owner holds and loads no object",
            3,
        ),
        (
            3,
            |life| life["phases"] = json!([]),
            "refill: the phase is missing",
            3,
        ),
        (3, |life| life["exit"] = 1.into(), "refill: ", 3),
    ];
    for (life, fault, named, lives) in faults {
        let mut cell = Scripted::new((life, fault));
        let records = scripted(&mut cell).records;
        let reading = records.last().expect("the reading");
        let failed = reading["failed"].as_str().expect("the fault's name");
        assert!(failed.starts_with(named), "{failed} for {named}");
        assert_eq!(
            (&reading["exit"], records.len()),
            (&json!(1), lives + 1),
            "{named}"
        );
        assert_eq!((cell.asked.len(), &cell.judged), (lives, &None), "{named}");
        for target in targets("ebs") {
            let absent = json!({"absent": UNREAD, "why": failed});
            assert_eq!(reading["measures"][&target], absent, "{named}");
        }
    }
}

/// The record says that the checkpoint's name was cleared where the clearing ended well, also where the cold life then never ran.
#[test]
fn a_life_that_never_ran_and_a_name_that_stays_fail_the_run_by_the_phase_that_needs_them() {
    let cleared = |records: &[Value]| records.last().unwrap()["cold_start"]["by"].is_string();
    for (life, named) in [
        (1, "load: no life"),
        (2, "restart: no life"),
        (3, "refill: no life"),
    ] {
        let mut cell = Scripted::new((0, unfaulted));
        cell.refused = Some(life);
        let records = scripted(&mut cell).records;
        assert_eq!(records.last().unwrap()["failed"], named);
        assert_eq!(cleared(&records), life == 3, "{named}");
    }
    let mut cell = Scripted::new((0, unfaulted));
    cell.uncleared = true;
    let records = scripted(&mut cell).records;
    let named = "refill: the checkpoint's name stays: the store refused";
    assert_eq!(records.last().unwrap()["failed"], named);
    assert!(!cleared(&records), "{named}");
    assert_eq!((cell.asked.len(), cell.cleared_behind), (2, Some(2)));
}

#[test]
fn a_restart_that_outlives_its_first_key_is_no_restart() {
    for (ttl_ms, life_s) in [(TTL_MS, 3_600), (21_600_000, 21_600)] {
        let life = life_s * SECOND_NS;
        for (end, failed) in [(life - 1, false), (life, true)] {
            let mut cell = Scripted::new((0, unfaulted));
            (cell.restart_end, cell.ttl_ms) = (SECOND_NS + end, ttl_ms);
            let records = scripted(&mut cell).records;
            let read = &records.last().unwrap()["failed"];
            let named = read
                .as_str()
                .is_some_and(|read| read.starts_with("restart: the first key laid"));
            assert_eq!(named, failed, "{read}");
        }
    }
}

fn judge_on(scratch: &Scratch, top: &Path) -> Judge {
    let state = scratch.path();
    let made = include_str!("../fixtures/workload.json");
    let mut workload: Value = serde_json::from_str(made).expect("the made workload");
    workload["kind"] = json!("ebs");
    workload["seeds"] = json!([1, 2, 3, 4, 5]);
    let targets = state.join("targets.json");
    std::fs::write(state.join("workload.json"), workload.to_string()).expect("the workload");
    std::fs::write(&targets, r#"{"targets": [{"id": "ebs.origin-load"}]}"#).expect("the targets");
    let mut words = measure::with_shell(measure::variables(state), scratch);
    words.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
    for (name, path) in [("TARGETS", targets.as_path()), ("TOP", top)] {
        let path = path.to_str().expect("a path of text").to_owned();
        words.insert(format!("KESTRIKE_CELL_{name}"), path);
    }
    let var = |name: &str| words.get(name).map(Into::into);
    Judge::of(&var, state, u64::MAX).expect("the judge")
}

#[test]
fn what_counts_is_read_from_the_run_s_files_and_refused_without_either_file_of_value_rules() {
    let scratch = Scratch::new();
    let top = scratch.path().join("checkout");
    let judge = judge_on(&scratch, &top);
    let workload = std::fs::read(scratch.path().join("workload.json")).expect("the workload");
    let digest = super::super::tools::sha256_of(&workload);
    let zeros = "0".repeat(64);
    let text = tape_text("ebs");
    let tape = Tape::parse(&text.replace(&zeros, &digest)).expect("the tape");
    let read = || judge.counted(tape.header(), &turned(), [84, 84]);
    let rules = top.join(VALUE_RULES);
    std::fs::create_dir_all(&rules).expect("the directory of the rules");
    for (name, text) in [("value-rules.md", "abc"), ("value-rules-paired.md", "")] {
        let path = rules.join(name);
        let missing = format!("KESTRIKE_CELL_TOP: {}: NotFound", path.display());
        assert_eq!(read(), Err(missing));
        std::fs::write(&path, text).expect("a file of value rules");
    }
    let counted = read().expect("what counts");
    let sha256_of_abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let sha256_of_nothing = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    assert_eq!(counted["value_rules_sha256"], sha256_of_abc);
    assert_eq!(counted["value_rules_paired_sha256"], sha256_of_nothing);
    assert_eq!(counted["workload_sha256"], digest);
    assert_eq!(counted["seeds"], json!([1, 2, 3, 4, 5]));
    let program = counted["build"]["program_sha256"].as_str();
    assert_eq!(program.map(str::len), Some(64));
    let another = Tape::parse(&text).expect("the tape");
    let refused = judge.counted(another.header(), &turned(), [84, 84]);
    assert_eq!(
        refused,
        Err("the workload file is another one than the tape's".to_owned())
    );
}

#[test]
fn the_judge_runs_the_pinned_tools_on_the_samples_under_the_run_s_workload() {
    let scratch = Scratch::new();
    let state = scratch.path();
    let line = lines("ebs").remove(1);
    let inputs = measure::inputs(state);
    measure::stand_in(
        &inputs,
        &format!("[ \"$(cat \"$6\")\" = \"the samples\" ] || exit 7\necho '{line}'"),
    );
    let judge = judge_on(&scratch, &inputs.top);
    assert_eq!(judge.ids, ["ebs.origin-load"]);
    assert_eq!(judge.lines("the samples"), Ok(vec![line]));
    let failed = judge.lines("other samples");
    assert_eq!(failed, Err("measure-judge exited 7".to_owned()));
    let ran = measure::invocations(&state.join("words"));
    let ran: Vec<&str> = ran[0].iter().map(String::as_str).collect();
    let workload = state.join("workload.json");
    let workload = workload.to_str().expect("a path of text");
    assert_eq!(
        ran[..4],
        ["measure-judge", "samples", "--workload", workload]
    );
    assert_eq!([ran[4], ran[6]], ["--samples", "--targets"]);
}
}
