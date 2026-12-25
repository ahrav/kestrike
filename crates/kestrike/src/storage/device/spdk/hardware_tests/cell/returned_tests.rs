use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::channel::{Call, Replied, Reply};
use super::commands::{Seen, checked, filled, readied};
use super::exercise::{Ended, Exercise, end_record, open_record, record_name};
use super::exercise_tests::base;
use super::inputs::Base;
use super::ledger::{Book, Ledger, Line};
use super::measure::{Device, UNSTOPPED, Unclaimed, admitted_by};
use super::ops::{Op, Request};
use super::owner::{OpenRecord, Opened};
use super::owner_tests::Scratch;
use super::pattern::{Act, Fate, Pattern};
use super::record::{Binding, IDENTITY, identity};
use super::replace::{Change, GENERATION, Held, Report, Side, change_record};
use super::replace_tests::{BOOT, device, listed, open_of, publish, session, started};
use super::returned::{Former, SUPERSEDED, patterned, readmitted, recorded, refused, ruled};
use super::rules::{Arm, Event, Opening};
use super::rules_tests::{KEYS, SEED, pattern};
use super::state;

const NODE: &str = "nvme1n1";
const THIRD: &str = "SERIALC";
const PREFIX: &str = "KESTRIKE_CELL_EVENT: return: ";
const ANOTHER: &str = "the state directory is of another run, cycle, size or device";

#[derive(Debug, Clone, Copy)]
struct Reach {
    played: bool,
    a: (&'static str, &'static str),
    b: (&'static str, &'static str),
}

const REACHES: [Reach; 2] = [
    Reach {
        played: false,
        a: ("SERIALA", "vol-0a"),
        b: ("SERIALB", "vol-0b"),
    },
    Reach {
        played: true,
        a: ("vol0123456789abcdef0", "vol-0123456789abcdef0"),
        b: ("vol0b0b0b0b0b0b0b0b0", "vol-0b0b0b0b0b0b0b0b0"),
    },
];

impl Reach {
    fn former(self) -> (u64, u32) {
        match self.played {
            true => (1, 1),
            false => (1, 2),
        }
    }

    fn recorded(self) -> u64 {
        match self.played {
            true => 2,
            false => 3,
        }
    }

    fn change(self) -> Change {
        let side = |serial: &str, generation, attempts| Side {
            serial: serial.to_owned(),
            generation,
            owner: 1,
            attempts,
        };
        let report = match self.played {
            true => Report::Harness,
            false => Report::Open {
                ordinal: 2,
                code: "BlankDevice".to_owned(),
                elapsed_us: Some(7_000_000),
            },
        };
        Change {
            former: side(self.a.0, 1, self.former().1),
            successor: side(self.b.0, 2, 0),
            report,
        }
    }

    fn superseded(self) -> OpenRecord {
        refusal(SUPERSEDED, Some(self.former()))
    }
}

struct Owner<'p> {
    pattern: &'p Pattern,
    session: u64,
    held: HashMap<u64, u64>,
    asked: usize,
}

impl Call for &mut Owner<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.asked += 1;
        let (key, version) = (request.key, request.version);
        let replied = match (request.op, self.held.get(&key)) {
            (Op::Fill, _) => {
                self.held.insert(key, version);
                Replied::Acked
            }
            (Op::Invalidate, _) => {
                self.held.remove(&key);
                Replied::Acked
            }
            (Op::Get, None) => Replied::Miss,
            (Op::Get, Some(&version)) => Replied::Hit {
                version,
                bytes: self.pattern.content(key, version),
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

fn owner(pattern: &Pattern, tenure: (u64, u32)) -> Owner<'_> {
    Owner {
        pattern,
        session: session(tenure.0, tenure.1),
        held: HashMap::new(),
        asked: 0,
    }
}

fn cold(tenure: (u64, u32)) -> OpenRecord {
    open_of(Opened::Cold, Some(tenure))
}

fn refusal(code: &str, tenure: Option<(u64, u32)>) -> OpenRecord {
    OpenRecord {
        reason_code: code.to_owned(),
        ..open_of(Opened::Refused, tenure)
    }
}

struct Cycle {
    scratch: Scratch,
    exercise: Exercise,
    reach: Reach,
}

impl Cycle {
    fn new(reach: Reach) -> Self {
        let scratch = Scratch::new();
        let dir = scratch.path().join("state");
        std::fs::create_dir(&dir).unwrap();
        let workload = scratch.path().join("workload.json");
        std::fs::write(&workload, include_str!("fixtures/workload.json")).unwrap();
        let base = Base {
            bytes: 1 << 30,
            ..base(&dir)
        };
        let exercise = Exercise {
            base,
            workload,
            seed: SEED,
            keys: KEYS,
            event: Event::Plain,
            arm: Arm::Event,
            peer: None,
        };
        let cycle = Self {
            scratch,
            exercise,
            reach,
        };
        cycle.identify(reach.a.0);
        cycle.start(1, &cold((1, 1)), None);
        cycle
    }

    fn base(&self) -> &Base {
        &self.exercise.base
    }

    fn held(&self) -> PathBuf {
        self.scratch.held_at(&self.base().state)
    }

    fn identify(&self, serial: &str) {
        publish(&self.held(), IDENTITY, &identity(self.base(), serial, NODE));
    }

    fn start(&self, ordinal: u64, open: &OpenRecord, ended: Option<Ended>) {
        started(&self.held(), self.base(), ordinal, open, ended);
        if open.open != Opened::Refused {
            let digest = super::tools::sha256_of(include_bytes!("fixtures/workload.json"));
            let held = Base {
                state: self.held(),
                ..self.base().clone()
            };
            readied(&held, ordinal, &digest).unwrap();
        }
    }

    fn end(&self, ordinal: u64, ended: Ended) {
        let line = end_record(self.base(), ordinal, ended);
        publish(&self.held(), &record_name("end", ordinal), &line);
    }

    fn change(&self, change: &Change) {
        let ordinal = self.reach.recorded();
        let line = change_record(self.base(), ordinal, change);
        publish(&self.held(), &record_name(GENERATION, ordinal), &line);
    }

    fn unrecorded(&self) {
        let name = record_name(GENERATION, self.reach.recorded());
        std::fs::remove_file(self.held().join(name)).unwrap();
    }

    fn recorded_elsewhere(&self) -> String {
        let other = Base {
            cycle: self.base().cycle + 1,
            ..self.base().clone()
        };
        let ordinal = self.reach.recorded();
        let name = record_name(GENERATION, ordinal);
        let line = change_record(&other, ordinal, &self.reach.change());
        publish(&self.held(), &name, &line);
        format!("{name} is of another form, run, cycle or ordinal")
    }

    fn recorded_twice(&self) -> String {
        let line = change_record(self.base(), 9, &self.reach.change());
        publish(&self.held(), &record_name(GENERATION, 9), &line);
        "more than one generation record stands in the state directory".to_owned()
    }

    fn succeed(&self) {
        self.succeed_under(&self.reach.change());
    }

    fn succeed_under(&self, change: &Change) {
        self.end(1, Ended::Clean);
        self.identify(self.reach.b.0);
        if !self.reach.played {
            let blank = refusal("BlankDevice", Some((1, 2)));
            self.start(2, &blank, Some(Ended::Failed));
        }
        self.change(change);
        let opened = cold((change.successor.generation, 1));
        self.start(self.reach.recorded(), &opened, None);
    }

    fn stop_successor(&self) {
        self.end(self.reach.recorded(), Ended::Clean);
    }

    fn give_back(&self, open: &OpenRecord, ended: Option<Ended>) {
        self.stop_successor();
        self.identify(self.reach.a.0);
        self.start(self.reach.recorded() + 1, open, ended);
    }
}

impl Cycle {
    fn fill(&self, owner: &mut Owner<'_>) -> i32 {
        let connect = |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(owner);
        filled(&self.exercise, connect)
    }

    fn returning(&self, arm: Arm) -> Exercise {
        Exercise {
            event: Event::Return,
            arm,
            ..self.exercise.clone()
        }
    }

    fn check(&self, arm: Arm, owner: Option<&mut Owner<'_>>) -> (i32, Option<Value>) {
        let answers = owner.is_some();
        let listening = |_: &Path| -> Result<bool, String> { Ok(answers) };
        let connect = |_: &Exercise, _: &Pattern, _: &Opening| {
            owner.ok_or_else(|| "no owner answers".to_owned())
        };
        let seen = Seen {
            boot: Some(BOOT.to_owned()),
            host_time: true,
        };
        let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
        let exit = checked(
            &self.returning(arm),
            &seen,
            (listening, connect),
            &mut clock,
            &mut out,
            None::<super::commands::Publish<'_>>,
        );
        let out = String::from_utf8(out).unwrap();
        let result = out.lines().find_map(|line| line.strip_prefix("RESULT "));
        (exit, result.map(|line| serde_json::from_str(line).unwrap()))
    }

    fn ledger(&self) -> Ledger {
        let header = self.exercise.header();
        Book::open(&self.held(), &header).unwrap().unwrap().0
    }

    fn rows(&self, acts: &[Act], tenure: (u64, u32)) {
        let header = self.exercise.header();
        let mut book = match Book::open(&self.held(), &header).unwrap() {
            Some((_, book)) => book,
            None => Book::create(&self.held(), &header).unwrap(),
        };
        for act in acts {
            let at = session(tenure.0, tenure.1);
            book.append(act.op, act.key, act.version, at).unwrap();
        }
    }
}

type Plant = fn(&Cycle);
type Refusing = fn(&Cycle) -> String;

fn replaced(reach: Reach) -> Cycle {
    let (cycle, pattern) = (Cycle::new(reach), pattern());
    assert_eq!(cycle.fill(&mut owner(&pattern, (1, 1))), 0);
    cycle.succeed();
    cycle
}

fn refilled(reach: Reach) -> Cycle {
    let (cycle, pattern) = (replaced(reach), pattern());
    assert_eq!(cycle.fill(&mut owner(&pattern, (2, 1))), 0);
    cycle
}

fn stopped(reach: Reach) -> Cycle {
    let cycle = refilled(reach);
    cycle.stop_successor();
    cycle
}

fn returned(reach: Reach) -> Cycle {
    let cycle = refilled(reach);
    cycle.give_back(&reach.superseded(), Some(Ended::Failed));
    cycle
}

fn verdict(result: &Option<Value>) -> (bool, &str, Option<&str>) {
    let result = result.as_ref().expect("a RESULT line");
    (
        result["ok"].as_bool().unwrap(),
        result["reason_code"].as_str().unwrap(),
        result.get("order").map(|order| order.as_str().unwrap()),
    )
}

fn saved(pattern: &Pattern) -> HashMap<u64, u64> {
    let versions = (0..KEYS).filter_map(|key| match pattern.fate(key) {
        Fate::Once => Some((key, 1)),
        Fate::Twice => Some((key, 2)),
        Fate::Invalidated => None,
    });
    versions.collect()
}

#[test]
fn a_second_fill_behind_a_generation_change_writes_a_pattern_above_the_first_under_the_successor() {
    let _quiet = super::binding::spawn_quiet();
    for reach in REACHES {
        let (cycle, pattern) = (replaced(reach), pattern());
        let first = cycle.ledger();
        assert!(first.lines.iter().all(|line| line.session == session(1, 1)));
        let highest = first.lines.iter().map(|line| line.version).max();
        assert_eq!(highest, Some(2), "the first pattern's versions are 1 and 2");

        let mut b = owner(&pattern, (2, 1));
        assert_eq!(cycle.fill(&mut b), 0, "{reach:?}");
        let ledger = cycle.ledger();
        let (former, second) = ledger.lines.split_at(first.lines.len());
        assert_eq!(former, &first.lines[..], "the first pattern's rows stand");
        let acts = pattern.acts();
        assert_eq!(second.len(), acts.len());
        for (line, act) in second.iter().zip(&acts) {
            let row = (line.op, line.key, line.version, line.session);
            let above = (act.op, act.key, act.version + 2, session(2, 1));
            assert_eq!(row, above, "versions 3 and 4 under generation 2");
        }
        for key in 0..KEYS {
            let held = match pattern.fate(key) {
                Fate::Once => Some(&3),
                Fate::Twice => Some(&4),
                Fate::Invalidated => None,
            };
            assert_eq!(b.held.get(&key), held, "key {key} on the successor");
        }

        let (standing, mut again) = (listed(&cycle.held()), owner(&pattern, (2, 1)));
        assert_eq!(
            cycle.fill(&mut again),
            2,
            "a generation's pattern is written once"
        );
        assert_eq!(again.asked, 0, "the refused fill sends no request");
        assert_eq!(listed(&cycle.held()), standing);
    }
}

#[test]
fn a_second_fill_with_no_generation_record_of_the_cycle_exits_2_and_writes_nothing() {
    let _quiet = super::binding::spawn_quiet();
    let pattern = pattern();
    let unrecorded = |cycle: &Cycle| cycle.unrecorded();
    let elsewhere = |cycle: &Cycle| drop(cycle.recorded_elsewhere());
    let another_generation = |cycle: &Cycle| {
        let mut change = cycle.reach.change();
        change.successor.generation = 3;
        cycle.change(&change);
    };
    let twice = |cycle: &Cycle| drop(cycle.recorded_twice());
    let plants: [(&str, Plant); 4] = [
        ("no generation record", unrecorded),
        ("a record of another cycle", elsewhere),
        ("two generation records", twice),
        (
            "a successor generation the open is not under",
            another_generation,
        ),
    ];
    for (reach, (plant, planted)) in REACHES
        .iter()
        .flat_map(|reach| plants.iter().map(move |plant| (*reach, plant)))
    {
        let cycle = replaced(reach);
        planted(&cycle);
        let (standing, mut b) = (listed(&cycle.held()), owner(&pattern, (2, 1)));
        assert_eq!(cycle.fill(&mut b), 2, "{plant}");
        assert_eq!(b.asked, 0, "{plant}: no request is sent");
        assert_eq!(listed(&cycle.held()), standing, "{plant}");
    }
}

#[test]
fn a_second_fill_behind_a_cut_first_fill_starts_above_the_act_the_former_may_hold_unacknowledged() {
    let _quiet = super::binding::spawn_quiet();
    for reach in REACHES {
        let (cycle, pattern) = (Cycle::new(reach), pattern());
        let acts = pattern.acts();
        let cut = (acts.iter())
            .position(|act| act.op == Op::Fill && act.version == 2)
            .expect("a key filled twice");
        assert!(acts[..cut].iter().all(|act| act.version == 1));
        cycle.rows(&acts[..cut], (1, 1));
        cycle.succeed();

        let mut b = owner(&pattern, (2, 1));
        assert_eq!(cycle.fill(&mut b), 0, "{reach:?}");
        let ledger = cycle.ledger();
        let second = &ledger.lines[cut..];
        assert_eq!(second.len(), acts.len());
        let lowest = second.iter().map(|line| line.version).min();
        assert_eq!(
            lowest,
            Some(3),
            "above the version 2 fill that was sent last"
        );
        assert!(second.iter().all(|line| line.session == session(2, 1)));

        cycle.give_back(&reach.superseded(), Some(Ended::Failed));
        let (exit, result) = cycle.check(Arm::Event, None);
        assert_eq!(exit, 0, "{reach:?}");
        assert_eq!(verdict(&result), (true, SUPERSEDED, Some("shown")));
    }
}

#[test]
fn a_first_pattern_followed_by_refills_or_a_refused_open_takes_no_second_fill() {
    let _quiet = super::binding::spawn_quiet();
    let (pattern, reach) = (pattern(), REACHES[0]);
    let refilled = replaced(reach);
    let once = (0..KEYS).find(|&key| pattern.fate(key) == Fate::Once);
    let refill = Act {
        op: Op::Fill,
        key: once.unwrap(),
        version: 1,
    };
    refilled.rows(&[refill], (1, 1));
    let (standing, mut b) = (listed(&refilled.held()), owner(&pattern, (2, 1)));
    assert_eq!(refilled.fill(&mut b), 2);
    assert_eq!(b.asked, 0);
    assert_eq!(listed(&refilled.held()), standing);

    let returned = replaced(reach);
    returned.give_back(&reach.superseded(), None);
    let (standing, mut a) = (listed(&returned.held()), owner(&pattern, (1, 2)));
    assert_eq!(
        returned.fill(&mut a),
        1,
        "the returned disk's open was refused"
    );
    assert_eq!(a.asked, 0);
    assert_eq!(listed(&returned.held()), standing);
}

#[test]
fn the_successor_s_first_fill_is_the_first_pattern_and_its_own_cut_fill_takes_no_second() {
    let _quiet = super::binding::spawn_quiet();
    let pattern = pattern();
    let acts = pattern.acts();
    for reach in REACHES {
        for emptied in [false, true] {
            let cycle = Cycle::new(reach);
            if emptied {
                cycle.rows(&[], (1, 1));
            }
            cycle.succeed();
            assert_eq!(cycle.fill(&mut owner(&pattern, (2, 1))), 0, "{reach:?}");
            let ledger = cycle.ledger();
            let rows = (ledger.lines.iter()).map(|line| (line.op, line.key, line.version));
            let first = acts.iter().map(|act| (act.op, act.key, act.version));
            assert!(rows.eq(first), "versions 1 and 2, {reach:?}");
            assert!(
                ledger
                    .lines
                    .iter()
                    .all(|line| line.session == session(2, 1))
            );
        }

        let cut = Cycle::new(reach);
        cut.succeed();
        cut.rows(&acts[..KEYS as usize], (2, 1));
        let (standing, mut b) = (listed(&cut.held()), owner(&pattern, (2, 1)));
        assert_eq!(cut.fill(&mut b), 2, "a cut fill leaves its cycle to check");
        assert_eq!(b.asked, 0);
        assert_eq!(listed(&cut.held()), standing, "{reach:?}");
    }
}

#[test]
fn a_return_refused_by_the_store_passes_with_its_order_shown_behind_the_successor_s_fill() {
    let _quiet = super::binding::spawn_quiet();
    for reach in REACHES {
        let unfilled = replaced(reach);
        unfilled.give_back(&reach.superseded(), Some(Ended::Failed));
        let (exit, result) = unfilled.check(Arm::Event, None);
        assert_eq!(exit, 0, "{reach:?}");
        let unshown = (true, SUPERSEDED, Some("unshown"));
        assert_eq!(verdict(&result), unshown, "no line of generation 2");

        let cycle = returned(reach);
        let (exit, result) = cycle.check(Arm::Event, None);
        assert_eq!(exit, 0, "{reach:?}");
        assert_eq!(verdict(&result), (true, "store-superseded", Some("shown")));
        assert_eq!(result.unwrap()["open"], "refused");
        let (exit, control) = cycle.check(Arm::Control, None);
        assert_eq!(exit, 0, "{reach:?}");
        assert_eq!(verdict(&control), (false, "check:open", None));
    }
}

#[test]
fn each_other_open_of_the_former_disk_behind_the_change_reads_check_5() {
    let _quiet = super::binding::spawn_quiet();
    let pattern = pattern();
    let (none, served) = (HashMap::new(), saved(&pattern));
    type Row<'r> = (
        &'r str,
        OpenRecord,
        Option<(u64, u32)>,
        &'r HashMap<u64, u64>,
    );
    for reach in REACHES {
        let later = (1, reach.former().1 + 1);
        let earlier = (1, reach.former().1 - 1);
        let rows: [Row<'_>; 9] = [
            (
                "cold under a store set back",
                cold(later),
                Some(later),
                &none,
            ),
            (
                "cold under the later generation",
                cold((2, 2)),
                Some((2, 2)),
                &none,
            ),
            (
                "warm with its saved state",
                open_of(Opened::Warm, Some(later)),
                Some(later),
                &served,
            ),
            (
                "a store that gave no session",
                refusal("store", None),
                None,
                &none,
            ),
            (
                "a label of another record",
                refusal("OtherDevice", Some((1, 1))),
                None,
                &none,
            ),
            (
                "a blank label",
                refusal("BlankDevice", Some((2, 2))),
                None,
                &none,
            ),
            (
                "a later tenure than the record's former",
                refusal(SUPERSEDED, Some(later)),
                None,
                &none,
            ),
            (
                "an earlier tenure than the record's former",
                refusal(SUPERSEDED, Some(earlier).filter(|tenure| tenure.1 > 0)),
                None,
                &none,
            ),
            (
                "a hit beside the store's refusal",
                reach.superseded(),
                Some(reach.former()),
                &served,
            ),
        ];
        for (row, open, answering, held) in rows {
            let cycle = refilled(reach);
            let ended = (open.open == Opened::Refused).then_some(Ended::Failed);
            cycle.give_back(&open, ended);
            let mut owner = answering.map(|tenure| Owner {
                held: held.clone(),
                ..owner(&pattern, tenure)
            });
            let (exit, result) = cycle.check(Arm::Event, owner.as_mut());
            assert_eq!(exit, 0, "{row}, {reach:?}");
            let failed = (false, "check:5", None);
            assert_eq!(verdict(&result), failed, "{row}, {reach:?}");
        }
    }
}

#[test]
fn a_store_s_refusal_that_the_records_of_the_cycle_do_not_hold_reads_check_5() {
    let _quiet = super::binding::spawn_quiet();
    let (pattern, failed) = (pattern(), (false, "check:5", None));
    for reach in REACHES {
        let unchanged = Cycle::new(reach);
        assert_eq!(unchanged.fill(&mut owner(&pattern, (1, 1))), 0);
        unchanged.end(1, Ended::Clean);
        let claimed = refusal(SUPERSEDED, Some((1, 1)));
        unchanged.start(2, &claimed, Some(Ended::Failed));
        let (exit, result) = unchanged.check(Arm::Event, None);
        assert_eq!(exit, 0, "{reach:?}");
        assert_eq!(verdict(&result), failed, "no generation record");

        let successor = returned(reach);
        successor.identify(reach.b.0);
        let (exit, result) = successor.check(Arm::Event, None);
        assert_eq!(exit, 0, "{reach:?}");
        assert_eq!(verdict(&result), failed, "the identity names the successor");

        let later = Cycle::new(reach);
        let above = (1, reach.former().1 + 1);
        later.rows(&pattern.acts(), above);
        later.succeed();
        assert_eq!(later.fill(&mut owner(&pattern, (2, 1))), 0);
        later.give_back(&reach.superseded(), Some(Ended::Failed));
        let (exit, result) = later.check(Arm::Event, None);
        assert_eq!(exit, 0, "{reach:?}");
        let unheld = "a first-pattern row above the former tenure's session";
        assert_eq!(verdict(&result), failed, "{unheld}");

        let earlier = Cycle::new(reach);
        assert_eq!(earlier.fill(&mut owner(&pattern, (1, 1))), 0);
        let mut change = reach.change();
        (change.former.generation, change.successor.generation) = (2, 3);
        earlier.succeed_under(&change);
        assert_eq!(earlier.fill(&mut owner(&pattern, (3, 1))), 0);
        let claimed = refusal(SUPERSEDED, Some((2, change.former.attempts)));
        earlier.give_back(&claimed, Some(Ended::Failed));
        let (exit, result) = earlier.check(Arm::Event, None);
        assert_eq!(exit, 0, "{reach:?}");
        let unheld = "a first-pattern row under an earlier generation than the former's";
        assert_eq!(verdict(&result), failed, "{unheld}");
    }
}

#[test]
fn a_stale_session_return_reads_unshown_with_no_generation_change_and_beside_one() {
    let _quiet = super::binding::spawn_quiet();
    let pattern = pattern();
    let stale = refusal("StaleSession", Some((1, 1)));
    let unshown = (true, "StaleSession", Some("unshown"));
    for reach in REACHES {
        let unchanged = Cycle::new(reach);
        assert_eq!(unchanged.fill(&mut owner(&pattern, (1, 1))), 0);
        unchanged.end(1, Ended::Clean);
        unchanged.start(2, &stale, Some(Ended::Failed));
        let (exit, result) = unchanged.check(Arm::Event, None);
        assert_eq!(exit, 0, "{reach:?}");
        assert_eq!(verdict(&result), unshown, "no generation change");

        let cycle = refilled(reach);
        cycle.give_back(&stale, Some(Ended::Failed));
        let later = |line: &Line| line.session >> 32 > 1;
        assert!(
            cycle.ledger().lines.iter().any(later),
            "a line of generation 2"
        );
        let (exit, result) = cycle.check(Arm::Event, None);
        assert_eq!(exit, 0, "{reach:?}");
        assert_eq!(verdict(&result), unshown, "a session of another store");
    }
}

#[test]
fn a_second_pattern_at_or_below_a_version_of_the_first_is_a_ledger_check_refuses() {
    let _quiet = super::binding::spawn_quiet();
    for reach in REACHES {
        let (cycle, pattern) = (replaced(reach), pattern());
        let low = pattern.clone().starting_at(2).unwrap();
        cycle.rows(&low.acts(), (2, 1));
        cycle.give_back(&reach.superseded(), Some(Ended::Failed));
        let refused = patterned(&cycle.returning(Arm::Event), pattern.clone());
        let low = "the ledger: the second pattern starts at version 2, at or below version 2 of the first";
        assert_eq!(refused, Err(low.to_owned()));
        for arm in [Arm::Event, Arm::Control] {
            assert_eq!(cycle.check(arm, None), (2, None), "{arm:?}, {reach:?}");
        }
    }
}

type Presented = (Result<Device, String>, Option<(i32, String)>);

fn presented(cycle: &Cycle, event: Event, device: &Device) -> Presented {
    let cut = Cell::new(None);
    let base = Base {
        state: cycle.held(),
        ..cycle.base().clone()
    };
    let answered = readmitted(Ok(device.clone()), (&base, event), &cut);
    (answered, cut.take())
}

fn admitted(cycle: &Cycle, serial: &str) -> Result<(), Unclaimed> {
    let line = identity(cycle.base(), serial, NODE);
    let unclaimed = || -> Result<bool, Unclaimed> { panic!("an identity record stands") };
    admitted_by(&cycle.held(), &line, Binding::Bind, unclaimed)
}

fn another() -> Result<(), Unclaimed> {
    Err(Unclaimed::Refused(ANOTHER.to_owned()))
}

#[test]
fn the_former_disk_under_return_takes_the_identity_record_and_no_other_entry_changes() {
    let _quiet = super::binding::spawn_quiet();
    for reach in REACHES {
        let cycle = stopped(reach);
        let a = device(cycle.base(), reach.a.0);
        let standing = listed(&cycle.held());
        assert_eq!(admitted(&cycle, reach.a.0), another(), "{reach:?}");

        assert_eq!(presented(&cycle, Event::Return, &a), (Ok(a), None));
        let line = format!(
            "{{\"bytes\":1073741824,\"cycle\":4,\"form\":1,\"namespace\":\"nvme1n1\",\"run\":\"made-run-1\",\"serial\":\"{}\"}}\n",
            reach.a.0
        );
        let named = state::read(&cycle.held(), IDENTITY).unwrap();
        assert_eq!(named, Some(line), "{reach:?}");
        let others = |entries: Vec<(String, Vec<u8>)>| -> Vec<(String, Vec<u8>)> {
            let kept = |(name, _): &(String, Vec<u8>)| name != IDENTITY;
            entries.into_iter().filter(kept).collect()
        };
        assert_eq!(others(listed(&cycle.held())), others(standing));
        assert_eq!(admitted(&cycle, reach.a.0), Ok(()), "{reach:?}");
    }
}

#[test]
fn any_other_disk_event_or_directory_leaves_the_identity_record_and_start_refuses_as_it_did() {
    let _quiet = super::binding::spawn_quiet();
    for reach in REACHES {
        let cycle = stopped(reach);
        let (a, b) = (
            device(cycle.base(), reach.a.0),
            device(cycle.base(), reach.b.0),
        );
        let third = device(cycle.base(), THIRD);
        let standing = listed(&cycle.held());
        let untouched = |event: Event, device: &Device, row: &str| {
            let passed = (Ok(device.clone()), None);
            assert_eq!(presented(&cycle, event, device), passed, "{row}");
            assert_eq!(listed(&cycle.held()), standing, "{row}");
        };
        untouched(Event::Return, &third, "a third disk");
        assert_eq!(admitted(&cycle, THIRD), another(), "{reach:?}");
        for event in [Event::Plain, Event::Replace, Event::Successor, Event::Cut] {
            untouched(event, &a, "another event");
        }
        assert_eq!(admitted(&cycle, reach.a.0), another(), "{reach:?}");
        untouched(Event::Return, &b, "the successor itself");
        assert_eq!(admitted(&cycle, reach.b.0), Ok(()), "{reach:?}");

        let cut = Cell::new(None);
        let unread = Err("the serial is unreadable".to_owned());
        let failed = readmitted(unread.clone(), (cycle.base(), Event::Return), &cut);
        assert_eq!((failed, cut.take()), (unread, None));

        let unchanged = stopped(reach);
        unchanged.unrecorded();
        let standing = listed(&unchanged.held());
        let a = device(unchanged.base(), reach.a.0);
        assert_eq!(presented(&unchanged, Event::Return, &a), (Ok(a), None));
        assert_eq!(listed(&unchanged.held()), standing, "no generation record");
        assert_eq!(admitted(&unchanged, reach.a.0), another(), "{reach:?}");
    }
}

#[test]
fn a_return_start_exits_2_with_nothing_written_where_its_directory_does_not_admit_the_bind() {
    let _quiet = super::binding::spawn_quiet();
    let staged = |cycle: &Cycle| {
        let name = format!("{IDENTITY}.tmp");
        std::fs::write(cycle.held().join(name), b"").unwrap();
        "an entry stands at the staging name of cell-identity".to_owned()
    };
    let marked = |cycle: &Cycle| {
        std::fs::write(cycle.held().join(UNSTOPPED), BOOT).unwrap();
        "a driver's stop was unproven in this boot: reboot the host before the next bind".to_owned()
    };
    let elsewhere = |cycle: &Cycle| cycle.recorded_elsewhere();
    let bound = |_: &Cycle| {
        "a mappings record stands, so the successor's device was not released".to_owned()
    };
    let twice = |cycle: &Cycle| cycle.recorded_twice();
    let plants: [(Refusing, Binding); 5] = [
        (staged, Binding::Bind),
        (bound, Binding::RemoveThenBind),
        (marked, Binding::Bind),
        (elsewhere, Binding::Bind),
        (twice, Binding::Bind),
    ];
    for (reach, (planted, step)) in
        (REACHES.iter()).flat_map(|reach| plants.iter().map(move |plant| (*reach, plant)))
    {
        let cycle = stopped(reach);
        let why = planted(&cycle);
        let a = Device {
            step: *step,
            ..device(cycle.base(), reach.a.0)
        };
        let standing = listed(&cycle.held());
        let (answered, cut) = presented(&cycle, Event::Return, &a);
        let told = format!("{PREFIX}{why}");
        assert_eq!(cut, Some((2, told.clone())), "{reach:?}");
        assert_eq!(answered, Err(told));
        assert_eq!(listed(&cycle.held()), standing, "{why}");
    }
}

fn stored(generation: u64, attempts: u32, active: &str) -> Held {
    Held {
        generation,
        owner: 1,
        attempts,
        active: active.to_owned(),
        own: true,
        single: true,
        committed: true,
    }
}

#[test]
fn the_store_s_refusal_reads_superseded_with_the_last_tenure_of_the_former_generation() {
    let _quiet = super::binding::spawn_quiet();
    let sessions = [4_294_967_300, 4_294_967_298];
    for (reach, session) in REACHES.into_iter().zip(sessions) {
        let cycle = returned(reach);
        let exercise = cycle.returning(Arm::Event);
        let unsessioned = refusal("store", None);
        let (a, b) = (reach.a, reach.b);
        let named = || (a.0, Some(a.1.to_owned()));
        let successor = || Ok(stored(2, 1, b.1));
        let record = refused(&exercise, named(), successor, unsessioned.clone());
        let superseded = OpenRecord {
            reason_code: "store-superseded".to_owned(),
            generation: Some(1),
            session: Some(session),
            ..unsessioned.clone()
        };
        assert_eq!(record, superseded, "{reach:?}");
        let line = open_record(cycle.base(), reach.recorded() + 1, &record);
        let open = Opening::parse(&line).expect("an open record of the form");
        let tenured = recorded(&exercise, &open, &cycle.ledger());
        assert_eq!(tenured, Ok(Some(Former::Tenured)));

        type Read<'r> = &'r dyn Fn() -> Result<Held, String>;
        let unread: Read<'_> = &|| Err("soak store: shard 1 does not decode".to_owned());
        let set_back: Read<'_> = &|| Ok(stored(1, 3, a.1));
        let renamed: Read<'_> = &|| Ok(stored(2, 1, a.1));
        let later: Read<'_> = &|| Ok(stored(3, 0, b.1));
        let named_b: Read<'_> = &|| Ok(stored(2, 1, b.1));
        let unasked: Read<'_> = &|| panic!("the store is read for a return's `store` alone");
        let own = Some(a.1.to_owned());
        let other = refusal("OtherDevice", Some((1, 1)));
        type Row<'r> = (
            &'r str,
            Event,
            (&'r str, Option<String>),
            Read<'r>,
            &'r OpenRecord,
        );
        let rows: [Row<'_>; 9] = [
            (
                "an unread shard record",
                Event::Return,
                (a.0, own.clone()),
                unread,
                &unsessioned,
            ),
            (
                "a store set back",
                Event::Return,
                (a.0, own.clone()),
                set_back,
                &unsessioned,
            ),
            (
                "this disk's own volume",
                Event::Return,
                (a.0, own.clone()),
                renamed,
                &unsessioned,
            ),
            (
                "another generation",
                Event::Return,
                (a.0, own.clone()),
                later,
                &unsessioned,
            ),
            (
                "the successor's disk",
                Event::Return,
                (b.0, own.clone()),
                named_b,
                &unsessioned,
            ),
            (
                "a kind with no stated volume",
                Event::Return,
                (a.0, None),
                named_b,
                &unsessioned,
            ),
            (
                "a start with no event",
                Event::Plain,
                (a.0, own.clone()),
                unasked,
                &unsessioned,
            ),
            (
                "a refusal under a session",
                Event::Return,
                (a.0, own.clone()),
                unasked,
                &other,
            ),
            (
                "an accepted open",
                Event::Return,
                (a.0, own.clone()),
                unasked,
                &cold((1, 3)),
            ),
        ];
        for (row, event, named, held, record) in rows {
            let exercise = Exercise {
                event,
                ..exercise.clone()
            };
            let kept = refused(&exercise, named, held, record.clone());
            assert_eq!(kept, *record, "{row}, {reach:?}");
        }

        let mut unactivated = reach.change();
        unactivated.former.attempts = 0;
        cycle.change(&unactivated);
        let kept = refused(&exercise, named(), successor, unsessioned.clone());
        assert_eq!(kept, unsessioned, "a former tenure of no activated session");
        let mut level = reach.change();
        level.former.generation = 2;
        cycle.change(&level);
        let kept = refused(&exercise, named(), successor, unsessioned.clone());
        assert_eq!(
            kept, unsessioned,
            "a successor generation that is no later one"
        );
        cycle.unrecorded();
        let kept = refused(&exercise, named(), successor, unsessioned.clone());
        assert_eq!(kept, unsessioned, "no generation record");
    }
}

#[test]
fn a_return_s_check_reads_the_generation_record_in_both_arms_and_rules_in_the_event_arm() {
    let _quiet = super::binding::spawn_quiet();
    for reach in REACHES {
        let cycle = returned(reach);
        let line = open_record(cycle.base(), reach.recorded() + 1, &reach.superseded());
        let open = Opening::parse(&line).unwrap();
        let ledger = cycle.ledger();
        let control = recorded(&cycle.returning(Arm::Control), &open, &ledger);
        assert_eq!(control, Ok(None));
        for event in [Event::Plain, Event::Replace, Event::Successor, Event::Cut] {
            let other = Exercise {
                event,
                ..cycle.returning(Arm::Event)
            };
            assert_eq!(recorded(&other, &open, &ledger), Ok(None), "{event:?}");
        }
        let unread = cycle.recorded_elsewhere();
        for arm in [Arm::Event, Arm::Control] {
            let refused = recorded(&cycle.returning(arm), &open, &ledger);
            assert_eq!(refused, Err(unread.clone()), "{arm:?}");
            assert_eq!(cycle.check(arm, None), (2, None), "{arm:?}, {reach:?}");
        }
    }

    let passed = serde_json::json!({"ok": true, "reason_code": "StaleSession", "order": "shown"});
    let failed = serde_json::json!({"ok": false, "reason_code": "check:1"});
    let five = serde_json::json!({"ok": false, "reason_code": "check:5"});
    let unshown =
        serde_json::json!({"ok": true, "reason_code": "StaleSession", "order": "unshown"});
    for unruled in [None, Some(Former::Unchanged)] {
        assert_eq!(ruled(passed.clone(), unruled), passed);
        assert_eq!(ruled(failed.clone(), unruled), failed);
    }
    assert_eq!(ruled(passed.clone(), Some(Former::Changed)), unshown);
    assert_eq!(ruled(passed.clone(), Some(Former::Tenured)), passed);
    assert_eq!(ruled(passed.clone(), Some(Former::Untenured)), five);
    for former in [Former::Changed, Former::Tenured, Former::Untenured] {
        assert_eq!(ruled(failed.clone(), Some(former)), five, "{former:?}");
    }
}
mod act;
