use std::ffi::OsString;

use serde_json::{Value, json};

use super::acts::{Kind, SPAN_US};
use super::owners_tests::OwnedDir;
use super::verdict::{RECORD, command, entered, judged};

const PACE: u64 = 250_000;
const RATE: u64 = 500_000;
const FIRST_US: u64 = 1_000_000_000;

pub(super) fn start(boot: &str, process: u64, open: &str) -> Value {
    let (records, compared) = match open {
        "first" => (0, 0),
        _ => (1_500_000u64, 4096u64),
    };
    let opened =
        json!({ "tenure": 1, "open": open, "records": records, "compared": compared, "wrong": 0 });
    json!({
        "line": "start",
        "form": 1,
        "run": "run-1",
        "boot": boot,
        "process": process,
        "commit": "0123456789abcdef0123456789abcdef01234567",
        "binary_sha256": "ab12",
        "serial": "S1",
        "started_by": "unit",
        "owners": 2,
        "pace": { "an_owner": PACE, "of_rate": RATE },
        "hugepages": { "total": 64, "free": 24, "an_end_keeps": 4, "ends_carried": 5 },
        "opened": [opened.clone(), opened],
    })
}

fn span(p99_us: u64) -> Value {
    json!({ "span_us": SPAN_US, "hits": PACE * 10, "p99_us": p99_us, "compared": PACE * 10, "wrong": 0 })
}

fn act(boot: &str, process: u64, at: usize) -> Value {
    let kind = Kind::ALL[at % 3];
    let at_us = FIRST_US + at as u64 * 30_000_000;
    let tenure = 1 + at as u64 / 2;
    let mut act = json!({
        "line": "act",
        "boot": boot,
        "process": process,
        "kind": kind.word(),
        "owner": at % 2,
        "at_us": at_us,
        "stopped": { "tenure": tenure, "hits": 1000, "last_hit_us": at_us + 40, "window_end_us": at_us + 50 },
        "serving": { "owner": 1 - at % 2, "ahead": span(200), "behind": span(200 + (at % 3) as u64) },
        "again": {
            "tenure": tenure + 1,
            "open": "warm",
            "records": 1_500_000,
            "first_hit_us": at_us + 1_200_000,
            "compared": 4096,
            "wrong": 0,
        },
    });
    if kind == Kind::End {
        act["cut"] = json!(1 + at);
    }
    act
}

pub(super) fn whole() -> Vec<Value> {
    let mut lines = Vec::new();
    for (boot, first, open) in [("boot-a", 1, "first"), ("boot-b", 3, "warm")] {
        for (process, open) in [(first, open), (first + 1, "warm")] {
            lines.push(start(boot, process, open));
            lines.extend((0..15).map(|at| act(boot, process, at)));
        }
        lines.push(
            json!({ "line": "kill", "boot": boot, "process": first + 1, "at_us": FIRST_US * 2 }),
        );
    }
    lines.push(start("boot-c", 5, "warm"));
    lines
}

pub(super) fn text(lines: &[Value]) -> Vec<u8> {
    let lines: Vec<String> = lines.iter().map(|line| format!("{line}\n")).collect();
    lines.concat().into_bytes()
}

fn found(judgement: &Value, criterion: &str) -> (String, String) {
    let criteria = judgement["criteria"].as_array().unwrap();
    let named = |one: &&Value| one["criterion"] == criterion;
    let one = criteria.iter().find(named).unwrap();
    let why = one["why"].as_str().unwrap_or("").to_owned();
    (one["verdict"].as_str().unwrap().to_owned(), why)
}

fn acts(lines: &[Value], kind: Kind) -> Vec<usize> {
    let of = |at: &usize| lines[*at]["line"] == "act" && lines[*at]["kind"] == kind.word();
    (0..lines.len()).filter(of).collect()
}

fn kills(lines: &[Value]) -> Vec<usize> {
    (0..lines.len())
        .filter(|at| lines[*at]["line"] == "kill")
        .collect()
}

type Plant = (&'static str, fn(&mut Vec<Value>), &'static str);
type Refused = (fn(&mut Vec<Value>), &'static str);

fn planted(plant: fn(&mut Vec<Value>)) -> Value {
    let mut lines = whole();
    plant(&mut lines);
    judged(&text(&lines)).unwrap()
}

fn held(plants: &[Plant], verdict: &str) {
    for (at, (criterion, plant, why)) in plants.iter().enumerate() {
        let judgement = planted(*plant);
        let (read, said) = found(&judgement, criterion);
        assert_eq!(read, verdict, "plant {at}, {criterion}: {judgement}");
        assert!(said.contains(why), "plant {at}, {criterion}: {said}");
        assert_eq!(judgement["verdict"], verdict, "plant {at}: {judgement}");
    }
}

#[test]
fn a_whole_record_passes_by_every_criterion() {
    let judgement = judged(&text(&whole())).unwrap();
    assert_eq!(judgement["verdict"], "pass", "{judgement}");
    for criterion in super::verdict::NAMES {
        assert_eq!(found(&judgement, criterion).0, "pass", "{criterion}");
    }
    let boots = judgement["boots"].as_array().unwrap();
    assert_eq!(boots.len(), 3);
    let thirty = json!({ "stop": 10, "end": 10, "loss": 10 });
    assert_eq!((&boots[0]["acts"], &boots[1]["acts"]), (&thirty, &thirty));
    assert_eq!(
        (&boots[1]["kill"], &boots[2]["kill"]),
        (&json!(true), &json!(false))
    );
    for (kind, ratio) in [(0, 1.0), (1, 201.0 / 200.0), (2, 202.0 / 200.0)] {
        let tail = &judgement["tail"][kind];
        assert_eq!(tail["acts"], 20, "{tail}");
        let upper = tail["upper"].as_f64().unwrap();
        assert!((upper - ratio).abs() < 1e-9, "{tail}");
    }
}

fn stops_half_at(lines: &mut [Value], p99_us: u64) {
    for at in acts(lines, Kind::Stop).into_iter().step_by(2) {
        lines[at]["serving"]["behind"]["p99_us"] = json!(p99_us);
    }
}

#[test]
fn each_criterion_has_a_record_that_fails_it() {
    let plants: [Plant; 15] = [
        (
            "acts",
            |lines| lines.insert(kills(lines)[0] + 1, act("boot-a", 2, 0)),
            "follows a kill in its boot",
        ),
        (
            "bytes",
            |lines| of(lines, Kind::Stop, 3)["serving"]["behind"]["wrong"] = json!(1),
            "the span behind the act: 1 wrong bodies of 2500000 compared",
        ),
        (
            "bytes",
            |lines| of(lines, Kind::Loss, 0)["again"]["wrong"] = json!(2),
            "the next tenure: 2 wrong bodies",
        ),
        (
            "bytes",
            |lines| lines[16]["opened"][1]["wrong"] = json!(1),
            "boot boot-a, process 2: the open of owner 1: 1 wrong bodies",
        ),
        (
            "window",
            |lines| {
                let at = acts(lines, Kind::Loss)[7];
                let end = lines[at]["stopped"]["window_end_us"].as_u64().unwrap();
                lines[at]["stopped"]["last_hit_us"] = json!(end + 1);
            },
            "a hit of the stopped owner ended 1 us past its window's end",
        ),
        (
            "tail",
            |lines| {
                for at in acts(lines, Kind::End) {
                    lines[at]["serving"]["behind"]["p99_us"] = json!(230);
                }
            },
            "the kind end: the upper bound of the p99 behind over ahead is 1.150",
        ),
        (
            "tail",
            |lines| stops_half_at(lines, 236),
            "the kind stop: the upper bound of the p99 behind over ahead is 1.12",
        ),
        (
            "again",
            |lines| {
                _ = of(lines, Kind::End, 4)
                    .as_object_mut()
                    .unwrap()
                    .remove("again")
            },
            "the range did not serve again",
        ),
        (
            "again",
            |lines| of(lines, Kind::Stop, 0)["again"]["open"] = json!("cold"),
            "the next tenure opened Cold with 1500000 records",
        ),
        (
            "again",
            |lines| of(lines, Kind::Stop, 0)["again"]["records"] = json!(0),
            "the next tenure opened Warm with 0 records",
        ),
        (
            "again",
            |lines| of(lines, Kind::Stop, 0)["again"]["tenure"] = json!(3),
            "tenure 3 follows tenure 1",
        ),
        (
            "ends",
            |lines| lines[0]["hugepages"]["ends_carried"] = json!(4),
            "process 1 holds 5 ends of a thread, and its huge pages carry 4",
        ),
        (
            "ends",
            |lines| lines[0]["hugepages"]["ends_carried"] = json!(7),
            "process 1 states more ends than its free huge pages carry",
        ),
        (
            "reopen",
            |lines| lines[33]["opened"][1]["open"] = json!("cold"),
            "behind the kill of boot boot-a, owner 1 opened Cold",
        ),
        (
            "reopen",
            |lines| lines[66]["opened"][0]["records"] = json!(0),
            "behind the kill of boot boot-b, owner 0 opened Warm with 0 records",
        ),
    ];
    held(&plants, "fail");
}

#[test]
fn each_criterion_has_a_record_that_shows_nothing_of_it_and_reads_no_evidence() {
    let plants: [Plant; 17] = [
        (
            "acts",
            |lines| _ = lines.remove(acts(lines, Kind::Stop)[0]),
            "boot boot-a holds 9 acts of the kind stop, under 10",
        ),
        (
            "acts",
            |lines| lines.truncate(33),
            "the record holds 1 boots of acts, under 2",
        ),
        (
            "acts",
            |lines| _ = lines.remove(kills(lines)[1]),
            "boot boot-b ends with no kill",
        ),
        (
            "bytes",
            |lines| of(lines, Kind::End, 2)["serving"]["ahead"]["compared"] = json!(0),
            "the span ahead of the act: no body was compared",
        ),
        (
            "bytes",
            |lines| lines[16]["opened"][0]["compared"] = json!(0),
            "the open of owner 0: no body was compared",
        ),
        (
            "bytes",
            |lines| of(lines, Kind::Loss, 1)["again"]["compared"] = json!(0),
            "the next tenure: no body was compared",
        ),
        (
            "window",
            |lines| {
                let stopped = &mut of(lines, Kind::Stop, 5)["stopped"];
                stopped.as_object_mut().unwrap().remove("window_end_us");
            },
            "shows no hit, no last hit or no window's end",
        ),
        (
            "window",
            |lines| of(lines, Kind::End, 5)["stopped"]["hits"] = json!(0),
            "shows no hit, no last hit or no window's end",
        ),
        (
            "tail",
            |lines| of(lines, Kind::Stop, 1)["serving"]["behind"]["span_us"] = json!(5_000_000),
            "the span behind the act is 5000000 us long",
        ),
        (
            "tail",
            |lines| lines[0]["pace"]["an_owner"] = json!(280_000),
            "the pace 280000 is outside 0.45 to 0.55 of the rate 500000",
        ),
        (
            "tail",
            |lines| of(lines, Kind::Stop, 1)["serving"]["ahead"]["hits"] = json!(2_249_999),
            "the span ahead of the act holds 2249999 hits, under 0.9 of the pace",
        ),
        (
            "tail",
            |lines| {
                let behind = &mut of(lines, Kind::Loss, 1)["serving"]["behind"];
                behind.as_object_mut().unwrap().remove("p99_us");
            },
            "a span holds no p99",
        ),
        (
            "again",
            |lines| {
                let again = &mut of(lines, Kind::Loss, 1)["again"];
                again.as_object_mut().unwrap().remove("first_hit_us");
            },
            "the next tenure shows no hit",
        ),
        (
            "ends",
            |lines| lines[49]["hugepages"]["an_end_keeps"] = json!(0),
            "boot boot-b, process 4 states no huge page that an end keeps",
        ),
        (
            "reopen",
            |lines| _ = lines.pop(),
            "no start follows the kill of boot boot-b",
        ),
        (
            "reopen",
            |lines| lines[66]["started_by"] = json!("hand"),
            "the start behind the kill of boot boot-b was made by hand",
        ),
        (
            "reopen",
            |lines| lines[33]["opened"][0]["compared"] = json!(0),
            "behind the kill of boot boot-a, owner 0 compared no body",
        ),
    ];
    held(&plants, "no evidence");
    for lines in [Vec::new(), vec![start("boot-a", 1, "first")]] {
        let judgement = judged(&text(&lines)).unwrap();
        assert_eq!(judgement["verdict"], "no evidence", "{judgement}");
        for criterion in super::verdict::NAMES {
            let read = found(&judgement, criterion).0;
            assert_eq!(read, "no evidence", "{criterion}: {judgement}");
        }
    }
}

fn lenient(strict: bool) {
    let judgement = planted(|lines| {
        let acts = lines.iter_mut().filter(|line| line["line"] == "act");
        for act in acts {
            act["serving"]["ahead"]["compared"] = json!(0);
            act["serving"]["behind"]["compared"] = json!(0);
            act["again"]["compared"] = json!(0);
        }
    });
    let failed = |one: &Value| one["verdict"] == "fail";
    let passes = match strict {
        true => judgement["verdict"] == "pass",
        false => !judgement["criteria"].as_array().unwrap().iter().any(failed),
    };
    assert!(
        !passes,
        "a record that compared no body passes: {judgement}"
    );
}

#[test]
fn a_record_whose_acts_compared_no_body_does_not_pass() {
    lenient(true);
}

#[test]
#[should_panic(expected = "a record that compared no body passes")]
fn negative_control_a_judge_that_passes_what_no_criterion_fails_takes_a_record_that_compared_no_body()
 {
    lenient(false);
}

fn by_mean(mean: bool) {
    let judgement = planted(|lines| stops_half_at(lines, 236));
    let stop = &judgement["tail"][0];
    let (read, upper) = (
        stop["mean"].as_f64().unwrap(),
        stop["upper"].as_f64().unwrap(),
    );
    assert!(
        (read - 1.08628).abs() < 1e-5 && (upper - 1.12253).abs() < 1e-5,
        "{stop}"
    );
    let refused = match mean {
        true => read > super::verdict::TAIL,
        false => found(&judgement, "tail").0 == "fail",
    };
    assert!(
        refused,
        "a kind whose bound is above the bar passes by its mean: {stop}"
    );
}

#[test]
fn a_kind_whose_mean_is_under_the_bar_fails_by_its_upper_bound() {
    by_mean(false);
}

#[test]
#[should_panic(expected = "a kind whose bound is above the bar passes by its mean")]
fn negative_control_a_tail_read_by_its_mean_passes_a_kind_whose_bound_is_above_the_bar() {
    by_mean(true);
}

fn of(lines: &mut [Value], kind: Kind, nth: usize) -> &mut Value {
    let at = acts(lines, kind)[nth];
    &mut lines[at]
}

struct Refusing;

impl std::io::Write for Refusing {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_command_exits_by_its_verdict_and_refuses_what_is_no_record() {
    let scratch = OwnedDir::new();
    let run = |name: &str, bytes: &[u8]| {
        let path = scratch.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let var = move |asked: &str| (asked == RECORD).then(|| OsString::from(&path));
        let mut out = Vec::new();
        let status = command(&var, &mut out);
        (status, String::from_utf8(out).unwrap())
    };
    let (status, out) = run("whole", &text(&whole()));
    let line: Value = serde_json::from_str(out.strip_suffix('\n').unwrap()).unwrap();
    assert_eq!((status, &line["verdict"]), (0, &json!("pass")));
    let mut wrong = whole();
    wrong[1]["serving"]["ahead"]["wrong"] = json!(1);
    let (status, out) = run("wrong", &text(&wrong));
    assert!(
        status == 1 && out.contains("\"verdict\":\"fail\""),
        "{status} {out}"
    );
    let (status, out) = run("short", &text(&whole()[..33]));
    assert!(
        status == 3 && out.contains("\"verdict\":\"no evidence\""),
        "{status} {out}"
    );
    let (status, out) = run("empty", b"");
    assert!(
        status == 3 && out.contains("\"verdict\":\"no evidence\""),
        "{status} {out}"
    );
    let mut torn = text(&whole());
    torn.pop();
    assert_eq!(run("torn", &torn), (2, String::new()));
    assert_eq!(run("other", b"{\"first\":2}\n"), (2, String::new()));
    let path = scratch.path().join("whole");
    let var = |asked: &str| (asked == RECORD).then(|| OsString::from(&path));
    assert_eq!(command(&var, &mut Refusing), 2);
    let mut out = Vec::new();
    assert_eq!(command(&|_| None, &mut out), 2);
    let absent = |_: &str| Some(scratch.path().join("absent").into_os_string());
    assert_eq!(command(&absent, &mut out), 2);
    assert!(out.is_empty());
}

#[test]
fn the_entry_takes_the_one_word_siblings_acts() {
    let words = |words: &[&str]| entered(words.iter().map(OsString::from));
    assert!(words(&["kestrike-measure", "siblings-acts"]));
    assert!(!words(&["kestrike-measure", "siblings"]));
    assert!(!words(&["kestrike-measure", "siblings-acts", "more"]));
    assert!(!words(&["kestrike-measure"]));
}

#[test]
fn a_record_outside_its_form_is_refused_by_its_line() {
    let refused = |plant: fn(&mut Vec<Value>)| {
        let mut lines = whole();
        plant(&mut lines);
        judged(&text(&lines)).unwrap_err()
    };
    let plants: [Refused; 13] = [
        (
            |lines| lines[1]["weather"] = json!("fine"),
            "line 2: weather: the key is unknown",
        ),
        (
            |lines| _ = lines[1].as_object_mut().unwrap().remove("serving"),
            "line 2: serving: the key is missing",
        ),
        (
            |lines| lines[1]["kind"] = json!("nap"),
            "line 2: kind: is no word of the record",
        ),
        (
            |lines| _ = lines[2].as_object_mut().unwrap().remove("cut"),
            "line 3: is an end with no cut",
        ),
        (
            |lines| lines[1]["cut"] = json!(1),
            "line 2: cut: stands on an act that is no end",
        ),
        (
            |lines| lines[1]["serving"]["owner"] = json!(0),
            "line 2: serving.owner: is the acted owner",
        ),
        (
            |lines| lines[17]["process"] = json!(1),
            "line 18: is of another process than the last start",
        ),
        (
            |lines| lines[16]["process"] = json!(3),
            "line 17: process 3 follows process 1",
        ),
        (
            |lines| lines.insert(33, lines[32].clone()),
            "line 34: is the process's second kill",
        ),
        (
            |lines| lines[66]["boot"] = json!("boot-a"),
            "the boot boot-a stands in two places",
        ),
        (
            |lines| lines[66]["run"] = json!("run-2"),
            "line 67: is of another run",
        ),
        (
            |lines| lines[0]["owners"] = json!(1),
            "line 1: owners: is not an integer from 2 to 4",
        ),
        (
            |lines| _ = lines.remove(0),
            "line 1: stands ahead of the first start",
        ),
    ];
    for (plant, why) in plants {
        assert_eq!(refused(plant), why);
    }
    let mut torn = text(&whole());
    torn.pop();
    assert_eq!(
        judged(&torn).unwrap_err(),
        "the record's last line has no end"
    );
    let twice = b"{\"line\":\"kill\",\"line\":\"kill\",\"boot\":\"b\",\"process\":1,\"at_us\":1}\n";
    let said = judged(twice).unwrap_err();
    assert!(
        said.starts_with("line 1: ") && said.ends_with("the key \"line\" repeats"),
        "{said}"
    );
}
