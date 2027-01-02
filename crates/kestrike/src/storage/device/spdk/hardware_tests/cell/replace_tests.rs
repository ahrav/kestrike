use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;

use serde_json::{Value, json};

use super::channel::{Call, Replied, Reply};
use super::exercise::{
    Ended, Exercise, Scene, end_record, fill, judged_under, open_record, record_name, start_record,
    tenure_record,
};
use super::exercise_tests::base;
use super::inputs::Base;
use super::ledger::{Book, Header};
use super::measure::{Device, UNSTOPPED};
use super::ops::{Op, Request};
use super::owner::{OpenRecord, Opened};
use super::owner_tests::Scratch;
use super::pattern::{Fate, Pattern};
use super::record::{Binding, IDENTITY, identity};
use super::replace::{
    Change, GENERATION, Held, Intent, Report, Side, change_record, changed, intended, recorded,
    ruled, slotted, unfinished, witnessed,
};
use super::rules::{Arm, Composition, Event, Opening};
use super::rules_tests::{KEYS, SEED, pattern};
use super::state;

pub(super) const A: &str = "vol0a";
pub(super) const B: &str = "vol0b";
pub(super) const VOLUME_A: &str = "vol-0a";
pub(super) const VOLUME_B: &str = "vol-0b";
pub(super) const BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000002";
const NODE: &str = "nvme1n1";
const LABEL: &str = "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
const PREFIX: &str = "KESTRIKE_CELL_EVENT: replace: ";

pub(super) fn session(generation: u64, attempts: u32) -> u64 {
    (generation << 32) + 2 * u64::from(attempts)
}

pub(super) fn open_of(open: Opened, tenure: Option<(u64, u32)>) -> OpenRecord {
    OpenRecord {
        open,
        reason_code: if open == Opened::Refused {
            "store"
        } else {
            "Open"
        }
        .to_owned(),
        reason: None,
        stop: None,
        generation: tenure.map(|(generation, _)| generation),
        session: tenure.map(|(generation, attempts)| session(generation, attempts)),
        owner_file: open == Opened::Warm,
        fallback: false,
        unproven: false,
        cut: None,
    }
}

pub(super) fn publish(dir: &Path, name: &str, line: &str) {
    state::publish(dir, name, line.as_bytes()).unwrap();
}

pub(super) fn started(
    dir: &Path,
    base: &Base,
    ordinal: u64,
    open: &OpenRecord,
    ended: Option<Ended>,
) {
    let start = start_record(base, ordinal, BOOT, (1, None, None), true);
    publish(dir, &record_name("start", ordinal), &start);
    let tenure = tenure_record(base, ordinal);
    publish(dir, &record_name("tenure", ordinal), &tenure);
    let line = open_record(base, ordinal, open);
    publish(dir, &record_name("open", ordinal), &line);
    if let Some(ended) = ended {
        let line = end_record(base, ordinal, ended);
        publish(dir, &record_name("end", ordinal), &line);
    }
}

pub(super) fn device(base: &Base, serial: &str) -> Device {
    Device {
        serial: serial.to_owned(),
        namespace: NODE.to_owned(),
        size: base.bytes + (1 << 20),
        step: Binding::Bind,
        bound: None,
        resolved: None,
        boot: BOOT.to_owned(),
    }
}

pub(super) fn listed(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut entries: Vec<(String, Vec<u8>)> = (std::fs::read_dir(dir).unwrap())
        .map(|entry| {
            let entry = entry.unwrap();
            let bytes = match entry.file_type().unwrap().is_file() {
                true => std::fs::read(entry.path()).unwrap(),
                false => Vec::new(),
            };
            (entry.file_name().into_string().unwrap(), bytes)
        })
        .collect();
    entries.sort();
    entries
}

struct Stood {
    scratch: Scratch,
    base: Base,
}

impl Stood {
    fn dir(&self) -> &Path {
        self.scratch.path()
    }
}

fn stood(open: &OpenRecord, ended: Option<Ended>) -> Stood {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let dir = scratch.path();
    publish(dir, IDENTITY, &identity(&base, A, NODE));
    started(dir, &base, 1, open, ended);
    std::fs::create_dir(dir.join(crate::soak::STORE_DIR)).unwrap();
    Stood { scratch, base }
}

fn clean() -> Stood {
    stood(&open_of(Opened::Cold, Some((1, 1))), Some(Ended::Clean))
}

fn held(generation: u64, attempts: u32) -> Held {
    Held {
        generation,
        owner: 1,
        attempts,
        active: VOLUME_A.to_owned(),
        own: true,
        single: true,
        label: Some(LABEL.to_owned()),
    }
}

fn blank() -> OpenRecord {
    OpenRecord {
        reason_code: "BlankDevice".to_owned(),
        ..open_of(Opened::Refused, Some((1, 2)))
    }
}

fn change() -> Change {
    let side = |serial: &str, generation, attempts| Side {
        serial: serial.to_owned(),
        generation,
        owner: 1,
        attempts,
    };
    Change {
        former: side(A, 1, 1),
        successor: side(B, 2, 0),
        report: Report::Harness,
    }
}

fn observed() -> Change {
    Change {
        former: Side {
            attempts: 2,
            ..change().former
        },
        report: Report::Open {
            ordinal: 2,
            code: "BlankDevice".to_owned(),
            elapsed_us: Some(7_000_000),
            other: None,
        },
        ..change()
    }
}

#[test]
fn a_generation_record_reads_back_by_its_nine_members_and_lets_further_members_stand() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    assert_eq!(changed(dir, 2, &base), Ok(None));
    let name = record_name(GENERATION, 2);
    let line = change_record(&base, 2, &change());
    publish(dir, &name, &line);
    assert_eq!(changed(dir, 2, &base), Ok(Some(change())));
    let opened = change_record(&base, 2, &observed());
    publish(dir, &name, &opened);
    assert_eq!(changed(dir, 2, &base), Ok(Some(observed())));
    let members: Vec<String> = serde_json::from_str::<Value>(&line)
        .unwrap()
        .as_object()
        .map(|members| members.keys().cloned().collect())
        .unwrap();
    let nine = [
        "cycle",
        "form",
        "former",
        "observed",
        "open",
        "ordinal",
        "report",
        "run",
        "successor",
    ];
    assert_eq!(members, nine, "the record holds nine members");
    let further = |line: &str| {
        line.replace("{\"cycle\"", "{\"attached\":\"vol-0c\",\"cycle\"")
            .replace(",\"report\"", ",\"peer\":{\"owner\":2},\"report\"")
    };
    for (line, change) in [(&line, change()), (&opened, observed())] {
        let more = further(line);
        assert!(more.contains("attached") && more.contains("peer"), "{more}");
        publish(dir, &name, &more);
        assert_eq!(changed(dir, 2, &base), Ok(Some(change)), "{more}");
    }
    let other = Base {
        cycle: base.cycle + 1,
        ..base.clone()
    };
    let lines = [
        change_record(&other, 2, &change()),
        change_record(&base, 3, &change()),
        line.replace("\"observed\":false", "\"observed\":true"),
        line.replace("\"report\":\"harness\"", "\"report\":\"reader\""),
        line.replace("\"report\":\"harness\"", "\"report\":\"open\""),
        line.replace("\"open\":null", "\"open\":{}"),
        opened.replace("\"report\":\"open\"", "\"report\":\"harness\""),
        opened.replace("\"observed\":true", "\"observed\":false"),
        opened.replace("\"elapsed_us\":7000000", "\"elapsed_us\":\"7\""),
        opened.replace("\"code\":\"BlankDevice\",", ""),
        opened.replace("\"ordinal\":2},", "\"ordinal\":2,\"other\":7},"),
        opened.replace("\"ordinal\":2},", "\"ordinal\":2,\"other\":\"\"},"),
        opened.replace("\"ordinal\":2},", "\"ordinal\":2,\"other\":\"vol-0C\"},"),
        line.replace("\"owner\":1,", ""),
        line.replace("\"owner\":1,", "\"owner\":1,\"reach\":\"shared\","),
        line.replace("\"attempts\":0", "\"attempts\":4294967296"),
        line.replace("\"observed\":false,", ""),
        line.replace("\"open\":null,", ""),
        line.replace("\"report\":\"harness\",", ""),
        line.replace("{\"cycle\"", "{\"cycle\":9,\"cycle\""),
        line.replace(
            "\"observed\":false",
            "\"observed\":false,\"observed\":false",
        ),
        line.replace("\"open\":null", "\"open\":null,\"open\":null"),
        line.replace("\"owner\":1,", "\"owner\":1,\"owner\":1,"),
        line.trim_end().to_owned(),
        String::new(),
    ];
    for wrong in lines {
        assert!(wrong != line && wrong != opened, "{wrong}");
        for wrong in [further(&wrong), wrong] {
            publish(dir, &name, &wrong);
            assert!(changed(dir, 2, &base).is_err(), "{wrong}");
        }
    }
}

pub(super) fn exercise(base: &Base, event: Event, arm: Arm) -> Exercise {
    Exercise {
        base: base.clone(),
        workload: "/etc/kestrike/workload.json".into(),
        seed: SEED,
        keys: KEYS,
        event,
        arm,
        peer: None,
        boundary: None,
    }
}

pub(super) fn opening(open: Opened, generation: u64, attempts: u32) -> Opening {
    Opening {
        open,
        reason_code: "Open".to_owned(),
        generation: Some(generation),
        session: Some(session(generation, attempts)),
        owner_file: open == Opened::Warm,
        run: "made-run-1".to_owned(),
        cycle: 4,
        format_version: crate::storage::recovery::BLOCK_VERSION,
        composition: Composition::Fixture,
        clock: super::rules::Clock::Scripted,
    }
}

#[test]
fn a_check_of_a_replace_reads_check_4_without_a_generation_record_of_the_two_opens() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    started(
        dir,
        &base,
        1,
        &open_of(Opened::Cold, Some((1, 1))),
        Some(Ended::Clean),
    );
    started(dir, &base, 2, &open_of(Opened::Cold, Some((2, 1))), None);
    publish(dir, IDENTITY, &identity(&base, B, NODE));
    let judged = opening(Opened::Cold, 2, 1);
    let event = exercise(&base, Event::Replace, Arm::Event);
    let control = exercise(&base, Event::Replace, Arm::Control);
    let passing = json!({"ok": true, "open": "cold", "reason_code": "Open"});
    let failing = json!({"ok": false, "open": "cold", "reason_code": "check:4"});
    let verdict = |read: Option<bool>| ruled(passing.clone(), read);

    assert_eq!(recorded(&event, 2, &judged), Ok(Some(false)), "no record");
    assert_eq!(verdict(Some(false)), failing);
    assert_eq!(recorded(&control, 2, &judged), Ok(None));
    assert_eq!(verdict(None), passing);

    let name = record_name(GENERATION, 2);
    publish(dir, &name, &change_record(&base, 2, &change()));
    assert_eq!(recorded(&event, 2, &judged), Ok(Some(true)));
    assert_eq!(verdict(Some(true)), passing);
    let refused = opening(Opened::Refused, 2, 1);
    assert_eq!(recorded(&event, 2, &refused), Ok(None));
    for other in [Event::Plain, Event::Cut, Event::Return] {
        let other = exercise(&base, other, Arm::Event);
        assert_eq!(recorded(&other, 2, &judged), Ok(None));
    }

    type Plant = fn(&mut Change);
    let plants: [Plant; 8] = [
        |change| change.former.generation = 2,
        |change| change.successor.generation = 3,
        |change| change.former.attempts = 2,
        |change| change.successor.attempts = 1,
        |change| change.successor.owner = 2,
        |change| change.successor.serial = A.to_owned(),
        |change| change.successor.serial = "vol0c".to_owned(),
        |change| {
            change.report = Report::Open {
                ordinal: 1,
                code: "Open".to_owned(),
                elapsed_us: None,
                other: None,
            };
        },
    ];
    for plant in plants {
        let mut other = change();
        plant(&mut other);
        publish(dir, &name, &change_record(&base, 2, &other));
        assert_eq!(recorded(&event, 2, &judged), Ok(Some(false)), "{other:?}");
        assert_eq!(recorded(&control, 2, &judged), Ok(None), "{other:?}");
    }
    publish(dir, &name, &change_record(&base, 2, &change()));
    let later = opening(Opened::Cold, 2, 2);
    assert_eq!(
        recorded(&event, 2, &later),
        Ok(Some(false)),
        "a second tenure"
    );
    publish(dir, IDENTITY, &identity(&base, A, NODE));
    assert_eq!(
        recorded(&event, 2, &judged),
        Ok(Some(false)),
        "the former's identity"
    );
    publish(dir, IDENTITY, &identity(&base, B, NODE));
    assert_eq!(recorded(&event, 2, &judged), Ok(Some(true)));
    let third = opening(Opened::Cold, 2, 2);
    started(dir, &base, 3, &open_of(Opened::Cold, Some((2, 2))), None);
    assert_eq!(
        recorded(&event, 3, &third),
        Ok(Some(false)),
        "a later start"
    );

    let cycle = Base {
        cycle: base.cycle + 1,
        ..base.clone()
    };
    publish(dir, &name, &change_record(&cycle, 2, &change()));
    for arm in [&event, &control] {
        let refused = recorded(arm, 2, &judged).unwrap_err();
        assert_eq!(
            refused,
            "cell-generation.2 is of another form, run, cycle or ordinal"
        );
    }
    let rule_2 = json!({"ok": false, "open": "cold", "reason_code": "check:2"});
    assert_eq!(ruled(rule_2.clone(), Some(false)), rule_2);
}

#[test]
fn a_second_check_of_one_start_of_a_replace_is_refused_and_a_start_with_no_owner_is_stepped_over() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let cold = |tenure| open_of(Opened::Cold, Some(tenure));
    started(dir, &base, 1, &cold((1, 1)), Some(Ended::Clean));
    let alone = |ordinal| {
        let start = start_record(&base, ordinal, BOOT, (1, None, None), true);
        publish(dir, &record_name("start", ordinal), &start);
    };
    alone(2);
    alone(3);
    started(dir, &base, 4, &cold((2, 1)), None);
    publish(dir, IDENTITY, &identity(&base, B, NODE));
    publish(
        dir,
        &record_name(GENERATION, 2),
        &change_record(&base, 2, &change()),
    );
    let judged = opening(Opened::Cold, 2, 1);
    let event = exercise(&base, Event::Replace, Arm::Event);
    let control = exercise(&base, Event::Replace, Arm::Control);
    assert_eq!(
        recorded(&event, 4, &judged),
        Ok(Some(true)),
        "the record of the first start that reached no owner"
    );
    publish(dir, &record_name("tenure", 3), &tenure_record(&base, 3));
    assert_eq!(
        recorded(&event, 4, &judged),
        Ok(Some(false)),
        "a start that entered"
    );
    std::fs::remove_file(dir.join("cell-tenure.3")).unwrap();
    std::fs::remove_file(dir.join("cell-generation.2")).unwrap();
    publish(
        dir,
        &record_name(GENERATION, 3),
        &change_record(&base, 3, &change()),
    );
    assert_eq!(
        recorded(&event, 4, &judged),
        Ok(Some(false)),
        "a record at a later start than the first"
    );
    std::fs::remove_file(dir.join("cell-generation.3")).unwrap();
    publish(
        dir,
        &record_name(GENERATION, 2),
        &change_record(&base, 2, &change()),
    );

    std::fs::remove_file(dir.join("cell-start.3")).unwrap();
    for arm in [&event, &control] {
        assert_eq!(
            recorded(arm, 4, &judged),
            Err("no start record stands".to_owned()),
            "an ordinal with no start record"
        );
    }
    alone(3);

    publish(dir, "cell-check.4", "a first report\n");
    let once = "cell-check.4 stands: a replace is checked once";
    assert_eq!(recorded(&event, 4, &judged), Err(once.to_owned()));
    let refused = opening(Opened::Refused, 2, 1);
    assert_eq!(recorded(&event, 4, &refused), Err(once.to_owned()));
    assert_eq!(recorded(&control, 4, &judged), Err(once.to_owned()));
    let plain = exercise(&base, Event::Plain, Arm::Event);
    assert_eq!(recorded(&plain, 4, &judged), Ok(None));
    let first = state::read(dir, "cell-check.4").unwrap();
    assert_eq!(first.as_deref(), Some("a first report\n"));
}

#[test]
fn an_observed_change_names_the_start_that_read_the_lost_disk() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let cold = |tenure| open_of(Opened::Cold, Some(tenure));
    started(dir, &base, 1, &cold((1, 1)), Some(Ended::Clean));
    started(dir, &base, 2, &blank(), Some(Ended::Failed));
    started(dir, &base, 3, &cold((2, 1)), None);
    publish(dir, IDENTITY, &identity(&base, B, NODE));
    let name = record_name(GENERATION, 3);
    publish(dir, &name, &change_record(&base, 3, &observed()));
    let judged = opening(Opened::Cold, 2, 1);
    let event = exercise(&base, Event::Replace, Arm::Event);
    assert_eq!(recorded(&event, 3, &judged), Ok(Some(true)));
    let reports = [
        Report::Harness,
        Report::Open {
            ordinal: 1,
            code: "BlankDevice".to_owned(),
            elapsed_us: Some(7_000_000),
            other: None,
        },
        Report::Open {
            ordinal: 2,
            code: "OtherDevice".to_owned(),
            elapsed_us: Some(7_000_000),
            other: None,
        },
        Report::Open {
            ordinal: 2,
            code: "BlankDevice".to_owned(),
            elapsed_us: Some(7_000_000),
            other: Some("vol-0c".to_owned()),
        },
    ];
    for report in reports {
        let other = Change {
            report,
            ..observed()
        };
        publish(dir, &name, &change_record(&base, 3, &other));
        assert_eq!(recorded(&event, 3, &judged), Ok(Some(false)), "{other:?}");
    }
}

#[test]
fn a_check_of_a_replace_asks_the_whole_fill_an_invalidated_key_and_a_live_key_of_its_ledger() {
    let _quiet = super::binding::spawn_quiet();
    let filled = filled_on_a((1, 1));
    let header = Header::new(&filled.base.run, filled.base.cycle, SEED, KEYS);
    let (whole, book) = Book::open(filled.scratch.path(), &header).unwrap().unwrap();
    drop(book);
    let pattern = &filled.pattern;
    let event = exercise(&filled.base, Event::Replace, Arm::Event);
    let (dir, base) = (filled.scratch.path(), &filled.base);
    for (ordinal, open, tenure) in [
        (1, Opened::Cold, (1, 1)),
        (2, Opened::Refused, (1, 3)),
        (3, Opened::Cold, (2, 1)),
    ] {
        started(dir, base, ordinal, &open_of(open, Some(tenure)), None);
    }
    assert_eq!(witnessed(&event, 3, pattern, &whole), Ok(()));
    let under = |tenure: (u64, u32)| {
        let mut ledger = whole.clone();
        ledger.lines[0].session = session(tenure.0, tenure.1);
        witnessed(&event, 3, pattern, &ledger)
    };
    assert_eq!(under((2, 1)), Ok(()), "the successor's own row");
    for tenure in [(1, 2), (1, 3)] {
        let why = under(tenure).unwrap_err();
        assert!(why.contains("no accepted open of the cycle names"), "{why}");
    }
    let fates = |fate| (0..KEYS).filter(move |&key| pattern.fate(key) == fate);
    let behind = |op: Op, keys: Vec<u64>| {
        let mut ledger = whole.clone();
        for key in keys {
            let last = *ledger.last(key).unwrap();
            ledger.lines.push(super::ledger::Line { op, ..last });
        }
        ledger
    };
    let first_gone = (whole.lines.iter())
        .position(|line| line.op == Op::Invalidate)
        .unwrap();
    let mut prefix = whole.clone();
    prefix.lines.truncate(first_gone);
    let mut short = whole.clone();
    short.lines.pop();
    let live: Vec<u64> = fates(Fate::Once).chain(fates(Fate::Twice)).collect();
    let unwitnessed = [
        (prefix, "the ledger does not hold the pattern's whole fill"),
        (short, "the ledger does not hold the pattern's whole fill"),
        (
            behind(Op::Fill, fates(Fate::Invalidated).collect()),
            "the ledger leaves no key invalidated",
        ),
        (
            behind(Op::Invalidate, live),
            "the ledger leaves no key live",
        ),
    ];
    let control = exercise(&filled.base, Event::Replace, Arm::Control);
    let plain = exercise(&filled.base, Event::Plain, Arm::Event);
    for (ledger, why) in &unwitnessed {
        assert_eq!(
            witnessed(&event, 3, pattern, ledger),
            Err((*why).to_owned())
        );
        assert_eq!(witnessed(&control, 3, pattern, ledger), Ok(()), "{why}");
        assert_eq!(witnessed(&plain, 3, pattern, ledger), Ok(()), "{why}");
    }
}

struct Disk<'p> {
    pattern: &'p Pattern,
    session: u64,
    held: HashMap<u64, u64>,
    forgets: bool,
    returns: Option<(u64, u64)>,
}

impl Call for Disk<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let replied = match (request.op, self.held.get(&request.key)) {
            (Op::Fill, _) => {
                if !self.forgets {
                    self.held.insert(request.key, request.version);
                }
                self.held.extend(self.returns.take());
                Replied::Acked
            }
            (Op::Invalidate, _) => {
                self.held.remove(&request.key);
                Replied::Acked
            }
            (Op::Get, None) => Replied::Miss,
            (Op::Get, Some(&version)) => Replied::Hit {
                version,
                bytes: self.pattern.content(request.key, version),
                at_us: None,
                judged_error: false,
            },
        };
        Ok(Reply {
            session: self.session,
            replied,
        })
    }
}

struct Filled {
    scratch: Scratch,
    base: Base,
    pattern: Pattern,
}

fn filled_on_a(tenure: (u64, u32)) -> Filled {
    let scratch = Scratch::new();
    let (base, pattern) = (base(scratch.path()), pattern());
    let header = Header::new(&base.run, base.cycle, SEED, KEYS);
    let at = session(tenure.0, tenure.1);
    let mut a = Disk {
        pattern: &pattern,
        session: at,
        held: HashMap::new(),
        forgets: false,
        returns: None,
    };
    fill(&mut a, scratch.path(), (&header, at), &pattern).unwrap();
    Filled {
        scratch,
        base,
        pattern,
    }
}

impl Filled {
    fn checked(
        &self,
        open: &Opening,
        arm: Arm,
        held: HashMap<u64, u64>,
    ) -> (Result<Value, String>, HashMap<u64, u64>) {
        let device = Disk {
            pattern: &self.pattern,
            session: open.session.unwrap(),
            held,
            forgets: false,
            returns: None,
        };
        self.checked_on(open, arm, device)
    }

    fn checked_on(
        &self,
        open: &Opening,
        arm: Arm,
        b: Disk<'_>,
    ) -> (Result<Value, String>, HashMap<u64, u64>) {
        let (judged, b) = self.checked_over(open, arm, b);
        (judged, b.held)
    }

    fn checked_over<C: Call>(
        &self,
        open: &Opening,
        arm: Arm,
        mut b: C,
    ) -> (Result<Value, String>, C) {
        let header = Header::new(&self.base.run, self.base.cycle, SEED, KEYS);
        let (ledger, mut book) = Book::open(self.scratch.path(), &header).unwrap().unwrap();
        let scene = Scene {
            pattern: &self.pattern,
            open,
            clean: true,
            event: Event::Replace,
            peer: None,
            start_us: None,
        };
        let judged = judged_under(
            &scene,
            None,
            (ledger, &mut book),
            Some(&mut b),
            &mut || Some(1),
            arm,
        );
        (judged.map(|(result, _, _)| result), b)
    }

    fn key_of(&self, fate: Fate) -> u64 {
        (0..KEYS)
            .find(|&key| self.pattern.fate(key) == fate)
            .unwrap()
    }
}

fn verdict(result: &Result<Value, String>) -> (bool, &str) {
    let value = result.as_ref().unwrap();
    (
        value["ok"].as_bool().unwrap(),
        value["reason_code"].as_str().unwrap(),
    )
}

#[test]
fn a_blank_device_under_the_next_generation_refills_and_passes_and_a_first_read_hit_reads_check_4()
{
    let _quiet = super::binding::spawn_quiet();
    let filled = filled_on_a((1, 1));
    let b = opening(Opened::Cold, 2, 1);
    let (result, held) = filled.checked(&b, Arm::Event, HashMap::new());
    assert_eq!(verdict(&result), (true, "Open"));
    let gone = filled.key_of(Fate::Invalidated);
    assert!(
        !held.contains_key(&gone),
        "an invalidated key takes no refill"
    );
    assert_eq!(
        held.len(),
        (0..KEYS)
            .filter(|&key| filled.pattern.fate(key) != Fate::Invalidated)
            .count()
    );
    let (again, _) = filled.checked(&b, Arm::Event, held);
    assert_eq!(
        verdict(&again),
        (true, "Open"),
        "a second check reads its own refills"
    );

    let filled = filled_on_a((1, 1));
    let once = filled.key_of(Fate::Once);
    let early = HashMap::from([(once, 1)]);
    let (result, _) = filled.checked(&b, Arm::Event, early.clone());
    assert_eq!(
        verdict(&result),
        (false, "check:4"),
        "the device did not start empty"
    );
    let filled = filled_on_a((1, 1));
    let (control, _) = filled.checked(&b, Arm::Control, early);
    assert_eq!(
        verdict(&control),
        (true, "Open"),
        "the control arm holds no rule 4"
    );
}

#[test]
fn a_key_invalidated_on_the_former_device_that_answers_at_its_covered_version_reads_check_2() {
    let _quiet = super::binding::spawn_quiet();
    let filled = filled_on_a((1, 1));
    let gone = filled.key_of(Fate::Invalidated);
    let b = opening(Opened::Cold, 2, 1);
    let (result, _) = filled.checked(&b, Arm::Event, HashMap::from([(gone, 1)]));
    assert_eq!(verdict(&result), (false, "check:2"));
}

/// A check that may send no refill reads rule 4 by the open and by the hits that no refill explains. The open of the
/// former's generation fails it. Under the next generation the keys that missed show no failure, which the caller
/// that refused the refills has to read as no pass. A key that hits with no row of its refill fails it, as on a
/// device that kept the key, but for a key that an earlier check missed: that check's refill put it there. Another
/// version than the refill's fails rule 1 there too.
#[test]
fn a_check_that_sends_no_refill_fails_rule_4_by_the_open_and_by_no_key_that_missed() {
    struct Refusing<'d>(Disk<'d>, Option<u64>);
    impl Call for Refusing<'_> {
        fn call(&mut self, request: Request) -> Result<Reply, String> {
            assert_eq!(request.op, Op::Get, "no refill is sent");
            self.0.call(request)
        }

        fn refills(&self) -> bool {
            false
        }

        fn missed_before(&self, key: u64) -> bool {
            self.1 == Some(key)
        }
    }
    let _quiet = super::binding::spawn_quiet();
    let (failed, passed) = ((false, "check:4"), (true, "Open"));
    for (generation, attempts, hit, named, read) in [
        (1, 2, None, false, failed),
        (2, 1, None, false, passed),
        (2, 1, Some(1), false, failed),
        (2, 1, Some(1), true, passed),
        (2, 1, Some(2), true, (false, "check:1")),
    ] {
        let filled = filled_on_a((1, 1));
        let open = opening(Opened::Cold, generation, attempts);
        let once = filled.key_of(Fate::Once);
        let device = Disk {
            pattern: &filled.pattern,
            session: session(generation, attempts),
            held: hit.map(|version| (once, version)).into_iter().collect(),
            forgets: false,
            returns: None,
        };
        let device = Refusing(device, named.then_some(once));
        let (result, _) = filled.checked_over(&open, Arm::Event, device);
        let row = (generation, hit, named);
        assert_eq!(verdict(&result), read, "{row:?}");
    }
}

#[test]
fn a_device_that_acknowledges_each_refill_and_keeps_none_reads_check_4() {
    let _quiet = super::binding::spawn_quiet();
    let filled = filled_on_a((1, 1));
    let b = opening(Opened::Cold, 2, 1);
    let forgetful = |arm| {
        let device = Disk {
            pattern: &filled.pattern,
            session: session(2, 1),
            held: HashMap::new(),
            forgets: true,
            returns: None,
        };
        filled.checked_on(&b, arm, device)
    };
    let (result, held) = forgetful(Arm::Event);
    assert!(held.is_empty(), "premise: the device keeps no refill");
    assert_eq!(verdict(&result), (false, "check:4"));
    assert_eq!(result.unwrap()["refill_s"], Value::Null);
}

#[test]
fn a_key_invalidated_on_the_former_device_that_comes_back_behind_the_refills_reads_check_2() {
    let _quiet = super::binding::spawn_quiet();
    let filled = filled_on_a((1, 1));
    let gone = filled.key_of(Fate::Invalidated);
    let b = opening(Opened::Cold, 2, 1);
    for arm in [Arm::Event, Arm::Control] {
        let device = Disk {
            pattern: &filled.pattern,
            session: session(2, 1),
            held: HashMap::new(),
            forgets: false,
            returns: Some((gone, 1)),
        };
        let (result, held) = filled.checked_on(&b, arm, device);
        assert_eq!(
            held.get(&gone),
            Some(&1),
            "premise: the key answers behind a refill"
        );
        assert_eq!(verdict(&result), (false, "check:2"), "{arm:?}");
    }
}

#[test]
fn a_device_that_opens_warm_or_under_no_higher_generation_reads_check_4() {
    let _quiet = super::binding::spawn_quiet();
    let warm = opening(Opened::Warm, 2, 1);
    let (result, _) = filled_on_a((1, 1)).checked(&warm, Arm::Event, HashMap::new());
    assert_eq!(
        verdict(&result),
        (false, "check:4"),
        "warm under the next generation"
    );

    let same = opening(Opened::Cold, 1, 2);
    let (result, _) = filled_on_a((1, 1)).checked(&same, Arm::Event, HashMap::new());
    assert_eq!(
        verdict(&result),
        (false, "check:4"),
        "the former's generation"
    );

    let restarted = opening(Opened::Cold, 1, 2);
    let (result, _) = filled_on_a((3, 1)).checked(&restarted, Arm::Event, HashMap::new());
    let fallen = "a line under a session above the judged open's, at a check of a replace";
    assert_eq!(
        result,
        Err(fallen.to_owned()),
        "generation 1 below the former's 3"
    );
    let first = opening(Opened::Cold, 1, 1);
    let (result, _) = filled_on_a((1, 1)).checked(&first, Arm::Event, HashMap::new());
    let resumed = "a pattern line under the judged open's session, at a check of a replace";
    assert_eq!(
        result,
        Err(resumed.to_owned()),
        "a new store's first session"
    );
}

fn body_of(source: &str, from: &str) -> String {
    let body = &source[source.find(from).expect(from)..];
    let body = &body[..body.find("\n}\n").expect(from)];
    body.split_whitespace().collect()
}

#[test]
fn start_hands_its_probe_to_the_act_under_its_locks_and_check_reads_the_record_ahead_of_its_ledger()
{
    let source = include_str!("commands.rs");
    let launched = body_of(source, "\npub(crate) fn launched(");
    let probe = concat!(
        "letprobe=|lock:&OwnerLock|super::measure::device_started(base,binder,lock);",
        "letadmission=admitted_start(base,owner,|lock|{",
        "letprobed=probe(lock);",
        "#[cfg(not(test))]",
        "letprobed=probed.and_then(|device|super::replace::unfinished(base).map(|()|device));",
        "#[cfg(test)]letprobed={",
        "letparks=(binder.case()==super::binding::PARKS,binder.stated_volume(),);",
        "letheld=||super::binding::shard_held(&lock.0);",
        "super::replace::slotted(probed,(base,exercise.event),parks,&held,&replaced)};",
        "#[cfg(test)]letprobed=super::returned::readmitted(probed,(base,exercise.event),&replaced);",
        "probed});",
        "#[cfg(test)]ifletSome((exit,reason))=replaced.take(){returnexited(exit,&reason);}",
    );
    assert_eq!(launched.matches(probe).count(), 1, "{launched}");
    let locked = launched.find("letcycle=matchidle_with_room(cycle,units,base){");
    assert!(locked.is_some_and(|locked| Some(locked) < launched.find(probe)));
    let recorded = launched.find("letrecord=start_record(base,ordinal,");
    assert!(launched.find(probe) < recorded, "{launched}");
    let told = "drop(cycle);exit_told(unopened)";
    assert!(launched.ends_with(told), "{launched}");

    let checked = body_of(source, "\npub(crate) fn checked<");
    let places = [
        "letchanged=matchsuper::replace::recorded(exercise,last,&opening){",
        "ledgered(exercise,&pattern,&opening,(peered,boundary))",
        "ifletErr(reason)=super::replace::witnessed(exercise,last,&pattern,&ledger){returnusage(&reason);}",
        "connect(exercise,&pattern,&opening)",
        "letresult=super::replace::ruled(result,changed);letreport=check_report(",
    ]
    .map(|text| checked.find(text));
    let ordered = places.windows(2).all(|pair| pair[0] < pair[1]);
    assert!(places[0].is_some() && ordered, "{places:?}");
    let refused = "Ok(changed)=>changed,Err(reason)=>returnusage(&reason),};";
    assert_eq!(checked.matches(refused).count(), 1, "{checked}");
}

struct Ran {
    answered: Result<Device, String>,
    cut: Option<(i32, String)>,
    held: u32,
}

fn slot(stood: &Stood, event: Event, device: &Device, parks: Parks<'_>, before: Held) -> Ran {
    let (held, cut) = (Cell::new(0), Cell::new(None));
    let read = || {
        held.set(held.get() + 1);
        Ok(before.clone())
    };
    let parks = (parks.0, parks.1.map(str::to_owned));
    let given = (&stood.base, event);
    let answered = slotted(Ok(device.clone()), given, parks, &read, &cut);
    Ran {
        answered,
        cut: cut.take(),
        held: held.get(),
    }
}

type Parks<'p> = (bool, Option<&'p str>);

const NAMED: Parks<'static> = (true, Some(VOLUME_A));

fn unslotted(stood: &Stood, device: &Device, parks: Parks<'_>, before: Held) -> String {
    let standing = listed(stood.dir());
    let ran = slot(stood, Event::Replace, device, parks, before);
    assert_eq!(listed(stood.dir()), standing, "nothing is written");
    let (exit, why) = ran.cut.expect("a refusal");
    assert_eq!((exit, ran.answered), (2, Err(why.clone())));
    why.strip_prefix(PREFIX).expect(&why).to_owned()
}

#[test]
fn a_replace_start_on_another_disk_records_the_former_and_puts_the_disk_in_the_identity_record() {
    let stood = clean();
    let b = device(&stood.base, B);
    let ran = slot(&stood, Event::Replace, &b, NAMED, held(1, 1));
    assert_eq!((ran.answered, ran.cut, ran.held), (Ok(b.clone()), None, 1));
    let intent = concat!(
        "{\"cycle\":4,\"form\":1,",
        "\"former\":{\"attempts\":1,\"generation\":1,",
        "\"label\":\"0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a\",\"owner\":1,",
        "\"serial\":\"vol0a\",\"volume\":\"vol-0a\"},",
        "\"ordinal\":2,\"run\":\"made-run-1\",\"successor\":{\"serial\":\"vol0b\"}}\n",
    );
    let read = |name: &str| state::read(stood.dir(), name).unwrap();
    assert_eq!(read("cell-intent.2").as_deref(), Some(intent));
    assert_eq!(read(IDENTITY), Some(identity(&stood.base, B, NODE)));
    assert_eq!(
        changed(stood.dir(), 3, &stood.base),
        Ok(None),
        "no change is made"
    );
    let cut = "cell-intent.2 stands with no generation record of its change: a start on its disk under replace or \
               the zone loop's case goes on, and any other step begins again at a wipe";
    assert_eq!(unfinished(&stood.base), Err(cut.to_owned()));
    let recorded = Intent {
        ordinal: 2,
        former: change().former,
        active: VOLUME_A.to_owned(),
        label: LABEL.to_owned(),
        successor: B.to_owned(),
    };
    assert_eq!(intended(stood.dir(), 2, &stood.base), Ok(Some(recorded)));

    let standing = listed(stood.dir());
    let again = slot(&stood, Event::Replace, &b, NAMED, held(1, 1));
    assert_eq!(
        (again.answered, again.cut, again.held),
        (Ok(b.clone()), None, 0)
    );
    let c = device(&stood.base, "vol0c");
    for (event, device) in [(Event::Plain, &b), (Event::Replace, &c)] {
        let other = slot(&stood, event, device, NAMED, held(1, 1));
        assert_eq!(
            (other.answered, other.cut),
            (Err(cut.to_owned()), None),
            "{event:?}"
        );
    }
    assert_eq!(
        listed(stood.dir()),
        standing,
        "a later start adds no record"
    );

    let third = Change {
        successor: Side {
            serial: "vol0c".to_owned(),
            ..observed().successor
        },
        ..observed()
    };
    let name = record_name(GENERATION, 3);
    publish(stood.dir(), &name, &change_record(&stood.base, 3, &third));
    assert_eq!(
        unfinished(&stood.base),
        Ok(()),
        "a change to a third disk ends it"
    );
}

#[test]
fn a_start_with_no_event_the_same_disk_a_small_one_or_an_empty_directory_puts_no_disk_in() {
    let stood = clean();
    let (a, b) = (device(&stood.base, A), device(&stood.base, B));
    let small = Device {
        size: stood.base.bytes + 4095,
        ..b.clone()
    };
    let standing = listed(stood.dir());
    let rows = [
        (Event::Plain, &b),
        (Event::Cut, &b),
        (Event::Replace, &a),
        (Event::Replace, &small),
    ];
    for (event, device) in rows {
        let ran = slot(&stood, event, device, NAMED, held(1, 1));
        let unasked = (Ok(device.clone()), None, 0);
        assert_eq!((ran.answered, ran.cut, ran.held), unasked, "{event:?}");
        assert_eq!(listed(stood.dir()), standing, "{event:?}");
    }
    let scratch = Scratch::new();
    let empty = Stood {
        base: base(scratch.path()),
        scratch,
    };
    let ran = slot(&empty, Event::Replace, &b, NAMED, held(1, 1));
    assert_eq!((ran.answered, ran.cut, ran.held), (Ok(b), None, 0));
    assert!(listed(empty.dir()).is_empty(), "the first start of a cycle");
}

#[test]
fn another_disk_is_refused_with_nothing_written_where_the_last_start_did_not_end_by_a_clean_stop() {
    let cold = open_of(Opened::Cold, Some((1, 1)));
    let refused = open_of(Opened::Refused, None);
    let unclean = "start 1 did not end by a clean stop";
    let untenured = |stood: &Stood| {
        std::fs::remove_file(stood.dir().join("cell-tenure.1")).unwrap();
    };
    let kept = |_: &Stood| {};
    type Row<'r> = (&'r OpenRecord, Option<Ended>, &'r dyn Fn(&Stood), &'r str);
    let rows: [Row<'_>; 4] = [
        (&cold, None, &kept, unclean),
        (&cold, Some(Ended::Failed), &kept, unclean),
        (
            &cold,
            Some(Ended::Clean),
            &untenured,
            "start 1 left no tenure record",
        ),
        (
            &refused,
            Some(Ended::Failed),
            &kept,
            "start 1 left no accepted open record",
        ),
    ];
    for (open, ended, plant, why) in rows {
        let stood = self::stood(open, ended);
        plant(&stood);
        let b = device(&stood.base, B);
        assert_eq!(unslotted(&stood, &b, NAMED, held(1, 1)), why);
    }
}

#[test]
fn another_disk_is_refused_with_nothing_written_under_a_record_or_an_owner_that_does_not_admit_it()
{
    let stood = clean();
    let b = device(&stood.base, B);
    let unparked = unslotted(&stood, &b, (false, Some(VOLUME_A)), held(1, 1));
    assert!(unparked.starts_with("another disk takes the former's place under the gated owner"));
    let unstated = unslotted(&stood, &b, (true, None), held(1, 1));
    assert_eq!(
        unstated,
        "the device's kind states no volume ahead of its bind"
    );
    let bound = Device {
        step: Binding::Reuse,
        ..b.clone()
    };
    let why = unslotted(&stood, &bound, NAMED, held(1, 1));
    assert!(why.starts_with("a mappings record stands"), "{why}");

    type Plant = fn(&mut Held);
    let plants: [(&str, Plant); 6] = [
        ("holds no committed label", |held| held.label = None),
        ("states shared reach", |held| held.single = false),
        ("names another host its owner", |held| held.own = false),
        ("names another volume than the cache's name", |held| {
            held.active = VOLUME_B.to_owned();
        }),
        ("names another tenure", |held| held.attempts = 2),
        ("names another tenure", |held| held.generation = 2),
    ];
    for (named, plant) in plants {
        let mut before = held(1, 1);
        plant(&mut before);
        let why = unslotted(&stood, &b, NAMED, before);
        let record = why.strip_prefix("the store's shard record ").expect(&why);
        assert!(record.starts_with(named), "{why}");
    }
    for staged in [IDENTITY, "cell-intent.2"] {
        let staging = stood.dir().join(format!("{staged}.tmp"));
        std::fs::write(&staging, b"").unwrap();
        let why = unslotted(&stood, &b, NAMED, held(1, 1));
        assert_eq!(
            why,
            format!("an entry stands at the staging name of {staged}")
        );
        std::fs::remove_file(staging).unwrap();
    }
    let name = record_name(GENERATION, 2);
    publish(
        stood.dir(),
        &name,
        &change_record(&stood.base, 2, &change()),
    );
    let why = unslotted(&stood, &b, NAMED, held(1, 1));
    let once = "cell-generation.2 stands, and a state directory takes one generation change";
    assert_eq!(why, once);
    std::fs::remove_file(stood.dir().join(name)).unwrap();
    std::fs::remove_dir(stood.dir().join(crate::soak::STORE_DIR)).unwrap();
    let why = unslotted(&stood, &b, NAMED, held(1, 1));
    assert_eq!(why, "the state directory holds no store directory");
    publish(stood.dir(), UNSTOPPED, BOOT);
    let why = unslotted(&stood, &b, NAMED, held(1, 1));
    assert!(why.starts_with("a driver's stop was unproven"), "{why}");
}

#[test]
fn an_identity_record_that_changes_behind_its_admission_ends_the_start_with_exit_1_and_stays() {
    let stood = clean();
    let b = device(&stood.base, B);
    let other = identity(&stood.base, "vol0c", NODE);
    let renaming = || {
        publish(stood.dir(), IDENTITY, &other);
        Ok(held(1, 1))
    };
    let (cut, parks) = (Cell::new(None), (true, Some(VOLUME_A.to_owned())));
    let given = (&stood.base, Event::Replace);
    let answered = slotted(Ok(b), given, parks, &renaming, &cut);
    let moved = format!("{PREFIX}cell-identity changed behind its admission");
    assert_eq!(answered, Err(moved.clone()));
    assert_eq!(cut.take(), Some((1, moved)));
    assert_eq!(state::read(stood.dir(), IDENTITY).unwrap(), Some(other));
}

#[test]
fn a_replacement_behind_the_gated_owner_passes_its_code_and_another_volume_s_label_where_named() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let gated = |ordinal: u64, open: &OpenRecord| {
        started(dir, &base, ordinal, open, None);
        let line = open_record(&base, ordinal, open)
            .replace("\"authority\":\"fixture\"", "\"authority\":\"gated\"")
            .replace("\"coverage\":\"harness\"", "\"coverage\":\"store\"");
        publish(dir, &record_name("open", ordinal), &line);
    };
    publish(dir, IDENTITY, &identity(&base, B, NODE));
    gated(3, &open_of(Opened::Cold, Some((2, 1))));
    let judged = Opening {
        composition: Composition::Cache { named: None },
        ..opening(Opened::Cold, 2, 1)
    };
    let event = exercise(&base, Event::Replace, Arm::Event);
    let (blank, other) = (
        "MetadataOutcome::BlankDevice",
        "MetadataOutcome::OtherDevice",
    );
    let rows = [
        (blank, blank, None, 1, true),
        (other, other, Some("vol-0c"), 1, true),
        (other, other, None, 1, false),
        (blank, blank, Some("vol-0c"), 1, false),
        (blank, other, Some("vol-0c"), 1, false),
        ("BlankDevice", "BlankDevice", None, 1, false),
        (blank, blank, None, 2, false),
    ];
    for (opened, code, named, attempts, passes) in rows {
        let refused = OpenRecord {
            reason_code: opened.to_owned(),
            ..open_of(Opened::Refused, Some((1, attempts)))
        };
        gated(2, &refused);
        let made = Change {
            report: Report::Open {
                ordinal: 2,
                code: code.to_owned(),
                elapsed_us: None,
                other: named.map(str::to_owned),
            },
            ..observed()
        };
        let name = record_name(GENERATION, 3);
        publish(dir, &name, &change_record(&base, 3, &made));
        assert_eq!(changed(dir, 3, &base), Ok(Some(made)));
        assert_eq!(
            recorded(&event, 3, &judged),
            Ok(Some(passes)),
            "{opened} {code} {named:?}"
        );
    }
}

#[test]
fn fill_and_check_refuse_an_unfinished_change_ahead_of_the_last_open() {
    let commands = include_str!("commands.rs");
    for (command, guard) in [
        (
            "\npub(crate) fn filled_by<",
            "super::replace::unfinished(&exercise.base)?;",
        ),
        (
            "\npub(crate) fn checked<",
            "super::replace::unfinished(base)?;",
        ),
    ] {
        let body = body_of(commands, command);
        let (guarded, last) = (body.find(guard), body.find("last_open(exercise,&workload)"));
        assert!(guarded.is_some() && guarded < last, "{command}");
    }
}

pub(super) mod act;
