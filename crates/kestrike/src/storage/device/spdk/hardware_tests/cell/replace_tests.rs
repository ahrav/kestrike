use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;

use serde_json::{Value, json};

use super::binding::OwnerLock;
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
    Admit, Change, GENERATION, Held, INTENT, Intent, Report, Side, Store, Unsuperseded,
    admitted_now, between_by, change_record, changed, finished_of, intended, intent_record,
    observed_by, recorded, reported, ruled, started_by, succeeded_by, unfinished, witnessed,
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
    lock: OwnerLock,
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
    let lock = OwnerLock::acquire(dir).unwrap();
    Stood {
        scratch,
        base,
        lock,
    }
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

type Stepped = Result<(Held, Held), Unsuperseded>;

#[derive(Default)]
struct Calls {
    held: Cell<u32>,
    stepped: Cell<u32>,
    code: Cell<Option<String>>,
}

fn stepping<'c, L>(before: Held, calls: &'c Calls) -> impl Fn(&L, &str, Admit<'_>) -> Stepped + 'c {
    move |_, volume, admit| {
        calls.stepped.set(calls.stepped.get() + 1);
        let (generation, attempts, code) = admit(&before).map_err(Unsuperseded::Refused)?;
        assert_eq!((generation, attempts), (before.generation, before.attempts));
        calls.code.set(Some(code));
        let after = Held {
            generation: before.generation + 1,
            attempts: 0,
            active: volume.to_owned(),
            label: None,
            ..before.clone()
        };
        Ok((before.clone(), after))
    }
}

fn reading<'c, L>(before: Held, calls: &'c Calls) -> impl Fn(&L) -> Result<Held, String> + 'c {
    move |_| {
        calls.held.set(calls.held.get() + 1);
        Ok(before.clone())
    }
}

struct Ran {
    answered: Result<Device, String>,
    cut: Option<(i32, String)>,
    calls: (u32, u32),
}

type Volumes<'v> = (Option<&'v str>, Option<&'v str>);

fn run_on(stood: &Stood, event: Event, device: &Device, volumes: Volumes<'_>, before: Held) -> Ran {
    let (calls, cut) = (Calls::default(), Cell::new(None));
    let (held, stepped) = (reading(before.clone(), &calls), stepping(before, &calls));
    let store = Store {
        held: &held,
        superseded: &stepped,
    };
    let volumes = (volumes.0.map(str::to_owned), volumes.1.map(str::to_owned));
    let given = (&stood.base, event);
    let answered = succeeded_by(
        Ok(device.clone()),
        given,
        volumes,
        &stood.lock.0,
        &cut,
        &store,
    );
    Ran {
        answered,
        cut: cut.take(),
        calls: (calls.held.get(), calls.stepped.get()),
    }
}

fn run(stood: &Stood, event: Event, given: (&Device, Option<&str>), before: Held) -> Ran {
    run_on(stood, event, given.0, (given.1, None), before)
}

fn refused_on(stood: &Stood, device: &Device, volumes: Volumes<'_>, before: Held) -> (String, u32) {
    let standing = listed(stood.dir());
    let ran = run_on(stood, Event::Replace, device, volumes, before);
    assert_eq!(listed(stood.dir()), standing, "nothing is written");
    assert_eq!(admitted_now(), None);
    let (exit, why) = ran.cut.expect("a refusal");
    assert_eq!(exit, 2, "{why}");
    assert_eq!(ran.answered, Err(why.clone()));
    let why = why.strip_prefix(PREFIX).expect(&why).to_owned();
    (why, ran.calls.0 + ran.calls.1)
}

fn refused(stood: &Stood, given: (&Device, Option<&str>), before: Held, calls: u32) -> String {
    let (why, called) = refused_on(stood, given.0, (given.1, None), before);
    assert_eq!(called, calls);
    why
}

#[test]
fn a_replace_start_on_a_second_device_publishes_the_change_and_then_the_identity() {
    let stood = clean();
    let b = device(&stood.base, B);
    let ran = run(&stood, Event::Replace, (&b, Some(VOLUME_B)), held(1, 1));
    assert_eq!((ran.answered, ran.cut, ran.calls), (Ok(b), None, (1, 1)));
    let intent = concat!(
        "{\"cycle\":4,\"form\":1,",
        "\"former\":{\"attempts\":1,\"generation\":1,",
        "\"label\":\"0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a\",\"owner\":1,",
        "\"serial\":\"vol0a\",\"volume\":\"vol-0a\"},",
        "\"ordinal\":2,\"run\":\"made-run-1\",",
        "\"successor\":{\"serial\":\"vol0b\",\"volume\":\"vol-0b\"}}\n",
    );
    let stands = state::read(stood.dir(), "cell-intent.2").unwrap();
    assert_eq!(stands.as_deref(), Some(intent));
    assert_eq!(
        unfinished(&stood.base),
        Ok(()),
        "the change's record stands"
    );
    let record = concat!(
        "{\"cycle\":4,\"form\":1,",
        "\"former\":{\"attempts\":1,\"generation\":1,\"owner\":1,\"serial\":\"vol0a\"},",
        "\"observed\":false,\"open\":null,\"ordinal\":2,\"report\":\"harness\",",
        "\"run\":\"made-run-1\",",
        "\"successor\":{\"attempts\":0,\"generation\":2,\"owner\":1,\"serial\":\"vol0b\"}}\n",
    );
    let name = record_name(GENERATION, 2);
    assert_eq!(name, "cell-generation.2");
    let read = |name: &str| state::read(stood.dir(), name).unwrap();
    assert_eq!(read(&name).as_deref(), Some(record));
    let line = concat!(
        "{\"bytes\":67108864,\"cycle\":4,\"form\":1,\"namespace\":\"nvme1n1\",",
        "\"run\":\"made-run-1\",\"serial\":\"vol0b\"}\n",
    );
    assert_eq!(read(IDENTITY).as_deref(), Some(line));
    let change = changed(stood.dir(), 2, &stood.base).unwrap().unwrap();
    assert_eq!(
        (change.former.serial.as_str(), change.former.generation),
        (A, 1)
    );
    assert_eq!(
        (
            change.successor.serial.as_str(),
            change.successor.generation
        ),
        (B, 2)
    );
}

#[test]
fn a_start_with_no_event_the_same_device_or_an_empty_directory_makes_no_change() {
    let stood = clean();
    let (a, b) = (device(&stood.base, A), device(&stood.base, B));
    let standing = listed(stood.dir());
    for (event, device) in [(Event::Plain, &b), (Event::Cut, &b), (Event::Replace, &a)] {
        for successor in [None, Some(VOLUME_B)] {
            let volumes = (Some(VOLUME_A), successor);
            let ran = run_on(&stood, event, device, volumes, held(1, 1));
            let unasked = (Ok(device.clone()), None, (0, 0));
            assert_eq!((ran.answered, ran.cut, ran.calls), unasked);
            assert_eq!(listed(stood.dir()), standing, "{event:?}");
            assert_eq!(admitted_now(), None);
        }
    }
    let other = Stood {
        base: Base {
            cycle: stood.base.cycle + 1,
            ..stood.base.clone()
        },
        ..stood
    };
    let ran = run(&other, Event::Replace, (&b, Some(VOLUME_B)), held(1, 1));
    assert_eq!(
        (ran.answered, ran.cut, ran.calls),
        (Ok(b.clone()), None, (0, 0))
    );
    assert_eq!(listed(other.dir()), standing, "another cycle's identity");

    let scratch = Scratch::new();
    let empty = Stood {
        base: base(scratch.path()),
        lock: OwnerLock::acquire(scratch.path()).unwrap(),
        scratch,
    };
    let nothing = listed(empty.dir());
    let ran = run(&empty, Event::Replace, (&b, Some(VOLUME_B)), held(1, 1));
    assert_eq!((ran.answered, ran.cut, ran.calls), (Ok(b), None, (0, 0)));
    assert_eq!(listed(empty.dir()), nothing, "the first start of a cycle");
    let (calls, cut) = (Calls::default(), Cell::new(None));
    let (read, step) = (reading(held(1, 1), &calls), stepping(held(1, 1), &calls));
    let store = Store {
        held: &read,
        superseded: &step,
    };
    let failed = Err("the serial is unreadable".to_owned());
    let given = (&empty.base, Event::Replace);
    let answered = succeeded_by(
        failed.clone(),
        given,
        (None, None),
        &empty.lock.0,
        &cut,
        &store,
    );
    assert_eq!(
        (answered, cut.take(), calls.stepped.get()),
        (failed, None, 0)
    );
}

#[test]
fn the_act_refuses_with_nothing_written_where_the_last_start_did_not_end_by_a_clean_stop() {
    let cold = open_of(Opened::Cold, Some((1, 1)));
    for ended in [None, Some(Ended::Failed)] {
        let stood = stood(&cold, ended);
        let b = device(&stood.base, B);
        let why = refused(&stood, (&b, Some(VOLUME_B)), held(1, 1), 0);
        assert_eq!(why, "start 1 did not end by a clean stop", "{ended:?}");
    }
    let pending = clean();
    let line = super::exercise::pending_end_record(&pending.base, 1);
    publish(pending.dir(), &record_name("end", 1), &line);
    let b = device(&pending.base, B);
    let why = refused(&pending, (&b, Some(VOLUME_B)), held(1, 1), 0);
    assert_eq!(why, "start 1 did not end by a clean stop", "a pending end");
    let untenured = clean();
    std::fs::remove_file(untenured.dir().join("cell-tenure.1")).unwrap();
    let b = device(&untenured.base, B);
    let why = refused(&untenured, (&b, Some(VOLUME_B)), held(1, 1), 0);
    assert_eq!(why, "start 1 left no tenure record");
    let unopened = stood(&open_of(Opened::Refused, None), Some(Ended::Failed));
    let b = device(&unopened.base, B);
    let why = refused(&unopened, (&b, Some(VOLUME_B)), held(1, 1), 0);
    assert_eq!(why, "start 1 left no accepted open record");
}

#[test]
fn the_act_refuses_with_nothing_written_what_its_state_directory_does_not_admit() {
    let b = |stood: &Stood| device(&stood.base, B);
    let stood = clean();
    let why = refused(&stood, (&b(&stood), None), held(1, 1), 0);
    assert_eq!(why, "the device's kind states no volume ahead of its bind");

    let bound = Device {
        step: Binding::Reuse,
        ..b(&stood)
    };
    let why = refused(&stood, (&bound, Some(VOLUME_B)), held(1, 1), 0);
    assert!(why.starts_with("a mappings record stands"), "{why}");

    publish(stood.dir(), UNSTOPPED, BOOT);
    let why = refused(&stood, (&b(&stood), Some(VOLUME_B)), held(1, 1), 0);
    assert!(why.starts_with("a driver's stop was unproven"), "{why}");

    let stood = clean();
    std::fs::remove_dir(stood.dir().join(crate::soak::STORE_DIR)).unwrap();
    let why = refused(&stood, (&b(&stood), Some(VOLUME_B)), held(1, 1), 0);
    assert_eq!(why, "the state directory holds no store directory");

    for staged in [IDENTITY.to_owned(), record_name(GENERATION, 2)] {
        let stood = clean();
        std::fs::write(stood.dir().join(format!("{staged}.tmp")), b"").unwrap();
        let why = refused(&stood, (&b(&stood), Some(VOLUME_B)), held(1, 1), 0);
        assert_eq!(
            why,
            format!("an entry stands at the staging name of {staged}")
        );
    }
}

#[test]
fn the_act_refuses_with_nothing_written_a_shard_record_that_is_not_the_former_devices() {
    type Plant = fn(&mut Held);
    let plants: [(&str, Plant); 7] = [
        ("holds no committed label", |held| held.label = None),
        ("states shared reach", |held| held.single = false),
        ("names another host its owner", |held| held.own = false),
        ("names the successor's volume active", |held| {
            held.active = VOLUME_B.to_owned();
        }),
        ("names another tenure", |held| held.attempts = 2),
        ("names another tenure", |held| held.generation = 2),
        (
            "names another volume active than the former device's",
            |held| {
                held.active = "vol-0c".to_owned();
            },
        ),
    ];
    for (named, plant) in plants {
        let stood = clean();
        let mut before = held(1, 1);
        plant(&mut before);
        let b = device(&stood.base, B);
        let why = refused(&stood, (&b, Some(VOLUME_B)), before, 1);
        let record = why.strip_prefix("the store's shard record ").expect(&why);
        assert!(record.starts_with(named), "{why}");
    }
}

#[test]
fn a_state_directory_takes_one_change_and_refuses_the_device_that_comes_back() {
    let stood = clean();
    let (a, b) = (device(&stood.base, A), device(&stood.base, B));
    let ran = run(&stood, Event::Replace, (&b, Some(VOLUME_B)), held(1, 1));
    assert_eq!((ran.answered, ran.cut), (Ok(b), None));
    started(
        stood.dir(),
        &stood.base,
        2,
        &open_of(Opened::Cold, Some((2, 1))),
        Some(Ended::Clean),
    );
    let after = Held {
        active: VOLUME_B.to_owned(),
        ..held(2, 1)
    };
    let c = device(&stood.base, "vol0c");
    for (device, volume) in [(&a, "vol-0a"), (&c, "vol-0c")] {
        let why = refused(&stood, (device, Some(volume)), after.clone(), 0);
        let stands = "cell-generation.2 stands, and a state directory takes one generation change";
        assert_eq!(why, stands);
    }
}

#[test]
fn a_step_that_fails_or_a_record_that_cannot_be_published_ends_the_start_with_exit_1() {
    let stood = clean();
    let b = device(&stood.base, B);
    let (cut, calls) = (Cell::new(None), Calls::default());
    let volumes = || (Some(VOLUME_B.to_owned()), None);
    let failing = |_: &_, _: &str, _: Admit<'_>| -> Stepped {
        Err(Unsuperseded::Failed("the store's step: Retry".to_owned()))
    };
    let read = reading(held(1, 1), &calls);
    let store = Store {
        held: &read,
        superseded: &failing,
    };
    let given = (&stood.base, Event::Replace);
    let answered = succeeded_by(Ok(b.clone()), given, volumes(), &stood.lock.0, &cut, &store);
    let why = format!("{PREFIX}the store's step: Retry");
    assert_eq!(answered, Err(why.clone()));
    assert_eq!(cut.take(), Some((1, why)));

    let cut_at = "cell-intent.2 stands with no generation record of its change: the cycle is cut";
    assert_eq!(unfinished(&stood.base), Err(cut_at.to_owned()));

    let stood = clean();
    let given = (&stood.base, Event::Replace);
    let step = stepping(held(1, 1), &calls);
    let taking = |lock: &_, volume: &str, admit: Admit<'_>| -> Stepped {
        let stepped = step(lock, volume, admit);
        std::fs::create_dir(stood.dir().join("cell-generation.2")).unwrap();
        stepped
    };
    let store = Store {
        held: &read,
        superseded: &taking,
    };
    let answered = succeeded_by(Ok(b), given, volumes(), &stood.lock.0, &cut, &store);
    let (exit, why) = cut.take().expect("a failure");
    assert_eq!((exit, answered), (1, Err(why.clone())));
    assert!(
        why.starts_with(&format!("{PREFIX}cell-generation.2: ")),
        "{why}"
    );
    assert!(
        stood.dir().join("cell-generation.2").is_dir(),
        "the entry stays"
    );
    let named = state::read(stood.dir(), IDENTITY).unwrap().unwrap();
    assert!(named.contains(A), "the identity record stays the former's");
    assert!(unfinished(&stood.base).is_err(), "the cycle is cut");

    let stood = clean();
    let given = (&stood.base, Event::Replace);
    let step = stepping(held(1, 1), &calls);
    let other = identity(&stood.base, "vol0c", NODE);
    let moving = |lock: &_, volume: &str, admit: Admit<'_>| -> Stepped {
        let stepped = step(lock, volume, admit);
        publish(stood.dir(), "cell-generation.2", "another writer's bytes");
        stepped
    };
    let store = Store {
        held: &read,
        superseded: &moving,
    };
    let b = device(&stood.base, B);
    let answered = succeeded_by(Ok(b.clone()), given, volumes(), &stood.lock.0, &cut, &store);
    let (exit, why) = cut.take().expect("a failure");
    assert_eq!((exit, answered), (1, Err(why.clone())));
    let kept = state::read(stood.dir(), "cell-generation.2").unwrap();
    assert_eq!(kept.as_deref(), Some("another writer's bytes"), "{why}");

    let stood = clean();
    let given = (&stood.base, Event::Replace);
    let renaming = |_: &_| -> Result<Held, String> {
        publish(stood.dir(), IDENTITY, &other);
        Ok(held(1, 1))
    };
    let step = stepping(held(1, 1), &calls);
    let store = Store {
        held: &renaming,
        superseded: &step,
    };
    let observed = (Some(VOLUME_A.to_owned()), Some(VOLUME_B.to_owned()));
    let answered = succeeded_by(Ok(b), given, observed, &stood.lock.0, &cut, &store);
    let moved = format!("{PREFIX}cell-identity changed behind its admission");
    assert_eq!(answered, Err(moved.clone()));
    assert_eq!(cut.take(), Some((1, moved)));
    let standing = state::read(stood.dir(), IDENTITY).unwrap();
    assert_eq!(standing, Some(other), "the other writer's identity stays");
    assert_eq!(admitted_now(), None);
}

#[test]
fn a_replace_start_of_a_stated_kind_names_the_successor_and_leaves_the_generation() {
    let stood = clean();
    let b = device(&stood.base, B);
    let volumes = (Some(VOLUME_A), Some(VOLUME_B));
    let (why, calls) = refused_on(&stood, &b, (Some("vol-0c"), Some(VOLUME_B)), held(1, 1));
    assert_eq!(calls, 1);
    let named = "the store's shard record names another volume than the cache's name";
    assert_eq!(why, named);
    let (why, _) = refused_on(&stood, &b, (Some(VOLUME_A), Some(VOLUME_A)), held(1, 1));
    assert_eq!(
        why,
        "the store's shard record names the successor's volume active"
    );
    let (why, _) = refused_on(&stood, &b, volumes, held(1, 2));
    assert!(why.ends_with("names another tenure than the last start's open record"));

    std::fs::write(stood.dir().join("cell-generation.3.tmp"), b"").unwrap();
    let (why, calls) = refused_on(&stood, &b, volumes, held(1, 1));
    let staged = "an entry stands at the staging name of cell-generation.3";
    assert_eq!((why.as_str(), calls), (staged, 0));
    std::fs::remove_file(stood.dir().join("cell-generation.3.tmp")).unwrap();

    let ran = run_on(&stood, Event::Replace, &b, volumes, held(1, 1));
    assert_eq!((ran.answered, ran.cut, ran.calls), (Ok(b), None, (1, 0)));
    let line = concat!(
        "{\"bytes\":67108864,\"cycle\":4,\"form\":1,\"namespace\":\"nvme1n1\",",
        "\"run\":\"made-run-1\",\"serial\":\"vol0b\"}\n",
    );
    let read = state::read(stood.dir(), IDENTITY).unwrap();
    assert_eq!(read.as_deref(), Some(line));
    assert_eq!(changed(stood.dir(), 2, &stood.base), Ok(None));
    let intent = Intent {
        ordinal: 2,
        former: Side {
            serial: A.to_owned(),
            generation: 1,
            owner: 1,
            attempts: 1,
        },
        active: VOLUME_A.to_owned(),
        label: LABEL.to_owned(),
        successor: B.to_owned(),
        volume: VOLUME_B.to_owned(),
    };
    assert_eq!(admitted_now(), Some(intent.clone()));
    assert_eq!(intended(stood.dir(), 2, &stood.base), Ok(Some(intent)));
    let cut = "cell-intent.2 stands with no generation record of its change: the cycle is cut";
    assert_eq!(unfinished(&stood.base), Err(cut.to_owned()));
}

#[test]
fn a_device_below_the_cycle_s_bytes_and_one_block_is_left_to_the_size_refusal() {
    let stood = clean();
    let standing = listed(stood.dir());
    for volumes in [(Some(VOLUME_B), None), (Some(VOLUME_A), Some(VOLUME_B))] {
        let small = Device {
            size: stood.base.bytes + 4095,
            ..device(&stood.base, B)
        };
        let ran = run_on(&stood, Event::Replace, &small, volumes, held(1, 1));
        assert_eq!(
            (ran.answered, ran.cut, ran.calls),
            (Ok(small), None, (0, 0))
        );
        assert_eq!(listed(stood.dir()), standing, "{volumes:?}");
        assert_eq!(admitted_now(), None);
    }
    let fitting = Device {
        size: stood.base.bytes + 4096,
        ..device(&stood.base, B)
    };
    let ran = run(
        &stood,
        Event::Replace,
        (&fitting, Some(VOLUME_B)),
        held(1, 1),
    );
    assert_eq!(
        (ran.answered, ran.cut, ran.calls),
        (Ok(fitting), None, (1, 1))
    );
}

struct Lost {
    stood: Stood,
    admitted: Intent,
}

type Stepping = (u32, u32, Option<String>);

fn lost(open: &OpenRecord, ended: Option<Ended>) -> Lost {
    let stood = clean();
    let b = device(&stood.base, B);
    let volumes = (Some(VOLUME_A), Some(VOLUME_B));
    let ran = run_on(&stood, Event::Replace, &b, volumes, held(1, 1));
    assert_eq!(ran.cut, None);
    let admitted = admitted_now().expect("the successor is admitted");
    started(stood.dir(), &stood.base, 2, open, ended);
    Lost { stood, admitted }
}

fn blank() -> OpenRecord {
    OpenRecord {
        reason_code: "BlankDevice".to_owned(),
        ..open_of(Opened::Refused, Some((1, 2)))
    }
}

impl Lost {
    fn observed(&self, before: Held, now_us: Option<u64>) -> (Result<(), Unsuperseded>, Stepping) {
        let calls = Calls::default();
        let (base, lock) = (&self.stood.base, &self.stood.lock.0);
        let ended = {
            let (read, step) = (reading(before.clone(), &calls), stepping(before, &calls));
            let store = Store {
                held: &read,
                superseded: &step,
            };
            observed_by(base, lock, &self.admitted, (BOOT, now_us), &store)
        };
        let stepped = (calls.held.get(), calls.stepped.get(), calls.code.take());
        (ended, stepped)
    }

    fn refused(&self, before: Held) -> String {
        let standing = listed(self.stood.dir());
        let (ended, stepped) = self.observed(before, Some(9));
        assert_eq!(listed(self.stood.dir()), standing, "nothing is written");
        assert_eq!(stepped.2, None, "the store takes no report");
        match ended {
            Err(Unsuperseded::Refused(why)) => why,
            ended => panic!("{ended:?}"),
        }
    }
}

#[test]
fn a_refused_open_of_a_blank_device_changes_the_generation_and_records_that_open() {
    let observed = lost(&blank(), Some(Ended::Failed));
    let (ended, stepped) = observed.observed(held(1, 2), Some(7_000_001));
    assert_eq!(ended, Ok(()));
    assert_eq!(stepped, (0, 1, Some("BlankDevice".to_owned())));
    let record = concat!(
        "{\"cycle\":4,\"form\":1,",
        "\"former\":{\"attempts\":2,\"generation\":1,\"owner\":1,\"serial\":\"vol0a\"},",
        "\"observed\":true,",
        "\"open\":{\"code\":\"BlankDevice\",\"elapsed_us\":7000000,\"ordinal\":2},",
        "\"ordinal\":3,\"report\":\"open\",\"run\":\"made-run-1\",",
        "\"successor\":{\"attempts\":0,\"generation\":2,\"owner\":1,\"serial\":\"vol0b\"}}\n",
    );
    let read = state::read(observed.stood.dir(), "cell-generation.3").unwrap();
    assert_eq!(read.as_deref(), Some(record));
    let unread = lost(&blank(), Some(Ended::Failed));
    let (ended, _) = unread.observed(held(1, 2), None);
    assert_eq!(ended, Ok(()));
    let change = changed(unread.stood.dir(), 3, &unread.stood.base)
        .unwrap()
        .unwrap();
    let report = Report::Open {
        ordinal: 2,
        code: "BlankDevice".to_owned(),
        elapsed_us: None,
    };
    assert_eq!(change.report, report, "an unread clock states no time");
}

#[test]
fn an_open_that_reads_no_lost_disk_or_a_store_that_moved_leaves_the_generation() {
    let reads = "start 2's open record reads";
    let lost_as = "and a blank disk reads refused BlankDevice";
    for code in ["OtherDevice", "StaleSession", "store", "Attach"] {
        let open = OpenRecord {
            reason_code: code.to_owned(),
            ..blank()
        };
        let why = lost(&open, Some(Ended::Failed)).refused(held(1, 2));
        assert_eq!(why, format!("{reads} refused {code}, {lost_as}"));
    }
    let cold = open_of(Opened::Cold, Some((1, 2)));
    let why = lost(&cold, None).refused(held(1, 2));
    assert_eq!(
        why,
        format!("{reads} cold Open, {lost_as}"),
        "a disk that opened"
    );

    let why = lost(&blank(), None).refused(held(1, 2));
    assert_eq!(why, "the owner of start 2 left no failed end record");
    let why = lost(&blank(), Some(Ended::Clean)).refused(held(1, 2));
    assert_eq!(why, "the owner of start 2 left no failed end record");

    let moved = lost(&blank(), Some(Ended::Failed));
    let why = moved.refused(held(1, 3));
    let named = "the store's shard record names another tenure than the last start's open record";
    assert_eq!(why, named, "the store moved behind the open");
    let why = moved.refused(Held {
        label: None,
        ..held(1, 2)
    });
    assert_eq!(why, "the store's shard record holds no committed label");
    let other = concat!(
        "the store's shard record names another generation, active volume or label ",
        "than cell-intent.2",
    );
    let why = moved.refused(Held {
        active: "vol-0c".to_owned(),
        ..held(1, 2)
    });
    assert_eq!(why, other, "another active volume than the intent's");
    let why = moved.refused(Held {
        label: Some("0b".repeat(16)),
        ..held(1, 2)
    });
    assert_eq!(why, other, "another label than the intent's");
    let rewritten = Intent {
        volume: "vol-0c".to_owned(),
        ..moved.admitted.clone()
    };
    let line = intent_record(&moved.stood.base, &rewritten);
    publish(moved.stood.dir(), &record_name(INTENT, 2), &line);
    let why = moved.refused(held(1, 2));
    assert_eq!(why, "cell-intent.2 is not the record this start wrote");

    for staged in ["cell-generation.3", "cell-generation.3.tmp"] {
        let taken = lost(&blank(), Some(Ended::Failed));
        std::fs::write(taken.stood.dir().join(staged), b"").unwrap();
        let why = taken.refused(held(1, 2));
        assert!(why.contains("cell-generation.3"), "{staged}: {why}");
    }

    let untenured = lost(&blank(), Some(Ended::Failed));
    std::fs::remove_file(untenured.stood.dir().join("cell-tenure.2")).unwrap();
    assert_eq!(
        untenured.refused(held(1, 2)),
        "start 2 left no tenure record"
    );

    let mut launched = lost(&blank(), Some(Ended::Failed));
    launched.stood.base.launch = Some(super::inputs::Launch {
        id: "0123456789abcdef0123456789abcdef".to_owned(),
        state: (0, 0),
    });
    let why = launched.refused(held(1, 2));
    assert_eq!(why, "cell-open.2 is no open record of this launch");

    let later = lost(&blank(), Some(Ended::Failed));
    let third = start_record(&later.stood.base, 3, BOOT, (1, None, None), true);
    publish(later.stood.dir(), &record_name("start", 3), &third);
    let why = later.refused(held(1, 2));
    assert_eq!(why, "start 2 reached its owner and is not the last start");

    let marked = lost(&blank(), Some(Ended::Failed));
    publish(marked.stood.dir(), UNSTOPPED, BOOT);
    let why = marked.refused(held(1, 2));
    assert!(why.starts_with("a driver's stop was unproven"), "{why}");

    let bound = lost(&blank(), Some(Ended::Failed));
    std::fs::write(bound.stood.dir().join("mappings"), b"format=4\n").unwrap();
    let why = bound.refused(held(1, 2));
    let stands = "a mappings record stands, so start 2 did not hand its device back";
    assert!(
        why.contains("mappings") && why != stands,
        "an unread record: {why}"
    );

    let unnamed = lost(&blank(), Some(Ended::Failed));
    let former = identity(&unnamed.stood.base, A, NODE);
    publish(unnamed.stood.dir(), IDENTITY, &former);
    let why = unnamed.refused(held(1, 2));
    let named = "the identity record names another device than the successor";
    assert_eq!(why, named);
}

#[test]
fn a_start_that_admits_a_successor_runs_a_second_pass_under_the_successor_s_cache_name() {
    let name = "KESTRIKE_CELL_VOLUME";
    let var = |asked: &str| (asked == name).then(|| std::ffi::OsString::from(VOLUME_A));
    let stood = clean();
    let b = device(&stood.base, B);
    let seen = std::cell::RefCell::new(Vec::new());
    let admitting = |var: super::commands::Var<'_>| {
        let volume = var(name).and_then(|volume| volume.into_string().ok());
        seen.borrow_mut().push(volume);
        if seen.borrow().len() > 1 {
            return 0;
        }
        let volumes = (Some(VOLUME_A), Some(VOLUME_B));
        let ran = run_on(&stood, Event::Replace, &b, volumes, held(1, 1));
        assert_eq!(ran.cut, None);
        reported(&Err(Vec::new()));
        1
    };
    let between = Cell::new(0);
    let changed = |admitted: &Intent| {
        between.set(between.get() + 1);
        assert_eq!((admitted.volume.as_str(), admitted.ordinal), (VOLUME_B, 2));
        Ok(())
    };
    let successor = || (name, Ok(Some(VOLUME_B.to_owned())));
    let none = || None;
    assert_eq!(
        started_by(&var, &admitting, successor(), (&none, &changed)),
        0
    );
    let passes = [Some(VOLUME_A.to_owned()), Some(VOLUME_B.to_owned())];
    assert_eq!((seen.take(), between.get()), (passes.to_vec(), 1));

    let named = |var: super::commands::Var<'_>| {
        let volume = var(name).and_then(|volume| volume.into_string().ok());
        seen.borrow_mut().push(volume);
        3
    };
    let finished = || Some(VOLUME_B.to_owned());
    let ended = started_by(&var, &named, successor(), (&finished, &changed));
    let one = [Some(VOLUME_B.to_owned())];
    assert_eq!((ended, seen.take(), between.get()), (3, one.to_vec(), 1));
    let ended = started_by(&var, &named, (name, Ok(None)), (&finished, &changed));
    let one = [Some(VOLUME_A.to_owned())];
    assert_eq!((ended, seen.take(), between.get()), (3, one.to_vec(), 1));

    let plain = |_: super::commands::Var<'_>| {
        seen.borrow_mut().push(None);
        1
    };
    assert_eq!(started_by(&var, &plain, successor(), (&none, &changed)), 1);
    assert_eq!(
        (seen.take().len(), between.get()),
        (1, 1),
        "no admission, one pass"
    );
    for (exit, unopened) in [
        (0, Ok(())),
        (1, Err(vec!["standard output: TimedOut".to_owned()])),
        (
            1,
            Err(vec!["the unit ended with no open record".to_owned()]),
        ),
    ] {
        let stood = clean();
        let unreported = |_: super::commands::Var<'_>| {
            seen.borrow_mut().push(None);
            let volumes = (Some(VOLUME_A), Some(VOLUME_B));
            let ran = run_on(&stood, Event::Replace, &b, volumes, held(1, 1));
            assert_eq!(ran.cut, None);
            reported(&unopened);
            exit
        };
        assert_eq!(
            started_by(&var, &unreported, successor(), (&none, &changed)),
            exit
        );
        let single = (seen.take().len(), between.get(), admitted_now());
        assert_eq!(single, (1, 1, None), "{unopened:?}: one pass and no step");
    }
    let unnamed = (
        name,
        Err("KESTRIKE_CELL_SUCCESSOR_VOLUME: a cache's name".to_owned()),
    );
    assert_eq!(started_by(&var, &plain, unnamed, (&none, &changed)), 2);
    assert_eq!(
        seen.take().len(),
        0,
        "a refused successor name runs no pass"
    );

    for (ended, exit) in [
        (Unsuperseded::Refused("the open".to_owned()), 2),
        (Unsuperseded::Failed("the step".to_owned()), 1),
    ] {
        let stood = clean();
        let admitting = |_: super::commands::Var<'_>| {
            seen.borrow_mut().push(None);
            let volumes = (Some(VOLUME_A), Some(VOLUME_B));
            let ran = run_on(&stood, Event::Replace, &b, volumes, held(1, 1));
            assert_eq!(ran.cut, None);
            reported(&Err(Vec::new()));
            1
        };
        let cut = |_: &Intent| Err(ended.clone());
        assert_eq!(
            started_by(&var, &admitting, successor(), (&none, &cut)),
            exit
        );
        assert_eq!(seen.take().len(), 1, "no second pass behind {ended:?}");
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
fn a_start_behind_a_first_pass_that_reached_no_owner_goes_on_under_the_standing_intent() {
    let volumes = (Some(VOLUME_A), Some(VOLUME_B));
    let admitted_once = || {
        let stood = clean();
        let b = device(&stood.base, B);
        let ran = run_on(&stood, Event::Replace, &b, volumes, held(1, 1));
        assert_eq!(ran.cut, None);
        let admitted = admitted_now().expect("the successor is admitted");
        let alone = start_record(&stood.base, 2, BOOT, (1, None, None), true);
        publish(stood.dir(), &record_name("start", 2), &alone);
        (stood, b, admitted)
    };
    let cut = "cell-intent.2 stands with no generation record of its change: the cycle is cut";

    let (stood, b, admitted) = admitted_once();
    assert_eq!(unfinished(&stood.base), Err(cut.to_owned()));
    let standing = listed(stood.dir());
    let ran = run_on(&stood, Event::Replace, &b, volumes, held(1, 1));
    assert_eq!(
        (ran.answered, ran.cut, ran.calls),
        (Ok(b.clone()), None, (1, 0))
    );
    assert_eq!(admitted_now(), Some(admitted.clone()));
    assert_eq!(
        listed(stood.dir()),
        standing,
        "the next pass writes nothing ahead of its bind"
    );

    started(stood.dir(), &stood.base, 3, &blank(), Some(Ended::Failed));
    let resumed = Lost { stood, admitted };
    let (ended, stepped) = resumed.observed(held(1, 2), Some(7_000_001));
    assert_eq!(ended, Ok(()));
    assert_eq!(stepped.2.as_deref(), Some("BlankDevice"));
    let (dir, base) = (resumed.stood.dir(), &resumed.stood.base);
    let made = changed(dir, 4, base)
        .unwrap()
        .expect("the generation record");
    let first = match made.report {
        Report::Open { ordinal, .. } => ordinal,
        Report::Harness => 0,
    };
    assert_eq!(
        first, 3,
        "the report names the start that read the lost disk"
    );
    assert_eq!(unfinished(base), Ok(()));

    type Moved = fn(&Stood, &mut Device, &mut Held) -> Volumes<'static>;
    let moved: [(&str, Moved); 10] = [
        ("a tenure record", |stood, _, _| {
            let tenure = tenure_record(&stood.base, 2);
            publish(stood.dir(), &record_name("tenure", 2), &tenure);
            (Some(VOLUME_A), Some(VOLUME_B))
        }),
        ("an open record", |stood, _, _| {
            let open = open_record(&stood.base, 2, &blank());
            publish(stood.dir(), &record_name("open", 2), &open);
            (Some(VOLUME_A), Some(VOLUME_B))
        }),
        ("other attempts", |_, _, held| {
            held.attempts = 2;
            (Some(VOLUME_A), Some(VOLUME_B))
        }),
        ("another generation", |_, _, held| {
            held.generation = 2;
            (Some(VOLUME_A), Some(VOLUME_B))
        }),
        ("another label", |_, _, held| {
            held.label = Some("0b".repeat(16));
            (Some(VOLUME_A), Some(VOLUME_B))
        }),
        ("another owner", |_, _, held| {
            held.owner = 2;
            (Some(VOLUME_A), Some(VOLUME_B))
        }),
        ("another device", |_, device, _| {
            device.serial = "vol0c".to_owned();
            (Some(VOLUME_A), Some(VOLUME_B))
        }),
        ("a mappings record", |_, device, _| {
            device.step = Binding::Reuse;
            (Some(VOLUME_A), Some(VOLUME_B))
        }),
        ("another successor name", |_, _, _| {
            (Some(VOLUME_A), Some("vol-0c"))
        }),
        ("no successor name", |_, _, _| (Some(VOLUME_A), None)),
    ];
    for (what, moved) in moved {
        let (stood, mut b, _) = admitted_once();
        let mut before = held(1, 1);
        let volumes = moved(&stood, &mut b, &mut before);
        let standing = listed(stood.dir());
        let ran = run_on(&stood, Event::Replace, &b, volumes, before);
        assert_eq!(
            (ran.answered, ran.cut),
            (Err(cut.to_owned()), None),
            "{what}"
        );
        assert_eq!(ran.calls.1, 0, "{what}: no step");
        assert_eq!(admitted_now(), None, "{what}");
        assert_eq!(listed(stood.dir()), standing, "{what}: nothing is written");
    }
    let (stood, b, _) = admitted_once();
    let ran = run_on(&stood, Event::Plain, &b, volumes, held(1, 1));
    assert_eq!(
        (ran.answered, ran.cut),
        (Err(cut.to_owned()), None),
        "another event"
    );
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
        },
        Report::Open {
            ordinal: 2,
            code: "OtherDevice".to_owned(),
            elapsed_us: Some(7_000_000),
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
fn a_finished_change_names_the_successor_s_volume_for_a_later_start_on_the_successor() {
    let stood = clean();
    let (dir, base) = (stood.dir(), &stood.base);
    assert_eq!(finished_of(base), None, "no intent");
    let intent = Intent {
        ordinal: 2,
        former: change().former,
        active: VOLUME_A.to_owned(),
        label: LABEL.to_owned(),
        successor: B.to_owned(),
        volume: VOLUME_B.to_owned(),
    };
    publish(dir, &record_name(INTENT, 2), &intent_record(base, &intent));
    publish(dir, IDENTITY, &identity(base, B, NODE));
    assert_eq!(
        finished_of(base),
        None,
        "an intent with no generation record"
    );
    publish(
        dir,
        &record_name(GENERATION, 3),
        &change_record(base, 3, &observed()),
    );
    assert_eq!(finished_of(base), Some(VOLUME_B.to_owned()));
    publish(dir, IDENTITY, &identity(base, A, NODE));
    assert_eq!(finished_of(base), None, "the former's identity");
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
    assert_eq!(witnessed(&event, pattern, &whole), Ok(()));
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
        assert_eq!(witnessed(&event, pattern, ledger), Err((*why).to_owned()));
        assert_eq!(witnessed(&control, pattern, ledger), Ok(()), "{why}");
        assert_eq!(witnessed(&plain, pattern, ledger), Ok(()), "{why}");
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
        mut b: Disk<'_>,
    ) -> (Result<Value, String>, HashMap<u64, u64>) {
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
        (judged.map(|(result, _, _)| result), b.held)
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
        "let(given,volume)=((base,exercise.event),binder.stated_volume());",
        "super::replace::succeeded(probed,given,volume,lock,&replaced)};",
        "#[cfg(test)]letprobed=super::returned::readmitted(probed,(base,exercise.event),&replaced);",
        "probed});",
        "#[cfg(test)]ifletSome((exit,reason))=replaced.take(){returnexited(exit,&reason);}",
    );
    assert_eq!(launched.matches(probe).count(), 1, "{launched}");
    let locked = launched.find("letcycle=matchidle_with_room(cycle,units,base){");
    assert!(locked.is_some_and(|locked| Some(locked) < launched.find(probe)));
    let recorded = launched.find("letrecord=start_record(base,ordinal,");
    assert!(launched.find(probe) < recorded, "{launched}");
    let told = "#[cfg(test)]super::replace::reported(&unopened);drop(cycle);exit_told(unopened)";
    assert!(launched.ends_with(told), "{launched}");

    let checked = body_of(source, "\npub(crate) fn checked<");
    let places = [
        "letchanged=matchsuper::replace::recorded(exercise,last,&opening){",
        "ledgered(exercise,&pattern,&opening,(peered,boundary))",
        "ifletErr(reason)=super::replace::witnessed(exercise,&pattern,&ledger){returnusage(&reason);}",
        "connect(exercise,&pattern,&opening)",
        "letresult=super::replace::ruled(result,changed);letreport=check_report(",
    ]
    .map(|text| checked.find(text));
    let ordered = places.windows(2).all(|pair| pair[0] < pair[1]);
    assert!(places[0].is_some() && ordered, "{places:?}");
    let refused = "Ok(changed)=>changed,Err(reason)=>returnusage(&reason),};";
    assert_eq!(checked.matches(refused).count(), 1, "{checked}");
}

#[test]
fn the_step_between_the_passes_runs_under_the_lifecycle_lock_and_the_owner_lock() {
    use super::commands::{BUSY, lifecycle, own_euid};
    use super::exercise::OWNER_LOCK;
    use std::os::unix::fs::DirBuilderExt;
    let scratch = super::commands_tests::state_scratch();
    let state = scratch.path().join("state");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&state)
        .unwrap();
    let pairs = [
        ("RUN", "made-run-1"),
        ("CYCLE", "4"),
        ("DEVICE", "/dev/nvme1n1"),
        ("BYTES", "1073741824"),
        ("STATE", state.to_str().unwrap()),
        ("LIMIT_S", "160"),
        ("WC_MANIFEST", "/etc/kestrike/wc.json"),
        ("WORKLOAD", "/etc/kestrike/workload.json"),
        ("SEED", "7"),
    ];
    let vars: HashMap<String, String> = (pairs.iter())
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), (*value).to_owned()))
        .collect();
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let ran = Cell::new(0);
    let held = |name: &str| {
        let file = std::fs::File::open(state.join(name)).unwrap();
        matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
    };
    let taken = || {
        let second = lifecycle(&state).map(drop).map_err(|error| error.kind());
        second == Err(std::io::ErrorKind::WouldBlock)
    };
    const FIRST: &str = "fedcba9876543210fedcba9876543210";
    let first = || {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(&state).unwrap();
        super::inputs::Launch {
            id: FIRST.to_owned(),
            state: (meta.dev(), meta.ino()),
        }
    };
    let locked = |_: &OwnerLock, base: &Base, boot: &str| {
        ran.set(ran.get() + 1);
        let launch = base.launch.as_ref().map(|launch| launch.id.as_str());
        assert_eq!(
            launch,
            Some(FIRST),
            "the records are read as the first pass's launch"
        );
        assert_eq!(
            (base.run.as_str(), base.cycle, boot),
            ("made-run-1", 4, BOOT)
        );
        let same = std::fs::canonicalize(&base.state).unwrap();
        assert_eq!(same, std::fs::canonicalize(&state).unwrap());
        assert!(taken(), "the lifecycle lock is held through the step");
        assert!(held(OWNER_LOCK), "the owner lock is held through the step");
        Ok(())
    };
    let boot = || Some(BOOT.to_owned());
    let text = |ended: Unsuperseded| format!("{ended:?}");
    let stepped = || between_by(&var, (own_euid(), boot()), Some(first()), &locked).map_err(text);
    let ended = super::measure_steps_tests::freed(stepped);
    assert_eq!((ended, ran.get()), (Ok(()), 1));
    // A child that another case forks while a lock is held keeps that lock until its exec.
    let nap = || std::thread::sleep(std::time::Duration::from_millis(5));
    let released = (0..400).any(|_| {
        let released = !taken() && !held(OWNER_LOCK);
        released || {
            nap();
            false
        }
    });
    assert!(released, "both locks end with the step");

    let taken = lifecycle(&state).unwrap();
    let ended = between_by(&var, (own_euid(), boot()), None, &locked);
    assert_eq!(ended, Err(Unsuperseded::Refused(BUSY.to_owned())));
    drop(taken);
    let behind = |boot: Option<&str>, elsewhere: bool| {
        for _ in 0..400 {
            let launch = elsewhere.then(|| super::inputs::Launch {
                id: "0123456789abcdef0123456789abcdef".to_owned(),
                state: (0, 0),
            });
            let boot = boot.map(str::to_owned);
            let ended = between_by(&var, (own_euid(), boot), launch, &locked);
            if ended != Err(Unsuperseded::Refused(BUSY.to_owned())) {
                return ended;
            }
            nap();
        }
        panic!("the lifecycle lock stayed held behind its drop")
    };
    let ended = behind(Some(BOOT), true);
    let other = "the state directory is another than the first owner's start held";
    assert_eq!(ended, Err(Unsuperseded::Refused(other.to_owned())));
    let ended = behind(None, false);
    let unread = "the host's boot id is unreadable";
    assert_eq!(ended, Err(Unsuperseded::Refused(unread.to_owned())));
    assert_eq!(ran.get(), 1, "a refusal ahead of the step runs no step");
}

#[test]
fn the_kind_s_start_and_the_step_between_its_passes_hold_their_calls_by_their_text() {
    let entry = body_of(include_str!("binding/kinds.rs"), "\nfn start_command(");
    let passes = concat!(
        "letpass=|var:Var<'_>|{",
        "letkind=|binder,word:Option<&str>|owned(var,binder,word);",
        "start_of(var,&super::super::holds::owning(var,&kind))};",
        "#[cfg(test)]letpass=|var:Var<'_>|{",
        "letvolume=(Reader::name(VOLUME),successor(var));",
        "super::super::replace::started(var,&pass,(&volume.0,volume.1))};",
        "pass(var)",
    );
    assert!(entry.ends_with(passes), "{entry}");
    let source = include_str!("replace.rs");
    let between = body_of(source, "\npub(crate) fn between_by(");
    let order = [
        "letheld=state_held(&exercise.base.state,owner).map_err(refused)?;",
        "letcycle=lifecycle(&within(&held)).map_err(",
        "letlock=super::binding::OwnerLock::acquire(&base.state)",
        "super::device::held_dir(&lock,&base.state).map_err(",
        "letended=locked(&lock,&base,&boot);drop(lock);drop(cycle);ended",
    ]
    .map(|text| between.find(text));
    let ordered = order.windows(2).all(|pair| pair[0] < pair[1]);
    assert!(order[0].is_some() && ordered, "{order:?}");
    let stepped = body_of(source, "\nfn between(");
    let observed = "observed_by(base,&lock.0,intent,(boot,now_us),&store)";
    assert_eq!(stepped.matches(observed).count(), 1, "{stepped}");
    let started = body_of(source, "\npub(crate) fn started(");
    let both = "started_by(var,pass,volume,(&||finished(var),&|intent|between(var,intent)),)";
    assert!(started.ends_with(both), "{started}");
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
