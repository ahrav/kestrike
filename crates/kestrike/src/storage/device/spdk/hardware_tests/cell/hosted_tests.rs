//! The cases of `hosted.rs`: the owner's clock word, its statement in the three records, the lifetime of one key and
//! the check that wants every entry back.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::rc::Rc;

use serde_json::{Value, json};

use super::clocked::{Clocks, Provider};
use super::commands::{checked_held, filled};
use super::commands_tests::{Cell as Saved, Mem, OWN, euid, opened as open_of, seen, tagged};
use super::exercise::{
    Ended, Exercise, end_record, end_status, open_row, opening, record_name, tenure_record,
};
use super::exercise_tests::{base, shape};
use super::hosted::{self, Lifetime, Owned, Stated, Words};
use super::ledger::Book;
use super::ops::{Local, Op, Ops, Outcome, Request};
use super::owner::{OpenRecord, Opened, Storages, clean_stop, opened_row};
use super::owner_tests::Scratch;
use super::pattern::Pattern;
use super::rules::{CLOCK_MARK, Clock, Load, Opening, Said};
use super::rules_tests::{KEYS, SEED, pattern};
use super::sim::Sim;
use super::state;
use super::units::{ready_name, ready_record, ready_state};
use crate::storage::PhysicalClock;
use crate::storage::portable::scripted::{ClockScript, ScriptedClock, TEST_EARLIEST};
use crate::storage::portable::{Reading, Untrusted};
use crate::storage::test_platform::TestPlatform;

const CLOCK: &str = "KESTRIKE_CELL_CLOCK";
const LIFETIME: &str = "KESTRIKE_CELL_LIFETIME";
const RESTART: &str = "KESTRIKE_CELL_RESTART";
const EXERCISE: &str = "KESTRIKE_CELL_EXERCISE";
/// The width of each scripted reading, in nanoseconds.
const WIDTH_NS: u64 = 2_000_000;
const SECOND_NS: u64 = 1_000_000_000;

fn words(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let pairs: HashMap<String, String> = (pairs.iter())
        .map(|(name, word)| ((*name).to_owned(), (*word).to_owned()))
        .collect();
    move |name: &str| pairs.get(name).map(OsString::from)
}

/// The variables of a command over `state`, with `more` beside them.
fn command(state: &Path, more: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let state = state.to_str().unwrap();
    let (seed, keys) = (SEED.to_string(), KEYS.to_string());
    let mut pairs = vec![
        ("KESTRIKE_CELL_RUN", "made-run-1"),
        ("KESTRIKE_CELL_CYCLE", "4"),
        ("KESTRIKE_CELL_DEVICE", "/dev/nvme1n1"),
        ("KESTRIKE_CELL_BYTES", "1073741824"),
        ("KESTRIKE_CELL_STATE", state),
        ("KESTRIKE_CELL_LIMIT_S", "160"),
        ("KESTRIKE_CELL_WC_MANIFEST", "/etc/kestrike/wc.json"),
        ("KESTRIKE_CELL_WORKLOAD", "/etc/kestrike/workload.json"),
        ("KESTRIKE_CELL_SEED", seed.as_str()),
        ("KESTRIKE_CELL_KEYS", keys.as_str()),
    ];
    pairs.extend_from_slice(more);
    words(&pairs)
}

/// The refusal names the variable first and carries the guide of the three words.
fn refused_by(refusal: &str, name: &str) {
    assert!(refusal.starts_with(&format!("{name}: ")), "{refusal}");
    assert!(refusal.contains(hosted::WORDS), "{refusal}");
}

/// The clock object of a record under the shipped provider.
fn segment(reading: &str, reason: Value) -> Value {
    json!({"provider": "segment", "reading": reading, "reason": reason})
}

/// The clock object of a record under the made clock, which states no reading.
fn scripted() -> Value {
    json!({"provider": "scripted", "reading": null, "reason": null})
}

/// The wrong form this case turns down: a reader that takes an unknown word as the made clock, which would let a
/// misspelt `segment` run under a made clock, and one that takes a lifetime beside the made clock, of a key the
/// pattern does not hold, of no seconds or of a life past the count's range; and a start, an owner or a fill that
/// takes a misspelt word of the restart, which its check would then meet alone.
#[test]
fn a_word_outside_the_two_is_a_usage_fault() {
    let named = |word: Option<&str>| {
        let pairs: Vec<(&str, &str)> = word.map(|word| (CLOCK, word)).into_iter().collect();
        hosted::provider(&words(&pairs))
    };
    assert_eq!(
        named(None),
        Ok(Provider::Scripted),
        "unset is the made clock"
    );
    assert_eq!(named(Some("scripted")), Ok(Provider::Scripted));
    assert_eq!(named(Some("segment")), Ok(Provider::Segment));
    for word in [
        "",
        "Segment",
        "segment ",
        "shipped",
        "host",
        "segment-untrusted",
    ] {
        refused_by(&named(Some(word)).expect_err(word), CLOCK);
    }
    let undecodable = |name: &str| {
        use std::os::unix::ffi::OsStringExt;
        (name == CLOCK).then(|| OsString::from_vec(vec![0xff]))
    };
    refused_by(&hosted::provider(&undecodable).unwrap_err(), CLOCK);

    let lived = |clock: Option<&str>, lifetime: &str| {
        let mut pairs = vec![(LIFETIME, lifetime)];
        pairs.extend(clock.map(|clock| (CLOCK, clock)));
        hosted::words(&words(&pairs), KEYS)
    };
    let held = lived(Some("segment"), "3:60").unwrap();
    assert_eq!(
        held.lifetime,
        Some(Lifetime {
            key: 3,
            seconds: 60
        })
    );
    assert_eq!(held.provider, Provider::Segment);
    let most = lived(Some("segment"), "11:315360000").unwrap();
    assert_eq!(
        most.lifetime.map(|lifetime| lifetime.seconds),
        Some(315_360_000)
    );
    for (clock, word) in [
        (None, "3:60"),
        (Some("scripted"), "3:60"),
        (Some("segment"), "12:60"),
        (Some("segment"), "3:0"),
        (Some("segment"), "3:315360001"),
        (Some("segment"), "3:18446744073709551616"),
        (Some("segment"), "3:"),
        (Some("segment"), ":60"),
        (Some("segment"), "03:60"),
        (Some("segment"), "3:60s"),
        (Some("segment"), "3"),
        (Some("segment"), ""),
        (Some("segment"), "3:6:0"),
    ] {
        refused_by(&lived(clock, word).expect_err(word), LIFETIME);
    }
    let restarted = |word: &'static str| hosted::words(&words(&[(RESTART, word)]), KEYS);
    assert_eq!(
        restarted("host-clock").map(|words| words.provider),
        Ok(Provider::Scripted)
    );
    for word in ["", "host", "Host-clock", "host-clock ", "segment"] {
        refused_by(&restarted(word).expect_err(word), RESTART);
    }
    assert_eq!(
        hosted::words(&words(&[]), KEYS),
        Ok(Words {
            provider: Provider::Scripted,
            lifetime: None
        })
    );
}

type Opener = Box<dyn Fn(&dyn Fn() -> bool) -> Result<Box<dyn PhysicalClock>, String>>;
type Asked<'b> = &'b mut dyn FnMut(Request) -> (Outcome, Option<Vec<u8>>);

/// The host's clocks of a case: each opened reader reads `at`, trusted or not as `trusted` says at its open, and
/// counts its reads; `tick` is the monotonic clock the storage and a lifetime share.
struct Host {
    scripts: Rc<RefCell<Vec<ClockScript>>>,
    at: Rc<Cell<u64>>,
    tick: Rc<Cell<u64>>,
    trusted: Rc<Cell<bool>>,
}

fn disrupted() -> Reading {
    Reading::untrusted(Untrusted::Disrupted)
}

impl Host {
    fn new() -> Self {
        Self {
            scripts: Rc::new(RefCell::new(Vec::new())),
            at: Rc::new(Cell::new(TEST_EARLIEST)),
            tick: Rc::new(Cell::new(5 * SECOND_NS)),
            trusted: Rc::new(Cell::new(true)),
        }
    }

    fn opener(&self) -> Opener {
        let (scripts, at, trusted) = (self.scripts.clone(), self.at.clone(), self.trusted.clone());
        Box::new(move |_| {
            let (clock, script) = ScriptedClock::with_script();
            match trusted.get() {
                true => script.trusted(at.get(), at.get() + WIDTH_NS),
                false => script.queue(&[disrupted()]),
            }
            script.observe(|| 0);
            scripts.borrow_mut().push(script);
            Ok(clock)
        })
    }

    fn ticks(&self) -> Box<dyn Fn() -> Option<u64>> {
        let tick = self.tick.clone();
        Box::new(move || {
            tick.set(tick.get() + 1_000);
            Some(tick.get())
        })
    }

    /// The clocks of one owner: its own reader, opened first, then the readers of its attaches.
    fn hosted(&self) -> hosted::Hosted {
        let reader = (self.opener())(&|| false).unwrap();
        let clocks = Clocks::over(self.opener(), self.ticks());
        (clocks, Some(reader), self.ticks())
    }

    fn owned(&self, lifetime: Option<Lifetime>) -> Rc<Owned> {
        Rc::new(Owned::over(self.hosted(), lifetime))
    }

    /// Both clocks move on by `seconds`: the readers opened from here on read that much later.
    fn pass(&self, seconds: u64) {
        self.at.set(self.at.get() + seconds * SECOND_NS);
        self.tick.set(self.tick.get() + seconds * SECOND_NS);
    }

    /// Every reader opened so far reads untrusted from here on.
    fn disrupt(&self) {
        for script in self.scripts.borrow().iter() {
            script.queue(&[disrupted()]);
        }
    }

    /// Every reader opened so far reads trusted again from here on.
    fn settle(&self) {
        for script in self.scripts.borrow().iter() {
            script.trusted(self.at.get(), self.at.get() + WIDTH_NS);
        }
    }

    /// How often each opened reader was read, in the order of the opens.
    fn reads(&self) -> Vec<usize> {
        let scripts = self.scripts.borrow();
        scripts
            .iter()
            .map(|script| script.observed().len())
            .collect()
    }
}

fn arena() -> crate::storage::BufferArena<TestPlatform> {
    shape().arena(TestPlatform::heap(4096))
}

fn asked(pattern: &Pattern, op: Op, key: u64, version: u64) -> Request {
    Request {
        op,
        key,
        version,
        class: pattern.class(key),
    }
}

/// The keys the pattern leaves filled, each with the version of its last fill.
fn alive(pattern: &Pattern) -> HashMap<u64, u64> {
    let mut held = HashMap::new();
    for act in pattern.steps() {
        match act.op {
            Op::Fill => held.insert(act.key, act.version),
            _ => held.remove(&act.key),
        };
    }
    held
}

fn served<'s, 'a, R: super::owner::CellRig<'a>, T>(
    rig: &mut R,
    mut tenure: super::owner::Tenure<'s, 'a, R::Disk>,
    body: impl FnOnce(Asked<'_>) -> T,
) -> T {
    let shape = shape();
    let out = {
        let mut ops = Local::new(rig, &mut tenure, SEED, &shape.classes).unwrap();
        ops.keep_hits = true;
        let mut next = 0;
        let mut ask = |request: Request| {
            let mut ended = Vec::new();
            // One turn ahead of the request hands the storage the clock's reading of now.
            ops.step(&mut ended);
            assert!(ended.is_empty(), "{ended:?}");
            next += 1;
            let outcome = match ops.start(next, request) {
                Some(outcome) => outcome,
                None => loop {
                    ops.step(&mut ended);
                    if let Some((_, outcome)) = ended.pop() {
                        break outcome;
                    }
                },
            };
            (outcome, ops.verified.take().map(|hit| hit.bytes))
        };
        body(&mut ask)
    };
    clean_stop(rig, tenure, &mut || Ok(())).unwrap();
    out
}

/// What one tenure left: its open record as the owner made it and as its line, the contract its storage carried,
/// and what the case's body returned over an accepted open.
struct Left<T> {
    record: OpenRecord,
    line: String,
    contract: Option<crate::storage::ClockContract>,
    body: Option<T>,
}

impl<T> Left<T> {
    /// The four members the owner adds to its open record: `clock`, `load`, `clock_ahead` and `host`.
    fn members(&self) -> [Value; 4] {
        let open: Value = serde_json::from_str(self.line.trim_end()).unwrap();
        ["clock", "load", "clock_ahead", "host"].map(|name| open[name].clone())
    }
}

/// One tenure of start `ordinal` by an owner whose thread states `owned`: the open under its clock, the tenure,
/// open and ready records, `body` over its operations, a clean stop and the end record.
fn tenure<T>(
    rig: &mut Sim<'_>,
    owned: &Rc<Owned>,
    (scratch, ordinal): (&Scratch, u64),
    body: impl FnOnce(Asked<'_>) -> T,
) -> Left<T> {
    let (dir, held, shape) = (scratch.path(), scratch.anchored(), shape());
    let base = base(dir);
    let put = |kind: &str, line: String| {
        state::publish(&held, &record_name(kind, ordinal), line.as_bytes()).unwrap();
    };
    let _stated = hosted::stating(owned);
    let storages = Storages::default();
    let (record, tenure) = hosted::opened(rig, owned, dir, &shape, &storages, &mut || Ok(()));
    put("tenure", tenure_record(&base, ordinal));
    let line = open_row(&base, ordinal, opened_row(&record, tenure.as_ref()));
    put("open", line.clone());
    let contract = tenure
        .as_ref()
        .map(|tenure| tenure.volume().storage().clock);
    let Some(tenure) = tenure else {
        put("end", end_record(&base, ordinal, Ended::Failed));
        return Left {
            record,
            line,
            contract,
            body: None,
        };
    };
    let ready = ready_record(&base, ordinal, &"0".repeat(64));
    state::publish(&held, &ready_name(ordinal), ready.as_bytes()).unwrap();
    let body = match owned.clocks().shipped() {
        true => {
            let mut clocked = super::clocked::Clocked::over(rig, owned.clocks());
            served(&mut clocked, tenure, body)
        }
        false => served(rig, tenure, body),
    };
    put("end", end_record(&base, ordinal, Ended::Clean));
    Left {
        record,
        line,
        contract,
        body: Some(body),
    }
}

fn record(scratch: &Scratch, kind: &str, ordinal: u64) -> Value {
    let line = state::read(scratch.path(), &record_name(kind, ordinal));
    serde_json::from_str(line.unwrap().unwrap().trim_end()).unwrap()
}

fn listed(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn exercise(dir: &Path) -> Exercise {
    Exercise {
        base: base(dir),
        workload: "/etc/kestrike/workload.json".into(),
        seed: SEED,
        keys: KEYS,
        event: super::rules::Event::Plain,
        arm: super::rules::Arm::Event,
        peer: None,
        boundary: None,
    }
}

/// The wrong form this case turns down: an owner that hands `open` its bare rig under `segment`, whose attach
/// makes a clock that is always trusted, and one whose fallback attach finds no reader of its own.
#[test]
fn an_owner_under_segment_attaches_each_volume_under_a_drawn_reader() {
    let (scratch, host, arena, pattern) = (Scratch::new(), Host::new(), arena(), pattern());
    let mut rig = Sim::new(&arena, shape().bytes);
    let owned = host.owned(None);
    owned.at("i-0123456789abcdef0", "boot-a");
    let first = tenure(&mut rig, &owned, (&scratch, 1), |ask| {
        for act in pattern.acts() {
            let (outcome, _) = ask(asked(&pattern, act.op, act.key, act.version));
            assert_eq!(outcome, Outcome::Acked, "{act:?}");
        }
    });
    assert_eq!(first.record.open, Opened::Cold, "{:?}", first.record);
    assert_eq!(first.contract, Some(super::binding::CLOCK));
    let reads = host.reads();
    assert_eq!(
        reads.len(),
        3,
        "the owner's reader and one for each of an open's two attaches"
    );
    assert_eq!(
        reads[0], 1,
        "the owner's one reading behind its open: {reads:?}"
    );
    assert!(
        reads[1] > 1,
        "the attach and its publishes read the draw's first reader: {reads:?}"
    );
    assert_eq!(
        reads[2], 1,
        "a cold open with no fallback leaves the second at its draw"
    );
    let host_of = json!({"instance": "i-0123456789abcdef0", "boot_id": "boot-a"});
    let trusted = segment("trusted", Value::Null);
    assert_eq!(
        first.members(),
        [trusted.clone(), Value::Null, json!("trusted"), host_of]
    );
    let parsed = Opening::parse(&first.line).expect("the fixture's record under segment parses");
    assert_eq!(parsed.clock, Clock::Segment(Said::Trusted, None));
    assert_eq!(record(&scratch, "ready", 1)["clock"], trusted);
    let end = record(&scratch, "end", 1);
    assert_eq!(
        [&end["clock"], &end["untrusted_publishes"]],
        [&trusted, &json!(0)]
    );

    let held = alive(&pattern);
    let warm = tenure(&mut rig, &host.owned(None), (&scratch, 2), |ask| {
        for (&key, &version) in &held {
            let (outcome, bytes) = ask(asked(&pattern, Op::Get, key, 0));
            assert_eq!(outcome, Outcome::Hit, "key {key}");
            assert_eq!(bytes, Some(pattern.content(key, version)), "key {key}");
        }
    });
    assert_eq!(warm.record.open, Opened::Warm, "{:?}", warm.record);
    let load = json!({"installed": held.len(), "omitted": 0, "cause": null, "reason": null});
    assert_eq!(
        warm.members(),
        [trusted, load, json!("trusted"), Value::Null]
    );
    let parsed = Opening::parse(&warm.line).expect("the warm record parses");
    let counted = Load {
        installed: held.len() as u64,
        omitted: 0,
        cause: None,
        reason: None,
    };
    assert_eq!(parsed.clock, Clock::Segment(Said::Trusted, Some(counted)));

    // A warm load under an untrusted reading installs nothing, which the owner refuses, and the fallback attaches
    // cold under the second reader of the draw.
    host.trusted.set(false);
    let fallen = tenure(&mut rig, &host.owned(None), (&scratch, 3), |ask| {
        let (&key, &version) = held.iter().next().unwrap();
        ask(asked(&pattern, Op::Fill, key, version)).0
    });
    let stated = (fallen.record.open, fallen.record.fallback, fallen.body);
    assert_eq!(
        stated,
        (Opened::Cold, true, Some(Outcome::Acked)),
        "{:?}",
        fallen.record
    );
    let reads = host.reads();
    assert_eq!(reads.len(), 9, "{reads:?}");
    assert!(
        reads[7] > 1,
        "the warm attach read the draw's first reader: {reads:?}"
    );
    assert!(
        reads[8] > 1,
        "the fallback and its publish read the second: {reads:?}"
    );
    assert_eq!(
        fallen.members()[0],
        segment("untrusted", json!("Disrupted"))
    );
    let end = record(&scratch, "end", 3);
    assert_eq!(end["clock"], segment("untrusted", json!("Disrupted")));
    assert_eq!(
        end["untrusted_publishes"],
        json!(1),
        "the one publish of the tenure"
    );

    // Under the made clock the owner attaches through its rig and says so.
    let made = Rc::new(Owned::over((Clocks::scripted(), None, host.ticks()), None));
    let plain = tenure(&mut rig, &made, (&scratch, 4), |_| ());
    assert_eq!(
        host.reads().len(),
        9,
        "no reader is opened under the made clock"
    );
    assert_eq!(
        plain.members(),
        [scripted(), Value::Null, Value::Null, Value::Null]
    );
    assert_eq!(
        Opening::parse(&plain.line).map(|open| open.clock),
        Some(Clock::Scripted)
    );
    let end = record(&scratch, "end", 4);
    assert_eq!(
        [&end["clock"], &end["untrusted_publishes"]],
        [&scripted(), &json!(0)]
    );
    assert_eq!(record(&scratch, "ready", 4)["clock"], scripted());
}

/// The wrong form this case turns down: an owner that reads its clock only behind its open, so that a host whose
/// clock is not trusted gets a tenure record, an attach and a format before anybody looks, and one that enters a
/// directory whose volume an owner under the other clock wrote.
#[test]
fn an_untrusted_reading_ahead_of_the_first_write_ends_the_owner_with_nothing_written() {
    let (scratch, host) = (Scratch::new(), Host::new());
    let (dir, shipped) = (scratch.path(), words(&[(CLOCK, "segment")]));
    let before = listed(dir);
    let hosted = |provider: Provider| {
        assert_eq!(provider, Provider::Segment);
        Ok(host.hosted())
    };
    host.trusted.set(false);
    let refusal = hosted::owning(&shipped, &exercise(dir), 1, hosted)
        .err()
        .unwrap();
    refused_by(&refusal, CLOCK);
    assert!(refusal.contains("the reader gave Disrupted"), "{refusal}");
    assert_eq!(host.reads(), [1], "one reader, read once");
    assert_eq!(listed(dir), before, "nothing written");

    let unopened = |_: Provider| Err("the shipped clock provider: Missing".to_owned());
    let refusal = hosted::owning(&shipped, &exercise(dir), 1, unopened)
        .err()
        .unwrap();
    refused_by(&refusal, CLOCK);
    assert!(
        refusal.contains("the shipped clock provider: Missing"),
        "{refusal}"
    );
    assert_eq!(listed(dir), before, "nothing written");

    host.trusted.set(true);
    let owned = hosted::owning(&shipped, &exercise(dir), 1, hosted).ok();
    let owned = owned.expect("a trusted reading ahead");
    assert!(owned.clocks().shipped());
    // A refused open that the owner's command layer writes attached no volume and states no reading.
    let stated = hosted::stating(&owned);
    let line = open_row(&base(dir), 1, super::commands::refusal("host").json());
    let refused = Opening::parse(&line).expect("the refused record parses");
    assert_eq!(refused.clock, Clock::Segment(Said::Unread, None));
    drop(stated);
    assert_eq!(
        host.reads(),
        [1, 1],
        "the trusted reading ahead is one reader's one read"
    );
    let marked = state::read(dir, CLOCK_MARK).unwrap();
    assert_eq!(
        marked,
        Some(Clock::mark()),
        "the owner's first write is the mark of its clock"
    );

    // One clock a directory: the made clock is refused over the mark, by the owner and by the start.
    let made = |provider: Provider| {
        assert_eq!(provider, Provider::Scripted);
        Ok((Clocks::scripted(), None, host.ticks()))
    };
    let refusal = hosted::owning(&words(&[]), &exercise(dir), 2, made)
        .err()
        .unwrap();
    refused_by(&refusal, CLOCK);
    assert!(refusal.contains("cell-clock stands"), "{refusal}");
    let refusal = hosted::starting(&command(dir, &[]), dir).unwrap_err();
    assert!(refusal.contains("cell-clock stands"), "{refusal}");
    assert_eq!(
        hosted::starting(&command(dir, &[(CLOCK, "segment")]), dir).map(drop),
        Ok(())
    );

    // A directory with an earlier tenure and no mark: an owner under the made clock wrote its volume.
    let earlier = Scratch::new();
    let dir = earlier.path();
    let entry = tenure_record(&base(dir), 1);
    state::publish(
        &earlier.anchored(),
        &record_name("tenure", 1),
        entry.as_bytes(),
    )
    .unwrap();
    let before = listed(dir);
    let opens = host.reads().len();
    let refusal = hosted::owning(&shipped, &exercise(dir), 2, hosted)
        .err()
        .unwrap();
    refused_by(&refusal, CLOCK);
    assert!(
        refusal.contains("no cell-clock stands and start 1 entered a tenure"),
        "{refusal}"
    );
    assert_eq!(host.reads().len(), opens, "no reader is opened");
    let refusal = hosted::starting(&command(dir, &[(CLOCK, "segment")]), dir).unwrap_err();
    assert!(
        refusal.contains("no cell-clock stands and start 1 entered a tenure"),
        "{refusal}"
    );
    assert_eq!(listed(dir), before, "nothing written");
    let owned = hosted::owning(&words(&[]), &exercise(dir), 2, made);
    assert!(
        owned.is_ok_and(|owned| !owned.clocks().shipped()),
        "the made clock goes on"
    );
    assert_eq!(listed(dir), before, "the made clock lodges no mark");
    let other = state::publish(&earlier.anchored(), CLOCK_MARK, b"another\n");
    other.unwrap();
    for word in [&[][..], &[(CLOCK, "segment")][..]] {
        let refusal = hosted::starting(&command(dir, word), dir).unwrap_err();
        assert!(
            refusal.contains("cell-clock holds another line than the mark's"),
            "{refusal}"
        );
    }
}

/// The wrong form this case turns down: an owner that states the word it was given, so that a tenure whose clock
/// was not trusted behind its open, or stopped being trusted while it served, still reads trusted; and one that
/// states its last reading alone, behind a spell of readings that were not.
#[test]
fn a_reading_that_is_trusted_and_then_is_not_reads_untrusted_in_the_records_behind_it() {
    let (scratch, host, arena, pattern) = (Scratch::new(), Host::new(), arena(), pattern());
    let mut rig = Sim::new(&arena, shape().bytes);
    let fills: Vec<_> = (pattern.acts().into_iter())
        .filter(|act| act.op == Op::Fill)
        .collect();
    let fill = |ask: Asked<'_>, at: usize| {
        ask(asked(&pattern, Op::Fill, fills[at].key, fills[at].version)).0
    };
    let owned = host.owned(None);
    let turned = tenure(&mut rig, &owned, (&scratch, 1), |ask| {
        let first = fill(&mut *ask, 0);
        let between = hosted::stated(true);
        host.disrupt();
        // The storage keeps a reading for a while, so the next publish reads the provider anew only later.
        host.pass(60);
        let second = fill(&mut *ask, 1);
        let turned = hosted::stated(true);
        host.pass(60);
        host.settle();
        let third = fill(&mut *ask, 2);
        ([first, second, third], between, turned)
    });
    let (outcomes, between, turned_to) = turned.body.unwrap();
    assert_eq!(outcomes, [Outcome::Acked; 3]);
    let trusted = Stated {
        clock: Clock::Segment(Said::Trusted, None),
        untrusted: Some(0),
    };
    assert_eq!(between, Some(trusted), "trusted behind the first publish");
    let untrusted = Stated {
        clock: Clock::Segment(Said::Untrusted("Disrupted".to_owned()), None),
        untrusted: Some(1),
    };
    assert_eq!(turned_to, Some(untrusted), "untrusted behind the second");
    assert_eq!(
        record(&scratch, "open", 1)["clock"],
        segment("trusted", Value::Null)
    );
    assert_eq!(
        record(&scratch, "ready", 1)["clock"],
        segment("trusted", Value::Null)
    );
    let end = record(&scratch, "end", 1);
    assert_eq!(
        end["clock"],
        segment("trusted", Value::Null),
        "the last reading is trusted again"
    );
    assert_eq!(
        end["untrusted_publishes"],
        json!(1),
        "and the record counts the publish that was not"
    );
    assert_eq!(
        end_status(scratch.path(), 1, &base(scratch.path())),
        Ok(Some(0))
    );
    assert_eq!(
        hosted::stated(true),
        None,
        "the statement leaves the thread with its owner"
    );

    // A second owner on the thread states its own clock, and the first one's returns behind it.
    let outer = hosted::stating(&owned);
    let made = Rc::new(Owned::over((Clocks::scripted(), None, host.ticks()), None));
    let inner = hosted::stating(&made);
    assert_eq!(
        hosted::stated(false).map(|stated| stated.clock),
        Some(Clock::Scripted)
    );
    drop(inner);
    let first = hosted::stated(false).map(|stated| stated.clock);
    assert_eq!(first, Some(Clock::Segment(Said::Trusted, None)));
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _stated = hosted::stating(&made);
        panic!("an owner that unwinds");
    }));
    assert!(unwound.is_err());
    assert_eq!(
        hosted::stated(false).map(|stated| stated.clock),
        first,
        "behind an unwind"
    );
    drop(outer);
    assert_eq!(hosted::stated(false), None);

    // A reader that is not trusted behind the open: the open record says so, and so does each record behind it.
    let (scratch, host) = (Scratch::new(), Host::new());
    let mut rig = Sim::new(&arena, shape().bytes);
    host.trusted.set(false);
    let unread = tenure(&mut rig, &host.owned(None), (&scratch, 1), |_| ());
    assert_eq!(unread.record.open, Opened::Cold, "{:?}", unread.record);
    let disrupted = segment("untrusted", json!("Disrupted"));
    assert_eq!(unread.members()[0], disrupted);
    let parsed = Opening::parse(&unread.line).expect("the record parses");
    assert_eq!(
        parsed.clock,
        Clock::Segment(Said::Untrusted("Disrupted".to_owned()), None)
    );
    assert_eq!(record(&scratch, "ready", 1)["clock"], disrupted);
    assert_eq!(record(&scratch, "end", 1)["clock"], disrupted);

    // An open that is refused read no volume's report, and states no reading.
    let (scratch, host) = (Scratch::new(), Host::new());
    let mut rig = Sim::new(&arena, shape().bytes);
    let (_, reader, ticks) = host.hosted();
    let late = Clocks::over(host.opener(), host.ticks()).until(Box::new(|| true));
    let late = Rc::new(Owned::over((late, reader, ticks), None));
    let refused = tenure(&mut rig, &late, (&scratch, 1), |_| ());
    let stated = (refused.record.open, refused.record.reason_code.as_str());
    assert_eq!(stated, (Opened::Refused, "clock-provider"));
    assert_eq!(refused.record.reason.as_deref(), Some("limit"));
    assert_eq!(refused.members()[0], segment("unread", Value::Null));
    let parsed = Opening::parse(&refused.line).expect("the refused record parses");
    assert_eq!(parsed.clock, Clock::Segment(Said::Unread, None));
}

/// The wrong form this case turns down: a fill that gives every key the lifetime, or none, a deadline counted
/// from another clock than the storage's, under which the key would answer behind its end or miss inside its
/// life, and a fill that stores the key's pair from a reading nobody vouches for.
#[test]
fn the_lifetime_key_answers_its_bytes_inside_its_life_and_a_miss_behind_its_end() {
    let (scratch, host, arena, pattern) = (Scratch::new(), Host::new(), arena(), pattern());
    let mut rig = Sim::new(&arena, shape().bytes);
    let held = alive(&pattern);
    let key = *held.keys().min().unwrap();
    let lifetime = Some(Lifetime { key, seconds: 100 });
    let filled = tenure(&mut rig, &host.owned(lifetime), (&scratch, 1), |ask| {
        for act in pattern.acts() {
            let (outcome, _) = ask(asked(&pattern, act.op, act.key, act.version));
            assert_eq!(outcome, Outcome::Acked, "{act:?}");
        }
    });
    assert_eq!(filled.record.open, Opened::Cold);
    host.pass(10);
    let read = tenure(&mut rig, &host.owned(lifetime), (&scratch, 2), |ask| {
        let mut inside = HashMap::new();
        for &key in held.keys() {
            inside.insert(key, ask(asked(&pattern, Op::Get, key, 0)));
        }
        host.pass(200);
        let mut behind = HashMap::new();
        for &key in held.keys() {
            behind.insert(key, ask(asked(&pattern, Op::Get, key, 0)).0);
        }
        (inside, behind)
    });
    assert_eq!(read.record.open, Opened::Warm, "{:?}", read.record);
    assert_eq!(read.members()[1]["installed"], json!(held.len()));
    let (inside, behind) = read.body.unwrap();
    for (&other, &version) in &held {
        let bytes = Some(pattern.content(other, version));
        assert_eq!(
            inside[&other],
            (Outcome::Hit, bytes),
            "key {other} inside the life"
        );
        let stands = match other == key {
            true => Outcome::Miss,
            false => Outcome::Hit,
        };
        assert_eq!(
            behind[&other], stands,
            "key {other} behind the end of key {key}"
        );
    }
    assert_eq!(
        hosted::expires_at(key),
        Some(u64::MAX),
        "no owner on this thread, no deadline"
    );

    // The owner's reading at the publish of the key is not trusted: the fill ends with nothing stored, and every
    // other key is filled as before.
    let (scratch, host) = (Scratch::new(), Host::new());
    let mut rig = Sim::new(&arena, shape().bytes);
    let other = *held.keys().max().unwrap();
    let ended = tenure(&mut rig, &host.owned(lifetime), (&scratch, 1), |ask| {
        host.disrupt();
        let lived = ask(asked(&pattern, Op::Fill, key, held[&key])).0;
        let plain = ask(asked(&pattern, Op::Fill, other, held[&other])).0;
        let read = ask(asked(&pattern, Op::Get, key, 0)).0;
        (lived, plain, read)
    });
    assert_eq!(
        ended.body,
        Some((Outcome::Error, Outcome::Acked, Outcome::Miss))
    );
    let end = record(&scratch, "end", 1);
    assert_ne!(end["untrusted_publishes"], json!(0), "{end}");
}

/// Writes the record `kind` of start `ordinal` again with `members` behind its own, as their writer lays them.
fn restated(saved: &Saved, kind: &str, ordinal: u64, members: &[(&str, Value)]) {
    let name = record_name(kind, ordinal);
    let line = state::read(saved.dir(), &name).unwrap().unwrap();
    let mut value: Value = serde_json::from_str(line.trim_end()).unwrap();
    for (name, member) in members {
        value[*name] = member.clone();
    }
    state::publish(&saved.held(), &name, format!("{value}\n").as_bytes()).unwrap();
}

/// Takes `members` out of the record `kind` of start `ordinal`, as a writer that never laid them.
fn unstated(saved: &Saved, kind: &str, ordinal: u64, members: &[&str]) {
    let mut value = record_of(saved, kind, ordinal);
    for name in members {
        value.as_object_mut().unwrap().remove(*name);
    }
    let name = record_name(kind, ordinal);
    state::publish(&saved.held(), &name, format!("{value}\n").as_bytes()).unwrap();
}

const OPEN_MEMBERS: [&str; 4] = ["clock", "load", "clock_ahead", "host"];

fn here() -> Value {
    json!({"instance": "i-0123456789abcdef0", "boot_id": "b1"})
}

/// The four members of a fixture owner's open record under `clock`, with the host of the cases.
fn opened_under(clock: Value, load: Value) -> [(&'static str, Value); 4] {
    let ahead = match clock["provider"] == "segment" {
        true => json!("trusted"),
        false => Value::Null,
    };
    [
        ("clock", clock),
        ("load", load),
        ("clock_ahead", ahead),
        ("host", here()),
    ]
}

fn ended_under(clock: Value, untrusted: u64) -> [(&'static str, Value); 2] {
    [("clock", clock), ("untrusted_publishes", untrusted.into())]
}

fn counts(installed: usize, omitted: usize) -> Value {
    json!({"installed": installed, "omitted": omitted, "cause": null, "reason": null})
}

fn trusted() -> Value {
    segment("trusted", Value::Null)
}

/// The earliest bound of the provider's reading around the saved cycle's fill, in nanoseconds.
const FILLED_NS: u64 = TEST_EARLIEST;

/// A saved cycle of two starts of the cell's own owner. Start 1 opened cold, the pattern was filled under it with
/// `words` and it stopped clean; start 2 opened warm under the next session, and `mem` answers as its owner with
/// every key the pattern leaves filled. Under `segment` the directory holds the clock's mark, each record states
/// the shipped clock, trusted, with the cases' host, and the warm load's counts are the filled keys, all
/// installed; under the made clock the records hold no member of the clock, as an earlier build wrote them.
struct Restart {
    saved: Saved,
    mem: Mem,
    alive: usize,
}

fn restarted(words: Words) -> Restart {
    use std::os::unix::fs::PermissionsExt;
    let saved = Saved::beside(Opened::Cold);
    let dir = saved.dir().to_owned();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let shipped = words.provider == Provider::Segment;
    if shipped {
        state::publish(&saved.held(), CLOCK_MARK, Clock::mark().as_bytes()).unwrap();
        restated(&saved, "open", 1, &opened_under(trusted(), Value::Null));
        restated(&saved, "ready", 1, &[("clock", trusted())]);
    }
    let mut mem = Mem::new();
    let (faulted, now) = (Cell::new(false), || Some((FILLED_NS, FILLED_NS + WIDTH_NS)));
    let held = &mut mem;
    let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(held);
    let exit = filled(
        &saved.exercise,
        hosted::filling(words, connect, (&faulted, &now)),
    );
    assert_eq!((exit, faulted.get()), (0, false));
    let base = &saved.exercise.base;
    let end = end_record(base, 1, Ended::Clean);
    state::publish(&saved.held(), &record_name("end", 1), end.as_bytes()).unwrap();
    let warm = OpenRecord {
        session: Some(OWN + 2),
        ..open_of(Opened::Warm)
    };
    saved.start_at(2, &warm);
    mem.session = OWN + 2;
    let alive = mem.held.len();
    assert!(alive > 2, "the pattern leaves keys filled");
    if shipped {
        restated(&saved, "end", 1, &ended_under(trusted(), 0));
        restated(
            &saved,
            "open",
            2,
            &opened_under(trusted(), counts(alive, 0)),
        );
        restated(&saved, "ready", 2, &[("clock", trusted())]);
    }
    Restart { saved, mem, alive }
}

const SEGMENT: Words = Words {
    provider: Provider::Segment,
    lifetime: None,
};
const SCRIPTED: Words = Words {
    provider: Provider::Scripted,
    lifetime: None,
};

/// The exit and the RESULT of a check under the words `more`, whose reading of the provider is `at_ns`.
fn judged(cycle: &mut Restart, more: &[(&str, &str)], at_ns: u64) -> (i32, Option<Value>) {
    let var = words(more);
    let checking = hosted::checking(&var, &cycle.saved.exercise, false).unwrap();
    assert!(checking.judges(), "{more:?}");
    let mem = &mut cycle.mem;
    let listening = |_: &Path| -> Result<bool, String> { Ok(true) };
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(mem);
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let now = || Some((at_ns, at_ns + WIDTH_NS));
    let exit = hosted::checked(
        &var,
        &checking,
        cycle.saved.exercise.clone(),
        (euid(), &seen("b1", true)),
        (listening, connect),
        (&mut clock, &now),
        &mut out,
    );
    let result = tagged(&String::from_utf8(out).unwrap(), "RESULT");
    if let Some(result) = &result {
        let report = record_of(&cycle.saved, "check", 2);
        assert_eq!(
            &report["result"], result,
            "the report holds the RESULT that check prints"
        );
    }
    (exit, result)
}

/// The exit and the RESULT of a check with no word beside the clock's, by the cell's own rules.
fn plainly(cycle: &mut Restart, provider: Provider) -> (i32, bool, Option<Value>) {
    let mem = &mut cycle.mem;
    let faulted = Cell::new(false);
    let listening = |_: &Path| -> Result<bool, String> { Ok(true) };
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(mem);
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let exit = checked_held(
        cycle.saved.exercise.clone(),
        euid(),
        &seen("b1", true),
        (listening, hosted::agreeing(provider, connect, &faulted)),
        &mut clock,
        &mut out,
    );
    let result = tagged(&String::from_utf8(out).unwrap(), "RESULT");
    (exit, faulted.get(), result)
}

fn record_of(saved: &Saved, kind: &str, ordinal: u64) -> Value {
    let line = state::read(saved.dir(), &record_name(kind, ordinal));
    serde_json::from_str(line.unwrap().unwrap().trim_end()).unwrap()
}

fn verdict(result: &Option<Value>) -> (bool, &str) {
    let result = result.as_ref().expect("a RESULT");
    (
        result["ok"].as_bool().unwrap(),
        result["reason_code"].as_str().unwrap(),
    )
}

/// The wrong form this case turns down: a start that names `segment` and hands its unit no word, whose owner then
/// runs the made clock, and a wait that takes that owner's record as its own.
#[test]
fn a_start_hands_its_unit_the_word_and_refuses_an_open_record_of_another() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let handed = |more: &[(&str, &str)]| hosted::starting(&command(dir, more), dir);
    let pair = |name: &str, word: &str| (name.to_owned(), word.to_owned());
    assert_eq!(handed(&[]), Ok(Vec::new()));
    assert_eq!(handed(&[(CLOCK, "scripted")]), Ok(Vec::new()));
    assert_eq!(
        handed(&[(CLOCK, "segment")]),
        Ok(vec![pair(CLOCK, "segment")])
    );
    let lived = handed(&[(CLOCK, "segment"), (LIFETIME, "3:60")]);
    assert_eq!(
        lived,
        Ok(vec![pair(CLOCK, "segment"), pair(LIFETIME, "3:60")])
    );
    refused_by(&handed(&[(CLOCK, "sgment")]).unwrap_err(), CLOCK);
    refused_by(&handed(&[(LIFETIME, "3:60")]).unwrap_err(), LIFETIME);

    let cycle = restarted(SCRIPTED);
    let base = &cycle.saved.exercise.base;
    let (made, _) = opening(cycle.saved.dir(), 2, base).unwrap().unwrap();
    assert_eq!(hosted::held_to(Provider::Scripted, &made), Ok(()));
    refused_by(
        &hosted::held_to(Provider::Segment, &made).unwrap_err(),
        CLOCK,
    );
    let cycle = restarted(SEGMENT);
    let base = &cycle.saved.exercise.base;
    let (shipped, _) = opening(cycle.saved.dir(), 2, base).unwrap().unwrap();
    assert_eq!(hosted::held_to(Provider::Segment, &shipped), Ok(()));
    refused_by(
        &hosted::held_to(Provider::Scripted, &shipped).unwrap_err(),
        CLOCK,
    );
}

/// The wrong form this case turns down: a fill or a check that reads the clock's word for itself, so that one
/// cycle runs its owner under one clock and is filled or checked under the other.
#[test]
fn a_fill_or_a_check_under_another_word_than_the_start_s_record_is_a_usage_fault() {
    use std::os::unix::fs::PermissionsExt;
    let saved = Saved::beside(Opened::Cold);
    let dir = saved.dir().to_owned();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    state::publish(&saved.held(), CLOCK_MARK, Clock::mark().as_bytes()).unwrap();
    restated(&saved, "open", 1, &opened_under(trusted(), Value::Null));
    restated(&saved, "ready", 1, &[("clock", trusted())]);
    let before = listed(&dir);
    let fill = |words: Words| {
        let (faulted, connects) = (Cell::new(false), Cell::new(0));
        let now = || Some((FILLED_NS, FILLED_NS + WIDTH_NS));
        let mut mem = Mem::new();
        let (held, counted) = (&mut mem, &connects);
        let connect = move |_: &Exercise, _: &Pattern, _: &Opening| {
            counted.set(counted.get() + 1);
            Ok::<_, String>(held)
        };
        let seam = hosted::filling(words, connect, (&faulted, &now));
        let exit = filled(&saved.exercise, seam);
        (exit != 0, faulted.get(), connects.get())
    };
    assert_eq!(
        fill(SCRIPTED),
        (true, true, 0),
        "a fill with no word behind a segment start"
    );
    assert_eq!(listed(&dir), before, "no ledger and no pattern record");
    refused_by(
        &hosted::held_last(Provider::Scripted, &saved.exercise).unwrap_err(),
        CLOCK,
    );
    assert_eq!(
        hosted::held_last(Provider::Segment, &saved.exercise),
        Ok(())
    );
    assert_eq!(
        fill(SEGMENT),
        (false, false, 1),
        "a fill under the start's word"
    );

    let mut shipped = restarted(SEGMENT);
    let (exit, faulted, result) = plainly(&mut shipped, Provider::Scripted);
    assert_eq!(
        (exit != 0, faulted, result),
        (true, true, None),
        "a check with no word"
    );
    assert!(
        state::read(shipped.saved.dir(), &record_name("check", 2))
            .unwrap()
            .is_none()
    );
    let (exit, result) = judged(&mut shipped, &[(RESTART, "host-clock")], 0);
    assert_eq!((exit, result), (2, None), "a judging check with no word");
    let (exit, faulted, result) = plainly(&mut shipped, Provider::Segment);
    assert_eq!(
        (exit, faulted, verdict(&result)),
        (0, false, (true, "Open"))
    );
    let mut made = restarted(SCRIPTED);
    let (exit, faulted, result) = plainly(&mut made, Provider::Segment);
    assert_eq!(
        (exit != 0, faulted, result),
        (true, true, None),
        "segment behind a made clock"
    );
    let (exit, faulted, result) = plainly(&mut made, Provider::Scripted);
    assert_eq!(
        (exit, faulted, verdict(&result)),
        (0, false, (true, "Open"))
    );

    // A record of one clock over a directory of the other is refused by the command's own read of it.
    let mut unmarked = restarted(SEGMENT);
    std::fs::remove_file(unmarked.saved.held().join(CLOCK_MARK)).unwrap();
    let (exit, faulted, result) = plainly(&mut unmarked, Provider::Segment);
    assert_eq!(
        (exit, faulted, result),
        (2, false, None),
        "segment records and no mark"
    );
    let mut marked = restarted(SCRIPTED);
    state::publish(&marked.saved.held(), CLOCK_MARK, Clock::mark().as_bytes()).unwrap();
    let (exit, faulted, result) = plainly(&mut marked, Provider::Scripted);
    assert_eq!(
        (exit, faulted, result),
        (2, false, None),
        "made records and the mark"
    );
}

/// The wrong form this case turns down: a reader that takes a record with no member of the clock as the host's,
/// one that takes a made clock's record as trusted, and one that takes half a statement.
#[test]
fn a_record_with_no_clock_member_reads_as_scripted() {
    let mut cycle = restarted(SCRIPTED);
    let (dir, base) = (
        cycle.saved.dir().to_owned(),
        cycle.saved.exercise.base.clone(),
    );
    let (open, line) = opening(&dir, 2, &base).unwrap().unwrap();
    assert!(!line.contains("clock"), "{line}");
    assert_eq!(open.clock, Clock::Scripted);
    assert_eq!(
        Stated::read(&record_of(&cycle.saved, "ready", 2)),
        Some(None)
    );
    assert_eq!(Stated::read(&record_of(&cycle.saved, "end", 1)), Some(None));
    let ready = || ready_state(&dir, 2, &base).map(|read| read.map(|(_, whole)| whole));
    assert_eq!(ready(), Ok(Some(true)));
    assert_eq!(end_status(&dir, 1, &base), Ok(Some(0)));
    let (exit, result) = judged(&mut cycle, &[(RESTART, "host-clock")], 0);
    assert_eq!((exit, verdict(&result)), (0, (false, "check:made-clock")));
    let restart = &result.as_ref().unwrap()["restart"];
    assert_eq!(restart["clock"], scripted());
    assert_eq!(restart["shows"], "an open under a made clock");
    let attaches = json!([
        {"ordinal": 1, "open": scripted(), "end": scripted(), "untrusted_publishes": null, "host": "not stated"},
        {"ordinal": 2, "open": scripted(), "end": null, "untrusted_publishes": null, "host": "not stated"},
    ]);
    assert_eq!(restart["attaches"], attaches);

    // A made clock's record that states its provider reads the same, and never as trusted.
    let mut cycle = restarted(SCRIPTED);
    for start in [1, 2] {
        restated(
            &cycle.saved,
            "open",
            start,
            &opened_under(scripted(), Value::Null),
        );
        restated(&cycle.saved, "ready", start, &[("clock", scripted())]);
    }
    restated(&cycle.saved, "end", 1, &ended_under(scripted(), 0));
    let (dir, base) = (
        cycle.saved.dir().to_owned(),
        cycle.saved.exercise.base.clone(),
    );
    let (open, _) = opening(&dir, 2, &base).unwrap().unwrap();
    assert_eq!(open.clock, Clock::Scripted);
    let ready = || ready_state(&dir, 2, &base).map(|read| read.map(|(_, whole)| whole));
    assert_eq!(ready(), Ok(Some(true)));
    assert_eq!(end_status(&dir, 1, &base), Ok(Some(0)));
    let (exit, faulted, result) = plainly(&mut cycle, Provider::Scripted);
    assert_eq!(
        (exit, faulted, verdict(&result)),
        (0, false, (true, "Open"))
    );
    let made = Opening::parse(&format!("{}\n", record_of(&cycle.saved, "open", 2)));
    assert_eq!(made.map(|open| open.clock), Some(Clock::Scripted));

    // Each of the three records with its members reads whole, and half a statement does not.
    let cycle = restarted(SEGMENT);
    let (dir, base) = (
        cycle.saved.dir().to_owned(),
        cycle.saved.exercise.base.clone(),
    );
    let ready = || ready_state(&dir, 2, &base).map(|read| read.map(|(_, whole)| whole));
    assert_eq!(ready(), Ok(Some(true)));
    assert_eq!(end_status(&dir, 1, &base), Ok(Some(0)));
    let whole = Stated {
        clock: Clock::Segment(Said::Trusted, None),
        untrusted: Some(0),
    };
    assert_eq!(
        Stated::read(&record_of(&cycle.saved, "end", 1)),
        Some(Some(whole))
    );
    restated(
        &cycle.saved,
        "end",
        1,
        &ended_under(segment("untrusted", json!("Disrupted")), 3),
    );
    assert_eq!(end_status(&dir, 1, &base), Ok(Some(0)));
    for clock in [
        segment("trusted", json!("Disrupted")),
        segment("untrusted", Value::Null),
        segment("host", Value::Null),
        json!({"provider": "scripted", "reading": "trusted", "reason": null}),
        json!({"provider": "host", "reading": null, "reason": null}),
        json!({"provider": "segment", "reading": "trusted"}),
        json!("segment"),
    ] {
        restated(&cycle.saved, "end", 1, &[("clock", clock.clone())]);
        assert!(end_status(&dir, 1, &base).is_err(), "{clock}");
        restated(&cycle.saved, "ready", 2, &[("clock", clock.clone())]);
        assert!(ready().is_err(), "{clock}");
    }
    restated(&cycle.saved, "end", 1, &ended_under(trusted(), 0));
    unstated(&cycle.saved, "end", 1, &["clock"]);
    assert!(end_status(&dir, 1, &base).is_err(), "a count with no clock");

    let whole = record_of(&cycle.saved, "open", 2);
    let parsed = |edit: &dyn Fn(&mut Value)| {
        let mut open = whole.clone();
        edit(&mut open);
        Opening::parse(&format!("{open}\n")).map(|open| open.clock)
    };
    let load = Load {
        installed: cycle.alive as u64,
        omitted: 0,
        cause: None,
        reason: None,
    };
    assert_eq!(
        parsed(&|_| ()),
        Some(Clock::Segment(Said::Trusted, Some(load)))
    );
    for name in OPEN_MEMBERS {
        let dropped = move |open: &mut Value| {
            open.as_object_mut().unwrap().remove(name);
        };
        assert_eq!(parsed(&dropped), None, "without {name}");
    }
    assert_eq!(
        parsed(&|open| open["clock"] = json!("segment")),
        None,
        "a word for the object"
    );
    assert_eq!(
        parsed(&|open| open["clock"] = scripted()),
        None,
        "the made clock beside a load"
    );
    assert_eq!(parsed(&|open| open["clock_ahead"] = Value::Null), None);
    assert_eq!(
        parsed(&|open| open["clock_ahead"] = json!("untrusted")),
        None
    );
    assert_eq!(
        parsed(&|open| open["load"] = Value::Null),
        None,
        "a warm open states its load"
    );
    assert_eq!(parsed(&|open| open["host"] = json!("i-0")), None);
    assert_eq!(
        parsed(&|open| open["host"] = json!({"instance": "i-0"})),
        None
    );
    assert!(
        parsed(&|open| open["host"] = Value::Null).is_some(),
        "a host that is not stated"
    );
}

const RESTARTED: [(&str, &str); 2] = [(CLOCK, "segment"), (RESTART, "host-clock")];

/// The wrong form this case turns down: a check of a restart that takes the cell's own pass, which writes each
/// missing key again behind a warm open under an untrusted reading and ends ok.
#[test]
fn the_restart_word_gives_no_pass_over_an_untrusted_warm_open_whose_keys_were_written_again() {
    let emptied = || {
        let mut cycle = restarted(SEGMENT);
        let load = counts(0, cycle.alive);
        let members = opened_under(segment("untrusted", json!("Disrupted")), load);
        restated(&cycle.saved, "open", 2, &members);
        cycle.mem.held.clear();
        cycle
    };
    let mut cycle = emptied();
    let (exit, faulted, result) = plainly(&mut cycle, Provider::Segment);
    assert_eq!(
        (exit, faulted, verdict(&result)),
        (0, false, (true, "Open")),
        "with no word"
    );
    assert_eq!(
        cycle.mem.held.len(),
        cycle.alive,
        "the check wrote each key again"
    );
    let mut cycle = emptied();
    let (exit, result) = judged(&mut cycle, &RESTARTED, 0);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:clock-untrusted")),
        "with the word"
    );
    let restart = &result.as_ref().unwrap()["restart"];
    assert_eq!(restart["clock"], segment("untrusted", json!("Disrupted")));
    assert_eq!(restart["alive"], json!(cycle.alive));
    assert_eq!(restart["load"], counts(0, cycle.alive));

    // A warm open that every attach read trusted and whose load installed each entry passes under the word.
    let mut cycle = restarted(SEGMENT);
    let (exit, result) = judged(&mut cycle, &RESTARTED, 0);
    assert_eq!((exit, verdict(&result)), (0, (true, "Open")));
    let restart = &result.as_ref().unwrap()["restart"];
    let attaches = json!([
        {"ordinal": 1, "open": trusted(), "end": trusted(), "untrusted_publishes": 0, "host": here()},
        {"ordinal": 2, "open": trusted(), "end": null, "untrusted_publishes": null, "host": here()},
    ]);
    assert_eq!(restart["attaches"], attaches);
    assert_eq!(restart["shows"], Value::Null);

    // A row under the judged open's session: a key was written again behind the open.
    let mut cycle = restarted(SEGMENT);
    let header = cycle.saved.exercise.header();
    let (&key, &version) = cycle.mem.held.iter().next().unwrap();
    let (_, mut book) = Book::open(cycle.saved.dir(), &header).unwrap().unwrap();
    book.append(Op::Fill, key, version, OWN + 2).unwrap();
    drop(book);
    let (exit, result) = judged(&mut cycle, &RESTARTED, 0);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:key-rewritten"))
    );

    // An earlier tenure whose last reading is trusted and one of whose publishes read untrusted.
    let mut cycle = restarted(SEGMENT);
    restated(&cycle.saved, "end", 1, &ended_under(trusted(), 1));
    let (exit, result) = judged(&mut cycle, &RESTARTED, 0);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:clock-untrusted"))
    );
    let mut cycle = restarted(SEGMENT);
    restated(
        &cycle.saved,
        "end",
        1,
        &ended_under(segment("untrusted", json!("Disrupted")), 0),
    );
    let (exit, result) = judged(&mut cycle, &RESTARTED, 0);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:clock-untrusted"))
    );

    // A judged open that is no warm open: behind an owner that left no end record the cell's rules admit a cold
    // open and the check writes each key again.
    let mut cycle = restarted(SEGMENT);
    std::fs::remove_file(cycle.saved.held().join(record_name("end", 1))).unwrap();
    let cold = OpenRecord {
        session: Some(OWN + 2),
        ..open_of(Opened::Cold)
    };
    let line = super::exercise::open_record(&cycle.saved.exercise.base, 2, &cold);
    state::publish(
        &cycle.saved.held(),
        &record_name("open", 2),
        line.as_bytes(),
    )
    .unwrap();
    restated(
        &cycle.saved,
        "open",
        2,
        &opened_under(trusted(), Value::Null),
    );
    cycle.mem.held.clear();
    let (exit, result) = judged(&mut cycle, &RESTARTED, 0);
    let (ok, code) = verdict(&result);
    assert_eq!((exit, ok), (0, false), "{code}");
    assert_eq!(code, "check:open-not-warm");
}

/// The wrong form this case turns down: a check under the restart word that judges the open it connects under
/// and does not ask at that connection, as the cell's own check asks, whether the cycle holds a hold record by
/// then. It would judge a cycle that a start holds at an instant as a cycle with none.
#[test]
fn the_restart_word_refuses_a_cycle_that_holds_a_hold_record_at_its_connection() {
    let mut cycle = restarted(SEGMENT);
    let asked = cycle.mem.asked;
    // The check's words were read ahead of this record, as a check reads them ahead of its connection.
    let hold = record_name("hold", 2);
    state::publish(&cycle.saved.held(), &hold, b"{}\n").unwrap();
    let (exit, result) = judged(&mut cycle, &RESTARTED, 0);
    assert_eq!((exit, result), (2, None), "a hold record at the connection");
    assert_eq!(cycle.mem.asked, asked, "no request behind the refusal");
    let report = state::read(cycle.saved.dir(), &record_name("check", 2));
    assert_eq!(report.unwrap(), None, "no report behind the refusal");
    std::fs::remove_file(cycle.saved.held().join(&hold)).unwrap();
    let (exit, result) = judged(&mut cycle, &RESTARTED, 0);
    assert_eq!((exit, verdict(&result)), (0, (true, "Open")));
}

/// The wrong form this case turns down: a check of a restart that reads the keys alone, so that a load which
/// installed fewer entries than the ledger holds alive passes where every key answers.
#[test]
fn the_restart_word_gives_no_pass_where_the_load_installed_an_entry_fewer() {
    let short = || {
        let cycle = restarted(SEGMENT);
        let members = opened_under(trusted(), counts(cycle.alive - 1, 0));
        restated(&cycle.saved, "open", 2, &members);
        cycle
    };
    let mut cycle = short();
    let (exit, faulted, result) = plainly(&mut cycle, Provider::Segment);
    assert_eq!(
        (exit, faulted, verdict(&result)),
        (0, false, (true, "Open")),
        "with no word"
    );
    let mut cycle = short();
    let (exit, result) = judged(&mut cycle, &RESTARTED, 0);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:load-short")),
        "with the word"
    );
    let restart = &result.as_ref().unwrap()["restart"];
    assert_eq!(restart["load"], counts(cycle.alive - 1, 0));
    assert_eq!(restart["alive"], json!(cycle.alive));
}

/// The wrong form this case turns down: a check of a restart that passes a warm load which left an entry out
/// under a trusted reading. The cell's check gives such a load no verdict, with the word as without it.
#[test]
fn the_restart_word_gives_no_pass_where_the_load_left_an_entry_out() {
    let left = || {
        let cycle = restarted(SEGMENT);
        let members = opened_under(trusted(), counts(cycle.alive - 1, 1));
        restated(&cycle.saved, "open", 2, &members);
        cycle
    };
    let mut cycle = left();
    let (exit, result) = judged(&mut cycle, &RESTARTED, 0);
    assert_eq!((exit, result), (1, None), "no RESULT with the word");
    assert!(
        state::read(cycle.saved.dir(), &record_name("check", 2))
            .unwrap()
            .is_none()
    );
    let mut cycle = left();
    let (exit, faulted, result) = plainly(&mut cycle, Provider::Segment);
    assert_eq!(
        (exit, faulted, result),
        (1, false, None),
        "and none without it"
    );
}

const IN_SERVICE: [(&str, &str); 2] = [(CLOCK, "segment"), (EXERCISE, "volume-in-service")];
const LIVED_S: u64 = 100;
const INSIDE_NS: u64 = FILLED_NS + 10 * SECOND_NS;
const BEHIND_NS: u64 = FILLED_NS + 300 * SECOND_NS;

fn lived() -> (Words, u64, String) {
    let key = *alive(&pattern()).keys().min().unwrap();
    let lifetime = Lifetime {
        key,
        seconds: LIVED_S,
    };
    let words = Words {
        lifetime: Some(lifetime),
        ..SEGMENT
    };
    (words, key, format!("{key}:{LIVED_S}"))
}

/// The member `lifetime` of a RESULT whose check read the provider at `at_ns` and found `found` on the side `read`.
fn lifetime_of(key: u64, at_ns: u64, read: &str, found: &str) -> Value {
    json!({
        "key": key,
        "version": alive(&pattern())[&key],
        "seconds": LIVED_S,
        "end_earliest_ns": FILLED_NS + LIVED_S * SECOND_NS,
        "end_latest_ns": FILLED_NS + WIDTH_NS + LIVED_S * SECOND_NS,
        "read_earliest_ns": at_ns,
        "read_latest_ns": at_ns + WIDTH_NS,
        "read": read,
        "found": found,
    })
}

/// The wrong form this case turns down: a check that reads the new side's record alone, so that an old side
/// under a made clock, one whose clock was not trusted, or one that states no host passes behind a new side that
/// reads the shipped clock trusted.
#[test]
fn the_check_of_volume_in_service_reads_the_records_of_both_sides() {
    let (words, key, word) = lived();
    let named = [IN_SERVICE[0], IN_SERVICE[1], (LIFETIME, word.as_str())];
    let mut cycle = restarted(words);
    let (exit, result) = judged(&mut cycle, &named, INSIDE_NS);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (true, "Open")),
        "both sides under the host's clock"
    );
    let result = result.unwrap();
    assert_eq!(
        result["lifetime"],
        lifetime_of(key, INSIDE_NS, "ahead", "bytes")
    );
    assert_eq!(result["restart"]["clock"], trusted());
    let hosts: Vec<&Value> = (result["restart"]["attaches"].as_array().unwrap().iter())
        .map(|attach| &attach["host"])
        .collect();
    assert_eq!(
        hosts,
        [&here(), &here()],
        "both sides' hosts and boots, as their records state them"
    );

    // The old side's record with the member untrusted, absent, and of the made clock.
    let old = |edit: &dyn Fn(&Restart)| {
        let mut cycle = restarted(words);
        edit(&cycle);
        let (exit, result) = judged(&mut cycle, &named, INSIDE_NS);
        assert_eq!(exit, 0);
        let result = result.unwrap();
        let code = result["reason_code"].as_str().unwrap().to_owned();
        (
            result["ok"] == true,
            code,
            result["restart"]["shows"].clone(),
        )
    };
    let made = json!("an open under a made clock");
    let untrusted = old(&|cycle| {
        let members = opened_under(segment("untrusted", json!("Disrupted")), Value::Null);
        restated(&cycle.saved, "open", 1, &members);
    });
    assert_eq!(
        untrusted,
        (false, "check:clock-untrusted".to_owned(), Value::Null)
    );
    let absent = old(&|cycle| unstated(&cycle.saved, "open", 1, &OPEN_MEMBERS));
    assert_eq!(absent, (false, "check:made-clock".to_owned(), made.clone()));
    let scripted_old = old(&|cycle| {
        restated(
            &cycle.saved,
            "open",
            1,
            &opened_under(scripted(), Value::Null),
        );
    });
    assert_eq!(
        scripted_old,
        (false, "check:made-clock".to_owned(), made.clone())
    );
    let ended_made =
        old(&|cycle| unstated(&cycle.saved, "end", 1, &["clock", "untrusted_publishes"]));
    assert_eq!(
        ended_made,
        (false, "check:made-clock".to_owned(), made.clone())
    );
    let ended_untrusted = old(&|cycle| {
        let members = ended_under(segment("untrusted", json!("Disrupted")), 0);
        restated(&cycle.saved, "end", 1, &members);
    });
    assert_eq!(ended_untrusted.1, "check:clock-untrusted");

    // Both sides under the made clock: the check names the exercise, and a made clock takes no lifetime.
    let mut cycle = restarted(SCRIPTED);
    let (exit, result) = judged(&mut cycle, &[IN_SERVICE[1]], INSIDE_NS);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:made-clock")),
        "both sides made"
    );
    assert_eq!(result.unwrap()["restart"]["shows"], made);

    // A side whose record states no host: the two clocks may never have met, and the check passes no guess.
    for start in [1, 2] {
        let unhosted = old(&|cycle| {
            restated(&cycle.saved, "open", start, &[("host", Value::Null)]);
        });
        assert_eq!(unhosted.1, "check:host-unstated", "start {start}");
    }

    // No lifetime named, a key read behind its end, and a key that did not come back inside its life.
    let mut cycle = restarted(words);
    let (exit, result) = judged(&mut cycle, &IN_SERVICE, INSIDE_NS);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:lifetime-unstated"))
    );
    let mut cycle = restarted(words);
    cycle.mem.held.remove(&key);
    let (exit, result) = judged(&mut cycle, &named, BEHIND_NS);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:lifetime-ended"))
    );
    let mut cycle = restarted(words);
    cycle.mem.held.remove(&key);
    let (exit, result) = judged(&mut cycle, &named, INSIDE_NS);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:3")),
        "a key lost inside its life"
    );
}

/// The wrong form this case turns down: a check that takes the lifetime key as any other, which reads a right
/// miss behind its end as a lost entry, and one that takes a hit behind its end or a miss inside its life.
#[test]
fn a_check_states_what_the_lifetime_key_answered_inside_its_life_and_behind_its_end() {
    let (words, key, word) = lived();
    let named = [(CLOCK, "segment"), (LIFETIME, word.as_str())];
    let lifetime = |result: &Option<Value>| result.as_ref().unwrap()["lifetime"].clone();
    let written = json!({
        "form": 1, "run": "made-run-1", "cycle": 4, "ordinal": 1, "key": key,
        "version": alive(&pattern())[&key], "seconds": LIVED_S,
        "end_earliest_ns": FILLED_NS + LIVED_S * SECOND_NS,
        "end_latest_ns": FILLED_NS + WIDTH_NS + LIVED_S * SECOND_NS,
    });
    let record = record_of(&restarted(words).saved, "lifetime", 1);
    assert_eq!(record, written, "the fill's lifetime record");

    let mut cycle = restarted(words);
    let (exit, result) = judged(&mut cycle, &named, INSIDE_NS);
    assert_eq!((exit, verdict(&result)), (0, (true, "Open")));
    assert_eq!(
        lifetime(&result),
        lifetime_of(key, INSIDE_NS, "ahead", "bytes")
    );

    let mut cycle = restarted(words);
    cycle.mem.held.remove(&key);
    let (exit, result) = judged(&mut cycle, &named, BEHIND_NS);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:lifetime-ended"))
    );
    assert_eq!(
        lifetime(&result),
        lifetime_of(key, BEHIND_NS, "behind", "miss")
    );

    let mut cycle = restarted(words);
    let (exit, result) = judged(&mut cycle, &named, BEHIND_NS);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:lifetime-outlived"))
    );
    assert_eq!(
        lifetime(&result),
        lifetime_of(key, BEHIND_NS, "behind", "bytes")
    );

    let mut cycle = restarted(words);
    cycle.mem.held.remove(&key);
    let (exit, result) = judged(&mut cycle, &named, INSIDE_NS);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:3")),
        "a miss inside the life is rule 3's"
    );
    assert_eq!(
        lifetime(&result),
        lifetime_of(key, INSIDE_NS, "ahead", "miss")
    );

    // Behind the end with another key lost beside it, rule 3 keeps its name.
    let mut cycle = restarted(words);
    let other = *cycle
        .mem
        .held
        .keys()
        .filter(|other| **other != key)
        .min()
        .unwrap();
    cycle.mem.held.remove(&key);
    cycle.mem.held.remove(&other);
    let (exit, result) = judged(&mut cycle, &named, BEHIND_NS);
    assert_eq!((exit, verdict(&result)), (0, (false, "check:3")));

    // At the end neither side is stated.
    let at_end = FILLED_NS + LIVED_S * SECOND_NS;
    let mut cycle = restarted(words);
    let (exit, result) = judged(&mut cycle, &named, at_end);
    assert_eq!(
        (exit, verdict(&result)),
        (0, (false, "check:lifetime-at-end"))
    );
    assert_eq!(lifetime(&result), lifetime_of(key, at_end, "at", "bytes"));

    // Another lifetime than the fill recorded, and no record at all, end ahead of the connection.
    let mut cycle = restarted(words);
    let other = format!("{key}:{}", LIVED_S + 1);
    let renamed = [(CLOCK, "segment"), (LIFETIME, other.as_str())];
    assert_eq!(judged(&mut cycle, &renamed, INSIDE_NS), (2, None));
    let mut cycle = restarted(SEGMENT);
    assert_eq!(
        judged(&mut cycle, &named, INSIDE_NS),
        (2, None),
        "no fill stated a lifetime"
    );
    assert_eq!(
        cycle.mem.asked,
        pattern().acts().len(),
        "no request of the check reached the owner"
    );

    // A fill names a key whose last act of the pattern is no fill.
    let gone = (0..KEYS)
        .find(|key| !alive(&pattern()).contains_key(key))
        .unwrap();
    let saved = Saved::beside(Opened::Cold);
    state::publish(&saved.held(), CLOCK_MARK, Clock::mark().as_bytes()).unwrap();
    restated(&saved, "open", 1, &opened_under(trusted(), Value::Null));
    restated(&saved, "ready", 1, &[("clock", trusted())]);
    let unfilled = Words {
        lifetime: Some(Lifetime {
            key: gone,
            seconds: LIVED_S,
        }),
        ..SEGMENT
    };
    let (faulted, now, mut mem) = (Cell::new(false), || None, Mem::new());
    let held = &mut mem;
    let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(held);
    let exit = filled(
        &saved.exercise,
        hosted::filling(unfilled, connect, (&faulted, &now)),
    );
    assert_eq!((exit != 0, faulted.get()), (true, true), "key {gone}");

    // The words of a check: another word of the restart or of the exercise, and a word beside an event or a hold.
    let refused = |more: &[(&str, &str)], event| {
        let mut exercise = cycle.saved.exercise.clone();
        exercise.event = event;
        hosted::checking(&words_of(more), &exercise, false).unwrap_err()
    };
    let plain = super::rules::Event::Plain;
    refused_by(&refused(&[(RESTART, "host")], plain), RESTART);
    refused_by(&refused(&[(RESTART, "")], plain), RESTART);
    assert!(refused(&[(EXERCISE, "restart")], plain).starts_with(EXERCISE));
    refused_by(
        &refused(&[(RESTART, "host-clock")], super::rules::Event::Cut),
        RESTART,
    );
    let held = hosted::checking(
        &words_of(&[(RESTART, "host-clock")]),
        &cycle.saved.exercise,
        true,
    );
    refused_by(&held.unwrap_err(), RESTART);
    let none = hosted::checking(&words_of(&[]), &cycle.saved.exercise, false).unwrap();
    assert!(
        !none.judges(),
        "a check with no word judges as the cell's rules do"
    );
}

fn words_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    words(pairs)
}
