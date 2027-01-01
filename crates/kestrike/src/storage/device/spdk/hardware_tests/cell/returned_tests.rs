use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::channel::{Call, Replied, Reply};
use super::commands::{Seen, checked, filled, readied, unit_env};
use super::exercise::{Ended, Exercise, end_record, open_record, record_name, start_record};
use super::exercise_tests::base;
use super::inputs::Base;
use super::ledger::{Book, Ledger, Line};
use super::measure::{Device, UNSTOPPED, Unclaimed, admitted_by};
use super::ops::{Op, Request};
use super::owner::{OpenRecord, Opened};
use super::owner_tests::Scratch;
use super::pattern::{Act, Fate, Pattern};
use super::record::{Binding, IDENTITY, identity};
use super::replace::{
    Change, GENERATION, INTENT, Intent, Report, Side, change_record, intent_record,
};
use super::replace_tests::{BOOT, device, listed, open_of, publish, session, started};
use super::returned::{
    Changed, SUPERSEDED, listed as listed_change, patterned, readmitted, recorded, recorded_as,
    ruled, tenured,
};
use super::rules::{Arm, Composition, Event, Opening};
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
                other: None,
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
            boundary: None,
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

    fn change_at(&self, ordinal: u64, change: &Change) {
        let line = change_record(self.base(), ordinal, change);
        publish(&self.held(), &record_name(GENERATION, ordinal), &line);
    }

    fn change(&self, change: &Change) {
        self.change_at(self.reach.recorded(), change);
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
        self.succeed_at(change, (change.successor.generation, 1));
    }

    fn succeed_at(&self, change: &Change, tenure: (u64, u32)) {
        self.end(1, Ended::Clean);
        self.identify(self.reach.b.0);
        if !self.reach.played {
            let blank = refusal("BlankDevice", Some((1, 2)));
            self.start(2, &blank, Some(Ended::Failed));
        }
        self.intend();
        self.change(change);
        let opened = cold(tenure);
        self.start(self.reach.recorded(), &opened, None);
    }

    fn intend(&self) {
        let former = Side {
            serial: self.reach.a.0.to_owned(),
            generation: 1,
            owner: 1,
            attempts: 1,
        };
        let intent = Intent {
            ordinal: 2,
            former,
            active: self.reach.a.1.to_owned(),
            label: "0123456789abcdef0123456789abcdef".to_owned(),
            successor: self.reach.b.0.to_owned(),
        };
        let line = intent_record(self.base(), &intent);
        publish(&self.held(), &record_name(INTENT, 2), &line);
    }

    fn bare(&self, ordinal: u64) {
        let line = start_record(self.base(), ordinal, BOOT, (1, None, None), true);
        publish(&self.held(), &record_name("start", ordinal), &line);
    }

    fn stop_successor(&self) {
        self.end(self.reach.recorded(), Ended::Clean);
    }

    fn gate(&self, ordinal: u64, open: &OpenRecord) {
        let line = {
            let _cache = super::exercise::composing(Composition::Cache { named: None });
            open_record(self.base(), ordinal, open)
        };
        publish(&self.held(), &record_name("open", ordinal), &line);
        let noted = serde_json::json!({
            "form": 3,
            "run": self.base().run,
            "cycle": self.base().cycle,
            "ordinal": ordinal,
            "owner": "gated",
            "why": "both owners stand",
            "checkpoint_named": false,
            "seeded": ["shard-0"],
            "played": ["attachment-listing"],
            "first_publish": {"cause": "time-ceiling", "turn_us": 7},
            "seed": SEED,
            "keys": KEYS,
            "queue": null,
            "ceiling_ns": 1_000_000,
            "recovery": null,
        });
        let name = record_name("gated", ordinal);
        publish(&self.held(), &name, &format!("{noted}\n"));
    }

    fn give_back(&self, open: &OpenRecord, ended: Option<Ended>) {
        self.stop_successor();
        self.identify(self.reach.a.0);
        self.start(self.reach.recorded() + 1, open, ended);
    }
}

impl Cycle {
    fn judging(&self, event: Event, arm: Arm) -> Exercise {
        Exercise {
            event,
            arm,
            ..self.exercise.clone()
        }
    }

    fn returning(&self, arm: Arm) -> Exercise {
        self.judging(Event::Return, arm)
    }

    fn fill_under(&self, event: Event, owner: &mut Owner<'_>) -> i32 {
        let connect = |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(owner);
        filled(&self.judging(event, Arm::Event), connect)
    }

    fn fill(&self, owner: &mut Owner<'_>) -> i32 {
        self.fill_under(Event::Replace, owner)
    }

    fn check_under(
        &self,
        (event, arm): (Event, Arm),
        owner: Option<&mut Owner<'_>>,
    ) -> (i32, Option<Value>) {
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
            &self.judging(event, arm),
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

    fn check(&self, arm: Arm, owner: Option<&mut Owner<'_>>) -> (i32, Option<Value>) {
        self.check_under((Event::Return, arm), owner)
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

    fn patterned(&self) {
        let digest = super::tools::sha256_of(include_bytes!("fixtures/workload.json"));
        let value = serde_json::json!({
            "form": super::owner::FORM,
            "run": self.base().run,
            "cycle": self.base().cycle,
            "seed": SEED,
            "keys": KEYS,
            "workload_sha256": digest,
        });
        publish(&self.held(), "cell-pattern", &format!("{value}\n"));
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

const FAILED: (bool, &str, Option<&str>) = (false, "check:5", None);

fn kept(pattern: &Pattern, base: u64) -> HashMap<u64, u64> {
    let versions = (0..KEYS).filter_map(|key| match pattern.fate(key) {
        Fate::Once => Some((key, base)),
        Fate::Twice => Some((key, base + 1)),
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

        let (standing, mut plain) = (listed(&cycle.held()), owner(&pattern, (2, 1)));
        for event in [Event::Plain, Event::Cut, Event::Successor] {
            let unread = cycle.fill_under(event, &mut plain);
            assert_eq!(unread, 2, "{event:?} reads no generation record");
        }
        assert_eq!(plain.asked, 0);
        assert_eq!(listed(&cycle.held()), standing);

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
        assert_eq!(b.held, kept(&pattern, 3), "{reach:?}");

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

fn level(reach: Reach) -> Change {
    let mut change = reach.change();
    (change.former.generation, change.successor.generation) = (2, 2);
    change
}

#[test]
fn a_second_fill_with_no_generation_record_of_the_cycle_exits_2_and_writes_nothing() {
    let _quiet = super::binding::spawn_quiet();
    let pattern = pattern();
    let unrecorded = |cycle: &Cycle| cycle.unrecorded();
    let elsewhere = |cycle: &Cycle| drop(cycle.recorded_elsewhere());
    let twice = |cycle: &Cycle| drop(cycle.recorded_twice());
    let another_generation = |cycle: &Cycle| {
        let mut change = cycle.reach.change();
        change.successor.generation = 3;
        cycle.change(&change);
    };
    let unstepped = |cycle: &Cycle| cycle.change(&level(cycle.reach));
    let attempted = |cycle: &Cycle| {
        let mut change = cycle.reach.change();
        change.successor.attempts = 1;
        cycle.change(&change);
    };
    let unpatterned = |cycle: &Cycle| {
        std::fs::remove_file(cycle.held().join("cell-pattern")).unwrap();
    };
    let plants: [(&str, Plant); 7] = [
        ("no pattern record of the first fill", unpatterned),
        ("no generation record", unrecorded),
        ("a record of another cycle", elsewhere),
        ("two generation records", twice),
        (
            "a successor generation the open is not under",
            another_generation,
        ),
        ("a successor generation that is not the next", unstepped),
        ("a successor side with an attempt", attempted),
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
    let pattern = pattern();
    let acts = pattern.acts();
    let late = (acts.iter())
        .position(|act| act.op == Op::Fill && act.version == 2)
        .expect("a key filled twice");
    assert!(acts[..late].iter().all(|act| act.version == 1));
    assert_eq!(acts[1].version, 1, "the act behind an early cut");
    for (reach, (cut, base)) in REACHES
        .iter()
        .flat_map(|reach| [(1, 2), (late, 3)].map(|cut| (*reach, cut)))
    {
        let cycle = Cycle::new(reach);
        cycle.patterned();
        cycle.rows(&acts[..cut], (1, 1));
        cycle.succeed();

        let mut b = owner(&pattern, (2, 1));
        assert_eq!(cycle.fill(&mut b), 0, "{reach:?}");
        let ledger = cycle.ledger();
        let second = &ledger.lines[cut..];
        assert_eq!(second.len(), acts.len());
        let lowest = second.iter().map(|line| line.version).min();
        assert_eq!(lowest, Some(base), "above the act that was sent last");
        assert!(second.iter().all(|line| line.session == session(2, 1)));

        cycle.give_back(&reach.superseded(), Some(Ended::Failed));
        let (exit, result) = cycle.check(Arm::Event, None);
        assert_eq!(exit, 0, "{reach:?}");
        assert_eq!(
            verdict(&result),
            FAILED,
            "a cut first pattern shows no order"
        );
    }
}

#[test]
fn a_second_fill_is_refused_behind_refills_or_a_refused_open_and_taken_by_the_cache_s_owner() {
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
    let refused = returned.fill(&mut a);
    assert_eq!(refused, 1, "the returned disk's open was refused");
    assert_eq!(a.asked, 0);
    assert_eq!(listed(&returned.held()), standing);

    let reopened = replaced(reach);
    reopened.stop_successor();
    reopened.identify(reach.a.0);
    let again = (1, reach.former().1 + 1);
    reopened.start(reach.recorded() + 1, &cold(again), None);
    let (standing, mut a) = (listed(&reopened.held()), owner(&pattern, again));
    let unread = reopened.fill(&mut a);
    assert_eq!(
        unread, 2,
        "an open at the former generation takes no second pattern"
    );
    assert_eq!(a.asked, 0);
    assert_eq!(listed(&reopened.held()), standing);

    let gated = replaced(reach);
    let at = reach.recorded();
    let cache = OpenRecord {
        reason_code: super::rules::OPENED_COLD.to_owned(),
        ..cold((2, 1))
    };
    gated.gate(at, &cache);
    let read = super::exercise::opening(&gated.held(), at, gated.base());
    let (read, _) = read.unwrap().expect("the cache's open record");
    let read = super::exercise::composed(&gated.held(), at, read, gated.base(), (SEED, KEYS));
    let composition = read.map(|read| read.composition);
    let cache = Composition::Cache { named: Some(false) };
    assert_eq!(composition, Ok(cache), "the open reads as the cache's");
    let mut b = owner(&pattern, (2, 1));
    assert_eq!(
        gated.fill(&mut b),
        0,
        "the cache's owner takes the second pattern"
    );
    assert_eq!(b.held, kept(&pattern, 3));
}

/// The successor's first fill is the cycle's first pattern, under the successor's session. Where the former
/// owner's fill connected and wrote no row, so that the pattern record stands over a ledger with no act, the
/// successor's fill exits 2 and sends nothing: that fill is no second pattern, and the former owner may hold
/// an act that the ledger lacks. A fill of the successor that was cut takes no second either.
#[test]
fn the_successor_s_first_fill_is_the_first_pattern_where_no_fill_ran_ahead_of_it_and_its_own_cut_fill_takes_no_second()
 {
    let _quiet = super::binding::spawn_quiet();
    let pattern = pattern();
    let acts = pattern.acts();
    for reach in REACHES {
        let cycle = Cycle::new(reach);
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

        let emptied = Cycle::new(reach);
        emptied.patterned();
        emptied.rows(&[], (1, 1));
        emptied.succeed();
        let (standing, mut b) = (listed(&emptied.held()), owner(&pattern, (2, 1)));
        assert_eq!(
            (emptied.fill(&mut b), b.asked),
            (2, 0),
            "a pattern record over a ledger with no act, {reach:?}"
        );
        assert_eq!(listed(&emptied.held()), standing, "{reach:?}");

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
fn a_return_refused_by_the_store_passes_shown_where_both_patterns_stand_whole() {
    let _quiet = super::binding::spawn_quiet();
    for reach in REACHES {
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
fn a_return_to_the_gated_owner_passes_its_stated_code_alone() {
    let _quiet = super::binding::spawn_quiet();
    let reach = REACHES[0];
    let last = reach.recorded() + 1;
    let retired = "Exit::Retired";
    let judged = |code: &str, tenure: (u64, u32)| {
        let cycle = refilled(reach);
        let open = refusal(code, Some(tenure));
        cycle.give_back(&open, Some(Ended::Failed));
        cycle.gate(last, &open);
        let read = super::exercise::opening(&cycle.held(), last, cycle.base());
        let exercise = Exercise {
            base: Base {
                state: cycle.held(),
                ..cycle.base().clone()
            },
            ..cycle.returning(Arm::Event)
        };
        let (_, changed) = patterned(&exercise, pattern()).unwrap();
        (cycle, exercise, read.unwrap().unwrap().0, changed)
    };
    let (cycle, exercise, open, changed) = judged(retired, (2, 1));
    let stated = |code| recorded_as(&exercise, last, (&open, code), changed.as_ref());
    assert_eq!(stated(retired), Some(true));
    assert_eq!(stated("Recovery::Waits"), Some(false), "another code");
    let read = tenured(&exercise, open.clone(), changed.as_ref());
    assert_eq!(
        (read.generation, read.session),
        (Some(1), Some(session(1, 2)))
    );
    assert_eq!(tenured(&exercise, open.clone(), None), open);

    let ruled = Cell::new(FAILED);
    super::binding::head_form! {
        ruled.set((true, retired, Some("shown")));
    }
    let (exit, result) = cycle.check(Arm::Event, None);
    assert_eq!((exit, verdict(&result)), (0, ruled.get()));

    for (tenure, what) in [
        ((1, 2), "a role read of the former's tenure"),
        (
            (2, 2),
            "a role read of a tenure that no start of the successor opened",
        ),
    ] {
        let (_cycle, exercise, open, changed) = judged(retired, tenure);
        let read = recorded_as(&exercise, last, (&open, retired), changed.as_ref());
        assert_eq!(read, Some(false), "{what}");
    }
    let (_cycle, exercise, open, changed) = judged(retired, (2, 1));
    let mut unstepped = changed.expect("the generation record");
    unstepped.change.former.attempts = 0;
    assert_eq!(
        tenured(&exercise, open.clone(), Some(&unstepped)),
        open,
        "a change that gives no session of its former"
    );
}

#[test]
fn each_other_open_of_the_former_disk_behind_the_change_reads_check_5() {
    let _quiet = super::binding::spawn_quiet();
    let pattern = pattern();
    let (none, saved, latest) = (HashMap::new(), kept(&pattern, 1), kept(&pattern, 3));
    let once = (0..KEYS).find(|&key| pattern.fate(key) == Fate::Once);
    let hit: HashMap<u64, u64> = once.map(|key| (key, latest[&key])).into_iter().collect();
    type Row<'r> = (
        &'r str,
        OpenRecord,
        Option<(u64, u32)>,
        &'r HashMap<u64, u64>,
    );
    for reach in REACHES {
        let later = (1, reach.former().1 + 1);
        let earlier = Some((1, reach.former().1 - 1)).filter(|tenure| tenure.1 > 0);
        let warm = open_of(Opened::Warm, Some(later));
        let rows: [Row<'_>; 10] = [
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
            ("warm with its saved state", warm, Some(later), &saved),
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
                "a stale session",
                refusal("StaleSession", Some((1, 1))),
                None,
                &none,
            ),
            (
                "a later tenure than the record's",
                refusal(SUPERSEDED, Some(later)),
                None,
                &none,
            ),
            (
                "an earlier tenure than the record's",
                refusal(SUPERSEDED, earlier),
                None,
                &none,
            ),
            (
                "a hit at the successor's version",
                reach.superseded(),
                Some(reach.former()),
                &hit,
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
            assert_eq!(verdict(&result), FAILED, "{row}, {reach:?}");
        }
    }
}

/// The verdict of a return does not take the place of a failure that the scan proved, where the note of the
/// check's refills refuses. The successor took the disk over, wrote nothing and did not stop. The former disk
/// then opens cold under a later tenure of its own generation, which is no return, and its
/// owner serves one key alone, at a version that the ledger's last row of that key removed. Every other
/// filled key misses, and the check hands its caller's note the keys that it is about to refill. Where the
/// note refuses, no refill is sent, and the check reads `check:2`: the hit at the removed version. Where the
/// note takes the keys, the refills go out and the return's verdict stands, `check:5`, as in the rows of the
/// case above. A check that lays the return's verdict over every result reads `check:5` beside the refused
/// note as well, and the hit at the removed version goes unsaid.
#[test]
fn a_return_s_verdict_does_not_cover_a_failure_that_the_scan_proved_where_the_note_of_the_refills_refuses()
 {
    use super::commands::{Put, Seam};
    use super::exercise::Started;
    let _quiet = super::binding::spawn_quiet();
    let pattern = pattern();
    for reach in REACHES {
        // The tenure of the former disk's open: its session rises behind the ledger's last row, which is the
        // former's own, so the check refills behind it.
        let later = (1, reach.former().1 + 1);
        let cycle = replaced(reach);
        // The former disk's start with no clean stop of the successor ahead of it: a cold open behind it owes
        // no warm one, so the check refills what misses.
        cycle.identify(reach.a.0);
        cycle.start(reach.recorded() + 1, &cold(later), None);
        // A key whose last row removes it, with the version of the fill that the removal covers.
        let ledger = cycle.ledger();
        let last = |key: u64| ledger.lines.iter().rev().find(|line| line.key == key);
        let gone = (0..KEYS).find(|&key| last(key).is_some_and(|line| line.op == Op::Invalidate));
        let gone = gone.expect("a key that the ledger's last row of it removes");
        let filled = ledger.lines.iter().rev();
        let filled = filled
            .into_iter()
            .find(|line| line.key == gone && line.op == Op::Fill);
        let held: HashMap<u64, u64> = [(gone, filled.expect("the key's fill").version)].into();
        let checked_under = |refuses: bool| {
            let mut owner = Owner {
                held: held.clone(),
                ..owner(&pattern, later)
            };
            let mut served = Some(&mut owner);
            let listening = |_: &Path| -> Result<bool, String> { Ok(true) };
            let connect = |_: &Exercise, _: &Pattern, _: &Opening| {
                served.take().ok_or_else(|| "no owner answers".to_owned())
            };
            let seen = Seen {
                boot: Some(BOOT.to_owned()),
                host_time: true,
            };
            let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
            let mut publish = |_: &Path, _: &str, _: &[u8], _: Put| Ok(());
            let mut kept = None;
            let noted = Cell::new(0);
            let mut note = |_: (u64, &Started), _: (u64, &Ledger), keys: &[u64]| {
                noted.set(keys.len());
                match refuses {
                    true => Err("the note of the refills refuses".to_owned()),
                    false => Ok(()),
                }
            };
            let seam = Seam::keeping(&mut publish, &mut kept).noting(&mut note);
            let exercise = cycle.judging(Event::Return, Arm::Event);
            let seams = (listening, connect);
            let exit = checked(&exercise, &seen, seams, &mut clock, &mut out, seam);
            let out = String::from_utf8(out).unwrap();
            let result = out.lines().find_map(|line| line.strip_prefix("RESULT "));
            let result: Option<Value> = result.map(|line| serde_json::from_str(line).unwrap());
            (exit, verdict(&result).1.to_owned(), noted.get() > 0)
        };
        assert_eq!(
            checked_under(true),
            (0, "check:2".to_owned(), true),
            "the note refuses, {reach:?}: the hit at the removed version stands"
        );
        assert_eq!(
            checked_under(false),
            (0, "check:5".to_owned(), true),
            "the note takes the keys, {reach:?}: the refills go out and the return's verdict stands"
        );
    }
}

#[test]
fn a_store_s_refusal_that_the_records_of_the_cycle_do_not_hold_reads_check_5() {
    let _quiet = super::binding::spawn_quiet();
    let pattern = pattern();
    let acts = pattern.acts();
    let second = pattern.clone().starting_at(3).unwrap().acts();
    let checked = |cycle: &Cycle, row: &str| {
        let (exit, result) = cycle.check(Arm::Event, None);
        assert_eq!(exit, 0, "{row}, {:?}", cycle.reach);
        assert_eq!(verdict(&result), FAILED, "{row}, {:?}", cycle.reach);
    };
    for reach in REACHES {
        let given = reach.superseded();
        let unchanged = Cycle::new(reach);
        assert_eq!(unchanged.fill(&mut owner(&pattern, (1, 1))), 0);
        unchanged.end(1, Ended::Clean);
        let claimed = refusal(SUPERSEDED, Some((1, 1)));
        unchanged.start(2, &claimed, Some(Ended::Failed));
        checked(&unchanged, "no generation record");

        let successor = returned(reach);
        successor.identify(reach.b.0);
        checked(&successor, "the identity names the successor");

        let unfilled = replaced(reach);
        unfilled.give_back(&given, Some(Ended::Failed));
        checked(&unfilled, "no row of the successor");

        let cut = replaced(reach);
        cut.rows(&second[..second.len() - 1], (2, 1));
        cut.give_back(&given, Some(Ended::Failed));
        checked(&cut, "a cut second pattern");

        let restarted = replaced(reach);
        restarted.rows(&second, (2, 2));
        restarted.give_back(&given, Some(Ended::Failed));
        checked(
            &restarted,
            "second rows under another session than the successor's open",
        );

        let other = Cycle::new(reach);
        other.patterned();
        other.rows(&acts, (1, reach.former().1 + 1));
        other.succeed();
        assert_eq!(other.fill(&mut owner(&pattern, (2, 1))), 0);
        other.give_back(&given, Some(Ended::Failed));
        checked(
            &other,
            "first rows under another session than the former's open",
        );

        let skipped = Cycle::new(reach);
        assert_eq!(skipped.fill(&mut owner(&pattern, (1, 1))), 0);
        let mut change = reach.change();
        change.successor.generation = 3;
        skipped.succeed_under(&change);
        skipped.rows(&second, (3, 1));
        skipped.give_back(&given, Some(Ended::Failed));
        checked(&skipped, "a successor generation that is not the next");

        let beyond = Cycle::new(reach);
        assert_eq!(beyond.fill(&mut owner(&pattern, (1, 1))), 0);
        beyond.succeed_at(&reach.change(), (3, 1));
        beyond.rows(&second, (3, 1));
        beyond.give_back(&given, Some(Ended::Failed));
        checked(
            &beyond,
            "a successor's open one generation beyond the record's",
        );

        let unserved = Cycle::new(reach);
        assert_eq!(unserved.fill(&mut owner(&pattern, (1, 1))), 0);
        let mut later = reach.change();
        later.former.generation = 2;
        later.successor.generation = 3;
        unserved.succeed_under(&later);
        unserved.rows(&second, (3, 1));
        let stated = refusal(SUPERSEDED, Some((2, later.former.attempts)));
        unserved.give_back(&stated, Some(Ended::Failed));
        checked(
            &unserved,
            "a former generation of the record that the first pattern's open did not hold",
        );

        let hidden = refilled(reach);
        let again = reach.recorded() + 2;
        hidden.give_back(&cold((1, reach.former().1 + 1)), Some(Ended::Clean));
        hidden.start(again, &given, Some(Ended::Failed));
        checked(
            &hidden,
            "an accepted open of the former disk ahead of the refusal",
        );

        let attached = refilled(reach);
        let labelled = refusal("OtherDevice", Some((2, 2)));
        attached.give_back(&labelled, Some(Ended::Failed));
        attached.start(again, &given, Some(Ended::Failed));
        checked(&attached, "a refusal by the label ahead of the store's");

        let unpatterned = returned(reach);
        std::fs::remove_file(unpatterned.held().join("cell-pattern")).unwrap();
        let unbound = unpatterned.check(Arm::Event, None);
        assert_eq!(unbound, (2, None), "no pattern record, {reach:?}");
    }
}

#[test]
fn a_stale_session_return_keeps_its_reading_with_no_change_and_fails_beside_one() {
    let _quiet = super::binding::spawn_quiet();
    let pattern = pattern();
    let stale = refusal("StaleSession", Some((1, 1)));
    for reach in REACHES {
        let unchanged = Cycle::new(reach);
        assert_eq!(unchanged.fill(&mut owner(&pattern, (1, 1))), 0);
        unchanged.end(1, Ended::Clean);
        unchanged.start(2, &stale, Some(Ended::Failed));
        let (exit, result) = unchanged.check(Arm::Event, None);
        assert_eq!(exit, 0, "{reach:?}");
        let unshown = (true, "StaleSession", Some("unshown"));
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
        assert_eq!(verdict(&result), FAILED, "a session of another store");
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
        assert_eq!(refused.map(drop), Err(low.to_owned()));
        for arm in [Arm::Event, Arm::Control] {
            assert_eq!(cycle.check(arm, None), (2, None), "{arm:?}, {reach:?}");
        }
    }
}

#[test]
fn a_check_or_a_fill_of_another_event_reads_no_generation_record_and_refills_are_no_pattern() {
    let _quiet = super::binding::spawn_quiet();
    let pattern = pattern();
    for reach in REACHES {
        let stray = Cycle::new(reach);
        assert_eq!(stray.fill(&mut owner(&pattern, (1, 1))), 0);
        drop(stray.recorded_elsewhere());
        let mut a = Owner {
            held: kept(&pattern, 1),
            ..owner(&pattern, (1, 1))
        };
        let (exit, result) = stray.check_under((Event::Plain, Arm::Event), Some(&mut a));
        assert_eq!(exit, 0, "a plain check beside a stray record, {reach:?}");
        assert_eq!(verdict(&result), (true, "Open", None));
        let refused = stray.check_under((Event::Return, Arm::Event), Some(&mut a));
        assert_eq!(refused, (2, None), "a return reads the record, {reach:?}");

        let cycle = replaced(reach);
        let mut b = owner(&pattern, (2, 1));
        let (exit, result) = cycle.check_under((Event::Replace, Arm::Event), Some(&mut b));
        assert_eq!(exit, 0, "the replace check refills, {reach:?}");
        assert_eq!(verdict(&result), (true, "Open", None), "{reach:?}");
        assert_eq!(b.held, kept(&pattern, 1), "the refilled keys, {reach:?}");
        let refilled = cycle.ledger().lines.len();
        assert!(
            refilled > pattern.acts().len(),
            "refill rows stand behind the pattern"
        );
        cycle.give_back(&reach.superseded(), Some(Ended::Failed));
        let (exit, result) = cycle.check(Arm::Event, None);
        assert_eq!(exit, 0, "refill rows are no second pattern, {reach:?}");
        assert_eq!(verdict(&result), FAILED, "{reach:?}");
    }
}

fn rerun(reach: Reach, place: usize) -> (Cycle, u64) {
    let (cycle, pattern) = (Cycle::new(reach), pattern());
    assert_eq!(cycle.fill(&mut owner(&pattern, (1, 1))), 0);
    cycle.end(1, Ended::Clean);
    let (mut next, mut bare) = (2, 0);
    let mut refused_at_its_bind = |at: usize, next: &mut u64| {
        if place == at {
            cycle.bare(*next);
            bare = *next;
            *next += 1;
        }
    };
    refused_at_its_bind(0, &mut next);
    cycle.identify(reach.b.0);
    if !reach.played {
        let blank = refusal("BlankDevice", Some((1, 2)));
        cycle.start(next, &blank, Some(Ended::Failed));
        next += 1;
    }
    cycle.intend();
    cycle.change_at(next, &reach.change());
    refused_at_its_bind(1, &mut next);
    cycle.start(next, &cold((2, 1)), None);
    assert_eq!(cycle.fill(&mut owner(&pattern, (2, 1))), 0, "{reach:?}");
    cycle.end(next, Ended::Clean);
    next += 1;
    cycle.identify(reach.a.0);
    refused_at_its_bind(2, &mut next);
    cycle.start(next, &reach.superseded(), Some(Ended::Failed));
    (cycle, bare)
}

#[test]
fn a_start_refused_at_its_bind_is_passed_over_in_each_reading_of_the_starts() {
    let _quiet = super::binding::spawn_quiet();
    let places = [
        "ahead of the change",
        "at the generation record's ordinal",
        "ahead of the return",
    ];
    for (reach, (place, named)) in REACHES
        .iter()
        .flat_map(|reach| places.iter().enumerate().map(move |place| (*reach, place)))
    {
        let (cycle, _) = rerun(reach, place);
        let (exit, result) = cycle.check(Arm::Event, None);
        assert_eq!(exit, 0, "{named}, {reach:?}");
        let shown = (true, SUPERSEDED, Some("shown"));
        assert_eq!(verdict(&result), shown, "{named}, {reach:?}");

        // An entry counts by its presence, whatever it holds: empty, or ending in a cut line. An owner that was killed
        // ahead of its open record leaves its tenure record, a gated one the record of its last status beside it.
        let own = ["tenure", "killed", "ready", "took", "end"].map(|kind| (kind, ""));
        let entries = super::exercise_tests::ENTERED;
        let entries = entries.map(|kind| [(kind, ""), (kind, "{\"form\":1,\"run\":\"made")]);
        for (kind, entry) in own.iter().chain(entries.as_flattened()) {
            let (entered, bare) = rerun(reach, place);
            match *kind {
                "tenure" | "killed" => {
                    let line = super::exercise::tenure_record(entered.base(), bare);
                    publish(&entered.held(), &record_name("tenure", bare), &line);
                    if *kind == "killed" {
                        publish(&entered.held(), &record_name("status", bare), "");
                    }
                }
                "ready" => {
                    let digest = super::tools::sha256_of(include_bytes!("fixtures/workload.json"));
                    let held = Base {
                        state: entered.held(),
                        ..entered.base().clone()
                    };
                    readied(&held, bare, &digest).unwrap();
                }
                "took" => {
                    let line = super::commands::took_record(bare, BOOT);
                    publish(&entered.held(), &record_name(kind, bare), &line);
                }
                "end" => entered.end(bare, Ended::Failed),
                kind => publish(&entered.held(), &record_name(kind, bare), entry),
            }
            let (exit, result) = entered.check(Arm::Event, None);
            let left = "a start that left a record of an owner or a stop and no open record";
            // A record of the recording disk shows a takeover's cycle, which this check refuses wherever it stands.
            let disk = ["pending", "fence", "overwrite", "readback", "late"].contains(kind);
            match (kind, place) {
                (kind, place) if disk || (place == 2 && !["tenure", "killed"].contains(kind)) => {
                    assert_eq!(
                        (exit, result),
                        (2, None),
                        "{left}, {kind} {entry:?}, {named}, {reach:?}"
                    );
                }
                _ => {
                    assert_eq!(exit, 0, "{kind} {entry:?}, {named}, {reach:?}");
                    assert_eq!(
                        verdict(&result),
                        FAILED,
                        "{left}, {kind} {entry:?}, {named}, {reach:?}"
                    );
                }
            }
        }

        let (unread, bare) = rerun(reach, place);
        let other = Base {
            cycle: unread.base().cycle + 1,
            ..unread.base().clone()
        };
        let line = start_record(&other, bare, BOOT, (1, None, None), true);
        publish(&unread.held(), &record_name("start", bare), &line);
        let (exit, result) = unread.check(Arm::Event, None);
        let another = "a start record that does not read";
        match place {
            2 => assert_eq!((exit, result), (2, None), "{another}, {named}, {reach:?}"),
            _ => {
                assert_eq!(exit, 0, "{named}, {reach:?}");
                assert_eq!(verdict(&result), FAILED, "{another}, {named}, {reach:?}");
            }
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

fn sized(cycle: &Cycle, serial: &str) -> Device {
    Device {
        size: cycle.base().bytes + 4096,
        ..device(cycle.base(), serial)
    }
}

#[test]
fn the_former_disk_under_return_takes_the_identity_record_and_no_other_entry_changes() {
    let _quiet = super::binding::spawn_quiet();
    for reach in REACHES {
        let cycle = stopped(reach);
        let a = sized(&cycle, reach.a.0);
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
fn any_other_disk_event_size_or_directory_leaves_the_identity_record_as_it_stands() {
    let _quiet = super::binding::spawn_quiet();
    for reach in REACHES {
        let cycle = stopped(reach);
        let (a, b) = (sized(&cycle, reach.a.0), sized(&cycle, reach.b.0));
        let third = sized(&cycle, THIRD);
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
        let short = Device {
            size: cycle.base().bytes + 4095,
            ..a.clone()
        };
        untouched(
            Event::Return,
            &short,
            "a former disk below the cycle's bytes",
        );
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
        let a = sized(&unchanged, reach.a.0);
        assert_eq!(presented(&unchanged, Event::Return, &a), (Ok(a), None));
        assert_eq!(listed(&unchanged.held()), standing, "no generation record");
        assert_eq!(admitted(&unchanged, reach.a.0), another(), "{reach:?}");
    }
}

#[test]
fn a_return_start_exits_2_with_nothing_written_where_its_directory_does_not_admit_the_bind() {
    let recorded = super::binding_tests::Bound::on("nvme").recorded.clone();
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
    let twice = |cycle: &Cycle| cycle.recorded_twice();
    let unstepped = |cycle: &Cycle| {
        let mut change = cycle.reach.change();
        change.successor.generation = 3;
        cycle.change(&change);
        "the generation record's successor is not the generation behind its former".to_owned()
    };
    let bound = |_: &Cycle| {
        "a mappings record stands, so the successor's device was not released".to_owned()
    };
    let plants: [(Refusing, Binding, bool); 7] = [
        (staged, Binding::Bind, false),
        (bound, Binding::RemoveThenBind, false),
        (bound, Binding::Bind, true),
        (marked, Binding::Bind, false),
        (elsewhere, Binding::Bind, false),
        (twice, Binding::Bind, false),
        (unstepped, Binding::Bind, false),
    ];
    for (reach, (planted, step, held)) in
        (REACHES.iter()).flat_map(|reach| plants.iter().map(move |plant| (*reach, plant)))
    {
        let cycle = stopped(reach);
        let why = planted(&cycle);
        let a = Device {
            step: *step,
            bound: held.then(|| recorded.clone()),
            ..sized(&cycle, reach.a.0)
        };
        let standing = listed(&cycle.held());
        let (answered, cut) = presented(&cycle, Event::Return, &a);
        let told = format!("{PREFIX}{why}");
        assert_eq!(cut, Some((2, told.clone())), "{reach:?}");
        assert_eq!(answered, Err(told));
        assert_eq!(listed(&cycle.held()), standing, "{why}");
    }
}

#[test]
fn a_generation_record_that_left_its_listing_is_refused_and_a_return_s_ruling_asks_for_shown() {
    let _quiet = super::binding::spawn_quiet();
    let cycle = returned(REACHES[0]);
    let (dir, base) = (cycle.held(), cycle.base());
    let standing = listed_change(&dir, base, &[3])
        .unwrap()
        .expect("the record");
    assert_eq!(standing.change, REACHES[0].change());
    assert_eq!(listed_change(&dir, base, &[]), Ok(None::<Changed>));
    let gone = "cell-generation.7 stood in the listing and stands no longer";
    assert_eq!(listed_change(&dir, base, &[7]), Err(gone.to_owned()));

    let open = Opening::parse(&open_record(base, 4, &REACHES[0].superseded())).unwrap();
    let ruling = |event: Event, arm: Arm| {
        let (_, changed) = patterned(&cycle.judging(event, arm), pattern()).unwrap();
        recorded(&cycle.judging(event, arm), 4, &open, changed.as_ref())
    };
    assert_eq!(ruling(Event::Return, Arm::Event), Some(true));
    assert_eq!(ruling(Event::Return, Arm::Control), None);
    for event in [Event::Plain, Event::Replace, Event::Successor, Event::Cut] {
        assert_eq!(ruling(event, Arm::Event), None, "{event:?}");
    }

    let shown = serde_json::json!({"ok": true, "reason_code": SUPERSEDED, "order": "shown"});
    let unshown = serde_json::json!({"ok": true, "reason_code": SUPERSEDED, "order": "unshown"});
    let failed = serde_json::json!({"ok": false, "reason_code": "check:1"});
    let five = serde_json::json!({"ok": false, "reason_code": "check:5"});
    for result in [&shown, &unshown, &failed] {
        assert_eq!(ruled(result.clone(), None), *result);
        assert_eq!(ruled(result.clone(), Some(false)), five);
    }
    assert_eq!(ruled(shown.clone(), Some(true)), shown);
    assert_eq!(ruled(unshown, Some(true)), five);
    assert_eq!(ruled(failed, Some(true)), five);
}
