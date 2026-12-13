use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::super::cell::channel::{Call, Remote, Replied, Reply};
use super::super::cell::exercise::{Scene, fill, judged};
use super::super::cell::ledger::{Book, Header, Ledger};
use super::super::cell::measure::{Stopped, clock_us};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Act, Fate, Pattern as Acts};
use super::super::cell::rules::{
    Composition, Event, OPENED_COLD, OPENED_FRESH, OPENED_WARM, Opening, unjudged,
};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::state;
use super::ops::{Link, PLANT, Plant};
use super::owner::{BOUNDS, SERVICING, Tenured};
use super::owner_tests::{Doubled, Run, SEED, rig, shape, tenured_by};
use super::sizing;
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::storage::device::disk::CommandToken;
use crate::storage::device::sim::{SimControl, Stage};
use crate::storage::owner_fixture::TestPlatform;

const SPAN: Duration = Duration::from_secs(20);
const KEYS: u64 = 12;
const FIRST_BOOT: &str = "6f2a9a1c-0000-4000-8000-0000000000a1";
const SECOND_BOOT: &str = "6f2a9a1c-0000-4000-8000-0000000000a2";

fn acts() -> Acts {
    Acts::new(SEED, KEYS, shape().classes.clone(), &[3, 1]).unwrap()
}

fn header() -> Header {
    Header::new(RUN, CYCLE, SEED, KEYS)
}

fn largest() -> usize {
    shape().largest().unwrap()
}

fn asked(acts: &Acts, act: Act) -> Request {
    Request {
        op: act.op,
        key: act.key,
        version: act.version,
        class: acts.class(act.key),
    }
}

type Clocked = Remote<fn() -> Option<u64>>;

fn remote(dir: &std::path::Path) -> Result<Clocked, String> {
    let clock = clock_us as fn() -> Option<u64>;
    Remote::adopt(dir, (RUN, CYCLE), largest(), (clock, SPAN))
}

fn opening(dir: &std::path::Path, ordinal: u64) -> Opening {
    let name = format!("cell-open.{ordinal}");
    let text = state::read(dir, &name).unwrap().expect("the open record");
    let mut opening = Opening::parse(&text).expect("a gated open record parses");
    let gated = state::read(dir, &format!("cell-gated.{ordinal}"));
    let gated: serde_json::Value =
        serde_json::from_str(gated.unwrap().unwrap().trim_end()).unwrap();
    let named = gated["checkpoint_named"].as_bool().unwrap();
    opening.composition = Composition::Cache { named };
    opening
}

#[derive(Clone, Default)]
struct Held {
    removals: Rc<Cell<bool>>,
    killed: Rc<Cell<bool>>,
    tokens: Rc<RefCell<Vec<CommandToken>>>,
}

impl Held {
    fn hook(&self, rig: &mut Sim<'_>, region: std::ops::Range<u64>) {
        let attached = Rc::new(RefCell::new(None::<SimControl>));
        let watched = Rc::clone(&attached);
        rig.watch = Some(Box::new(move |control| {
            *watched.borrow_mut() = control.cloned();
        }));
        let held = self.clone();
        let servicing = move || {
            let attached = attached.borrow();
            let Some(control) = attached.as_ref() else {
                return;
            };
            let stage = Stage::Execute;
            let ready = control
                .ready(stage)
                .into_iter()
                .zip(control.candidates(stage));
            for (token, candidate) in ready {
                let bytes = candidate.0;
                let start = u64::from_be_bytes([0, 0, 0, 0, 0, bytes[13], bytes[14], bytes[15]]);
                let removal = bytes[10] == 1 && region.contains(&start);
                if held.killed.get() || (held.removals.get() && removal) {
                    control.hold(token);
                    held.tokens.borrow_mut().push(token);
                }
            }
        };
        SERVICING.with(|hook| *hook.borrow_mut() = Some(Box::new(servicing)));
    }
}

fn unhooked() {
    SERVICING.with(|hook| hook.borrow_mut().take());
}

fn invalidations(acts: &Acts) -> Vec<Act> {
    (acts.steps())
        .filter(|act| act.op == Op::Invalidate)
        .collect()
}

struct Killed {
    tenured: Tenured,
    filled: Result<(), String>,
    page: Vec<u8>,
}

fn killed(setup: &Setup, rig: &mut Sim<'_>, doubled: &mut Doubled, shrinks: bool) -> Killed {
    let acts = acts();
    let pattern = super::commands::counted(&acts);
    let layout = sizing::sized(&shape(), pattern, &BOUNDS).unwrap().layout;
    let delta = 9 + u64::from(layout.slots) * u64::from(layout.slot_units);
    let held = Held::default();
    held.hook(rig, delta..layout.units);
    let invalidated = invalidations(&acts);
    let gone = |act: &Act| acts.fate(act.key) == Fate::Invalidated;
    let first = invalidated
        .iter()
        .position(gone)
        .expect("a key the pattern invalidates for good");
    let next = invalidated
        .get(first + 1)
        .expect("two invalidations share the one page");
    let (removing, second) = (asked(&acts, invalidated[first]), asked(&acts, *next));
    let last = asked(&acts, acts.steps().last().unwrap());
    let stop = Arc::new(AtomicBool::new(false));
    let (raised, removals, killing) = (
        Arc::clone(&stop),
        Rc::clone(&held.removals),
        Rc::clone(&held.killed),
    );
    let link: Link = Box::new(move |(request, ended), _| {
        let Some(request) = request else {
            return;
        };
        if request == removing {
            removals.set(true);
        }
        if shrinks && request == second {
            crate::storage::page_coverage::SHRINKS.with(|plant| plant.set(ended.is_none()));
        }
        if request == last && ended.is_none() {
            killing.set(true);
            raised.store(true, Ordering::Release);
        }
    });
    PLANT.with(|planted| {
        *planted.borrow_mut() = Plant {
            link: Some(link),
            ..Plant::default()
        }
    });
    super::super::cell::commands::taken(&setup.state, 1, FIRST_BOOT, true).unwrap();
    let dir = setup.state.clone();
    let (tenured, filled) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let mut remote = remote(&dir)?;
            let session = opening(&dir, 1).session.ok_or("no session")?;
            fill(&mut remote, &dir, (&header(), session), &acts)
        });
        let run = Run {
            pattern,
            stop: Some(&stop),
            stops_at_open: false,
            patience_us: 200_000,
            ..Run::of(1)
        };
        let tenured = tenured_by(rig, doubled, setup, run);
        (tenured, client.join().unwrap())
    });
    unhooked();
    crate::storage::page_coverage::SHRINKS.with(|plant| plant.set(false));
    assert!(held.killed.get(), "the kill's request reached the owner");
    let shard = super::owner_tests::shard_record(setup);
    let (mut client, _) = crate::soak::gated_client(&setup.lock).unwrap();
    let key = crate::storage::store::Key::Page(shard.shard, 0);
    let page = client
        .read::<crate::failover::records::CoveragePage>(key)
        .unwrap();
    Killed {
        tenured,
        filled,
        page: page.value().entries.clone(),
    }
}

fn served<T: Send>(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    judge: impl FnOnce(&mut dyn Call, &Opening) -> T + Send,
) -> (Tenured, T) {
    let pattern = super::commands::counted(&acts());
    let requested = AtomicBool::new(false);
    let dir = setup.state.clone();
    std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let judged = remote(&dir).map(|mut remote| judge(&mut remote, &opening(&dir, 2)));
            requested.store(true, Ordering::Release);
            judged
        });
        let run = Run {
            pattern,
            requested: Some(&requested),
            stops_at_open: false,
            ..Run::of(2)
        };
        let tenured = tenured_by(rig, doubled, setup, run);
        let judged = client.join().unwrap();
        let judged = judged.unwrap_or_else(|why| panic!("{why}: {tenured:?}"));
        (tenured, judged)
    })
}

fn judge(
    dir: &std::path::Path,
    call: &mut dyn Call,
    open: &Opening,
    event: Event,
) -> Result<serde_json::Value, String> {
    let acts = acts();
    let (ledger, mut book) = Book::open(dir, &header()).unwrap().unwrap();
    let scene = Scene {
        pattern: &acts,
        open,
        clean: false,
        event,
        peer: None,
        start_us: None,
    };
    judged(&scene, (ledger, &mut book), Some(call), &mut clock_us).map(|(result, _)| result)
}

fn ledger(dir: &std::path::Path) -> Ledger {
    Book::open(dir, &header()).unwrap().unwrap().0
}

fn rebooted<'a>(killed: &Sim<'_>, arena: &'a crate::storage::BufferArena<TestPlatform>) -> Sim<'a> {
    let (mut rig, _) = rig(arena);
    rig.media = Rc::clone(&killed.media);
    rig
}

fn planted_cold(open: &Opening) -> Opening {
    Opening {
        open: Opened::Cold,
        reason_code: OPENED_COLD.to_owned(),
        ..open.clone()
    }
}

fn raised(open: &Opening) -> Opening {
    let generation = open.generation.unwrap() + 1;
    Opening {
        open: Opened::Cold,
        reason_code: OPENED_COLD.to_owned(),
        generation: Some(generation),
        session: Some((generation << 32) | (open.session.unwrap() & u64::from(u32::MAX))),
        composition: Composition::Cache { named: false },
        ..open.clone()
    }
}

struct Resessioned<'c>(&'c mut dyn Call, Option<u64>);

impl Call for Resessioned<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.0.call(request)?;
        Ok(Reply {
            session: self.1.unwrap_or(reply.session),
            ..reply
        })
    }
}

fn reason(result: &serde_json::Value) -> &str {
    result["reason_code"].as_str().unwrap()
}

#[test]
fn a_killed_owner_s_next_start_in_a_second_boot_opens_warm_and_the_checker_passes() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let first = killed(&setup, &mut rig, &mut doubled, false);
    assert_eq!(
        (first.tenured.open, first.tenured.code.as_str()),
        (Opened::Cold, OPENED_FRESH),
        "{:?}",
        first.tenured
    );
    assert!(
        matches!(first.tenured.stopped, Stopped::Unproven(_)),
        "a killed tenure proves no stop: {:?}",
        first.tenured
    );
    assert!(
        first.filled.is_err(),
        "the act in flight at the kill has no reply"
    );
    let dir = setup.state.clone();
    let written = ledger(&dir);
    assert_eq!(written.lines.len() + 1, acts().steps().count());
    let in_flight = acts().steps().last().unwrap();
    assert_eq!(unjudged(&acts(), &written), Some(in_flight.key));
    let refused = super::super::cell::measure::marked(&dir, FIRST_BOOT).unwrap_err();
    assert!(refused.contains("reboot the host"), "{refused}");
    super::super::cell::measure::marked(&dir, SECOND_BOOT).unwrap();
    super::super::cell::commands::taken(&dir, 2, SECOND_BOOT, true).unwrap();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, results) = served(&setup, &mut rig, &mut doubled, |call, open| {
        [
            (open.clone(), Event::Plain),
            (planted_cold(open), Event::Plain),
            (open.clone(), Event::Cut),
            (raised(open), Event::Cut),
            (raised(open), Event::Plain),
        ]
        .map(|(open, event)| {
            let mut planted = Resessioned(&mut *call, open.session);
            (open.clone(), judge(&dir, &mut planted, &open, event))
        })
    });
    let results = results.map(|(open, judged)| (open, judged.unwrap()));
    assert_eq!(
        (second.open, second.code.as_str(), &second.stopped),
        (Opened::Warm, OPENED_WARM, &Stopped::Clean),
        "{second:?}"
    );
    let [
        (open, plain),
        (_, planted),
        (_, cut),
        (_, planted_cut),
        (_, control),
    ] = results;
    assert_eq!(open.composition, Composition::Cache { named: true });
    assert!(plain["ok"].as_bool().unwrap(), "{plain}");
    assert_eq!(reason(&plain), OPENED_WARM, "{plain}");
    assert_eq!(
        reason(&planted),
        "check:3",
        "a cold open behind a named checkpoint"
    );
    assert!(
        cut["ok"].as_bool().unwrap(),
        "the generation stays the ledger's: {cut}"
    );
    let generation = written.lines.iter().map(|line| line.session >> 32).max();
    assert_eq!(open.generation, generation);
    assert_eq!(reason(&planted_cut), "check:7", "{planted_cut}");
    assert!(
        control["ok"].as_bool().unwrap(),
        "the control arm: {control}"
    );
}

#[test]
fn a_coverage_write_that_drops_the_first_of_two_invalidations_on_one_page_reads_check_2() {
    let mut pages = Vec::new();
    for shrinks in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let first = killed(&setup, &mut rig, &mut doubled, shrinks);
        assert!(matches!(first.tenured.stopped, Stopped::Unproven(_)));
        pages.push(first.page);
        let dir = setup.state.clone();
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let (second, result) = served(&setup, &mut rig, &mut doubled, |call, open| {
            judge(&dir, call, open, Event::Plain)
        });
        let result = result.unwrap();
        assert_eq!(second.open, Opened::Warm, "{second:?}");
        match shrinks {
            false => assert!(result["ok"].as_bool().unwrap(), "{result}"),
            true => {
                assert!(
                    pages[1].len() < pages[0].len(),
                    "the plant dropped an entry"
                );
                assert_eq!(reason(&result), "check:2", "{result}");
            }
        }
    }
}

#[test]
fn the_cache_s_three_open_codes_are_what_its_open_reason_prints() {
    use crate::storage::OpenReason;
    let printed = [
        OpenReason::OpenedWarm,
        OpenReason::OpenedCold,
        OpenReason::OpenedFresh,
    ]
    .map(|reason| reason.to_string());
    assert_eq!(printed, [OPENED_WARM, OPENED_COLD, OPENED_FRESH]);
}

fn gated_line(open: &str, code: &str, (owner_file, fallback): (bool, Option<&str>)) -> String {
    let session = (1_u64 << 32) | 2;
    let accepted = open != "refused";
    let value = serde_json::json!({
        "open": open,
        "reason_code": code,
        "format_version": crate::storage::recovery::BLOCK_VERSION,
        "generation": accepted.then_some(1),
        "session": accepted.then_some(session),
        "owner_file": owner_file,
        "fallback": fallback,
        "authority": "gated",
        "coverage": "store",
        "form": 1,
        "run": RUN,
        "cycle": CYCLE,
        "ordinal": 2,
    });
    format!("{value}\n")
}

#[test]
fn the_parse_admits_the_gated_words_with_the_cache_s_codes_alone() {
    let plain = (false, None);
    let admitted = [
        ("warm", OPENED_WARM, Opened::Warm),
        ("cold", OPENED_COLD, Opened::Cold),
        ("cold", OPENED_FRESH, Opened::Cold),
        ("refused", "Exit::Stopped", Opened::Refused),
        ("refused", "StoreError::Absent", Opened::Refused),
    ];
    for (open, code, read) in admitted {
        let parsed = Opening::parse(&gated_line(open, code, plain));
        let parsed = parsed.unwrap_or_else(|| panic!("{open} {code}"));
        assert_eq!((parsed.open, parsed.reason_code.as_str()), (read, code));
        assert_eq!(parsed.composition, Composition::Cache { named: false });
        assert_eq!(parsed.composition.words(), ("gated", "store"));
    }
    let refused = [
        ("warm", OPENED_COLD, plain),
        ("warm", "Open", plain),
        ("cold", OPENED_WARM, plain),
        ("cold", "Open", plain),
        ("refused", OPENED_WARM, plain),
        ("refused", OPENED_FRESH, plain),
        ("refused", "", plain),
        ("warm", OPENED_WARM, (true, None)),
        ("cold", OPENED_COLD, (true, Some("harness"))),
        ("cold", OPENED_COLD, (false, Some("harness"))),
    ];
    for (open, code, noted) in refused {
        let line = gated_line(open, code, noted);
        assert_eq!(Opening::parse(&line), None, "{line}");
    }
    let mixed = gated_line("warm", OPENED_WARM, plain).replace("\"store\"", "\"harness\"");
    assert_eq!(Opening::parse(&mixed), None, "{mixed}");
}

type Changed = Box<dyn Fn(&Acts, &mut [Replied])>;

struct Answers(Vec<Replied>, u64);

impl Call for Answers {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        Ok(Reply {
            session: self.1,
            replied: self.0[request.key as usize].clone(),
        })
    }
}

fn hit(bytes: Vec<u8>) -> Replied {
    Replied::Hit {
        version: 0,
        bytes,
        at_us: None,
        judged_error: false,
    }
}

const SESSION: u64 = (3 << 32) + 2;

fn warm() -> Opening {
    let line = gated_line("warm", OPENED_WARM, (false, None));
    let line = line.replace(&format!("{}", (1_u64 << 32) | 2), &SESSION.to_string());
    let mut open = Opening::parse(&line.replace("\"generation\":1", "\"generation\":3")).unwrap();
    open.composition = Composition::Cache { named: true };
    open
}

fn answered(change: impl FnOnce(&Acts, &mut [Replied])) -> serde_json::Value {
    answered_under(&warm(), change)
}

fn answered_under(open: &Opening, change: impl FnOnce(&Acts, &mut [Replied])) -> serde_json::Value {
    let setup = owner_setup();
    let acts = acts();
    let mut book = Book::create(&setup.state, &header()).unwrap();
    let steps: Vec<Act> = acts.steps().collect();
    for act in &steps[..steps.len() - 1] {
        book.append(act.op, act.key, act.version, SESSION).unwrap();
    }
    drop(book);
    let ledger = ledger(&setup.state);
    let mut replies: Vec<Replied> = (0..KEYS)
        .map(|key| match ledger.last(key) {
            Some(line) if line.op == Op::Fill => hit(acts.content(key, line.version)),
            _ => Replied::Miss,
        })
        .collect();
    change(&acts, &mut replies);
    let mut call = Answers(replies, SESSION);
    judge(&setup.state, &mut call, open, Event::Plain).unwrap()
}

#[test]
fn a_hit_s_bytes_take_the_issued_version_they_equal_and_bytes_of_none_read_check_1() {
    let passed = answered(|_, _| {});
    assert!(passed["ok"].as_bool().unwrap(), "{passed}");
    let last = acts().steps().last().unwrap();
    let twice = (0..KEYS)
        .find(|&key| acts().fate(key) == Fate::Twice)
        .unwrap();
    let rows: [(&str, Changed); 4] = [
        (
            "a hit of the act in flight at its version",
            Box::new(move |acts, replies| {
                replies[last.key as usize] = hit(acts.content(last.key, last.version));
            }),
        ),
        (
            "a miss of the act in flight",
            Box::new(move |_, replies| {
                replies[last.key as usize] = Replied::Miss;
            }),
        ),
        (
            "bytes of no issued version",
            Box::new(move |acts, replies| {
                replies[twice as usize] = hit(vec![0x5a; acts.length(twice)]);
            }),
        ),
        (
            "bytes below the key's last fill",
            Box::new(move |acts, replies| {
                replies[twice as usize] = hit(acts.content(twice, 1));
            }),
        ),
    ];
    for (row, change) in rows {
        let result = answered(change);
        let expected = match row {
            "a hit of the act in flight at its version" | "a miss of the act in flight" => {
                OPENED_WARM
            }
            _ => "check:1",
        };
        assert_eq!(reason(&result), expected, "{row}: {result}");
    }
    let fixture = Opening {
        reason_code: "Open".to_owned(),
        owner_file: true,
        composition: Composition::Fixture,
        ..warm()
    };
    assert!(fixture.consistent());
    let unmatched = answered_under(&fixture, |_, _| {});
    assert_eq!(
        reason(&unmatched),
        "check:1",
        "the fixture's words match no bytes: {unmatched}"
    );
}

#[test]
fn the_arm_word_event_or_unset_keeps_the_event_control_drops_it_and_another_word_is_refused() {
    let setup = owner_setup();
    let state = setup.state.to_str().unwrap().to_owned();
    let read = |arm: Option<&str>| {
        let var = |name: &str| {
            let value = match name {
                "KESTRIKE_CELL_RUN" => "made-run-1",
                "KESTRIKE_CELL_CYCLE" => "4",
                "KESTRIKE_CELL_DEVICE" => "/dev/nvme1n1",
                "KESTRIKE_CELL_BYTES" => "1073741824",
                "KESTRIKE_CELL_STATE" => state.as_str(),
                "KESTRIKE_CELL_LIMIT_S" => "160",
                "KESTRIKE_CELL_WC_MANIFEST" => "/etc/kestrike/wc.json",
                "KESTRIKE_CELL_WORKLOAD" => "/etc/kestrike/workload.json",
                "KESTRIKE_CELL_SEED" => "7",
                "KESTRIKE_CELL_EVENT" => "cut",
                "KESTRIKE_CELL_ARM" => arm?,
                _ => return None,
            };
            Some(std::ffi::OsString::from(value))
        };
        super::super::cell::exercise::Exercise::read(&var).map(|exercise| exercise.event)
    };
    assert_eq!(read(None), Ok(Event::Cut));
    assert_eq!(read(Some("event")), Ok(Event::Cut));
    assert_eq!(read(Some("control")), Ok(Event::Plain));
    for word in ["", "Control", "events", "none"] {
        assert_eq!(
            read(Some(word)),
            Err("KESTRIKE_CELL_ARM".to_owned()),
            "{word:?}"
        );
    }
}

mod custody {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};

    use super::super::super::cell::binding::{
        Binder, Host, Manifest, OwnerLock, Recorded, Resolved, Unbound, admitted_volume,
    };
    use super::super::super::cell::commands::Owner;
    use super::super::super::cell::exercise::{record_name, start_record};
    use super::super::super::cell::inputs::{Launch, Reader};
    use super::super::super::cell::measure::{Ahead, Left, Reads, Steps, Untenured};
    use super::super::super::cell::owner::{Cpus, Refused};
    use super::super::super::cell::state;
    use super::super::commands::Records;
    use crate::native::Environment;

    const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

    pub(super) fn free(state: &Path) -> OwnerLock {
        let started = std::time::Instant::now();
        loop {
            match OwnerLock::acquire(state) {
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(started.elapsed() < LOCK_WAIT, "the owner lock stayed held");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                acquired => break acquired.unwrap(),
            }
        }
    }

    pub(super) type Log = std::rc::Rc<RefCell<Vec<(String, bool, bool)>>>;

    pub(super) const WORKLOAD: &[u8] = include_bytes!("../cell/fixtures/workload.json");

    pub(super) struct Watched {
        pub(super) binder: Binder,
        pub(super) log: Log,
        pub(super) admitted: RefCell<Option<Recorded>>,
    }

    impl Watched {
        fn noted(&self, step: &str) {
            let dir = self.binder.state_dir();
            let took = (std::fs::read_dir(dir).unwrap()).any(|entry| {
                entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("cell-took.")
            });
            let marked = dir.join("cell-unstopped").exists();
            self.log.borrow_mut().push((step.to_owned(), took, marked));
        }
    }

    impl Reads for Watched {
        fn host(&self) -> &Host {
            Reads::host(&self.binder)
        }

        fn held(
            &self,
            lock: &OwnerLock,
            pair: (&str, &str),
        ) -> Result<Option<(Recorded, bool)>, String> {
            Reads::held(&self.binder, lock, pair)
        }

        fn resolved(&self, serial: &str) -> Result<Resolved, String> {
            Reads::resolved(&self.binder, serial)
        }
    }

    impl Steps for Watched {
        fn attached(&self, kind: &str) -> Result<(), String> {
            Steps::attached(&self.binder, kind)
        }

        fn state_dir(&self) -> &Path {
            Steps::state_dir(&self.binder)
        }

        fn bind(&self, _: &str, _: &Manifest, _: bool) -> Result<Option<Recorded>, Unbound> {
            unreachable!("the owner binds nothing")
        }

        fn bound(
            &self,
            state: &Path,
            _: &Recorded,
            _: &str,
            _: Option<Cpus>,
        ) -> Result<(OwnerLock, Environment), Untenured> {
            self.noted("bound");
            Ok((free(state), Environment::detached()))
        }

        fn release(&self, _: &str, _: Option<&Recorded>, _: Left<'_>) -> Result<Recorded, String> {
            unreachable!("the owner releases under its lock")
        }
    }

    impl Owner for Watched {
        fn admitted(
            &self,
            lock: &OwnerLock,
            pair: (&str, &str),
            serial: &str,
            whole: Option<&Recorded>,
        ) -> Result<Recorded, Refused> {
            self.noted("admitted");
            let admitted = admitted_volume(lock, pair, serial, whole)?;
            *self.admitted.borrow_mut() = Some(admitted.clone());
            Ok(admitted)
        }

        fn case(&self) -> &'static str {
            "watched"
        }

        fn passed(&self) -> Vec<(String, String)> {
            Vec::new()
        }

        fn recorded_serial(&self) -> Result<Option<String>, String> {
            Ok(None)
        }

        fn release_within(
            &self,
            lock: OwnerLock,
            _: &str,
            _: Option<&Recorded>,
            _: Left<'_>,
            _: Ahead<'_>,
        ) -> Result<Recorded, String> {
            self.noted("release");
            drop(lock);
            Err("the watched binder answers its release with no node to read".to_owned())
        }

        fn parts_by_read(&self) -> bool {
            false
        }
    }

    pub(super) struct Cycle {
        pub(super) root: PathBuf,
        pub(super) state: PathBuf,
        pub(super) host: Host,
        pub(super) vars: HashMap<String, String>,
    }

    impl Cycle {
        pub(super) fn new() -> Self {
            let home = std::env::var_os("HOME").map(PathBuf::from).unwrap();
            let states = home.join(".tmp/kestrike-gated-commands-tests");
            std::fs::create_dir_all(&states).unwrap();
            std::fs::set_permissions(&states, std::fs::Permissions::from_mode(0o700)).unwrap();
            let root = crate::scratch::own_dir(&states, "cycle", 0o700);
            let state = root.join("state");
            std::fs::create_dir(&state).unwrap();
            std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
            let mappings = crate::bind::mappings_tests::sample(None);
            mappings.write(&state.join("mappings")).unwrap();
            let host = Host::rooted(&root.join("host"), &mappings.instance, &mappings.boot);
            std::fs::write(root.join("workload.json"), WORKLOAD).unwrap();
            let meta = std::fs::metadata(&state).unwrap();
            let launch = Launch {
                id: "0123456789abcdef0123456789abcdef".to_owned(),
                state: (meta.dev(), meta.ino()),
            };
            let given = [
                ("RUN", "made-run-1".to_owned()),
                ("CYCLE", "4".to_owned()),
                ("DEVICE", "/dev/nvme1n1".to_owned()),
                ("BYTES", "1073741824".to_owned()),
                ("STATE", state.to_str().unwrap().to_owned()),
                ("LIMIT_S", "160".to_owned()),
                ("WC_MANIFEST", root.join("wc").to_str().unwrap().to_owned()),
                (
                    "WORKLOAD",
                    root.join("workload.json").to_str().unwrap().to_owned(),
                ),
                ("SEED", "7".to_owned()),
                ("KEYS", "8".to_owned()),
                (
                    "WORKLOAD_SHA256",
                    super::super::super::cell::tools::sha256_of(WORKLOAD),
                ),
            ];
            let mut vars: HashMap<String, String> = (given.into_iter())
                .map(|(name, value)| (Reader::name(name), value))
                .collect();
            vars.extend(launch.passed());
            Self {
                root,
                state,
                host,
                vars,
            }
        }

        pub(super) fn var(&self) -> impl Fn(&str) -> Option<std::ffi::OsString> + '_ {
            |name| self.vars.get(name).map(std::ffi::OsString::from)
        }

        pub(super) fn base(&self) -> super::super::super::cell::inputs::Base {
            Reader(&self.var()).base().unwrap()
        }

        pub(super) fn started(&mut self, ordinal: u64) {
            let base = self.base();
            let boot = crate::bind::mappings_tests::sample(None).boot;
            let start = start_record(&base, ordinal, &boot, (1_000_000, None, None), true);
            state::publish(
                &self.state,
                &record_name("start", ordinal),
                start.as_bytes(),
            )
            .unwrap();
            if ordinal == 1 {
                let serial = crate::bind::mappings_tests::sample(None)
                    .nvme
                    .unwrap()
                    .serial;
                let identity =
                    super::super::super::cell::record::identity(&base, &serial, "nvme1n1");
                let name = super::super::super::cell::record::IDENTITY;
                state::publish(&self.state, name, identity.as_bytes()).unwrap();
            }
            self.vars
                .insert(Reader::name("ORDINAL"), ordinal.to_string());
        }

        pub(super) fn kind(
            &self,
            log: &Log,
        ) -> impl Fn(Binder, Option<&str>) -> Result<Box<dyn Owner>, String> {
            let (host, state, log) = (self.host.clone(), self.state.clone(), log.clone());
            move |_, _| {
                Ok(Box::new(Watched {
                    binder: Binder::new(host.clone(), state.clone()),
                    log: log.clone(),
                    admitted: RefCell::new(None),
                }))
            }
        }

        pub(super) fn records<'r>(&'r self, host: &'r crate::bind::Host) -> Records<'r> {
            Records {
                host,
                metadata: &crate::bind::authority_tests::Placement,
            }
        }
    }

    impl Drop for Cycle {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    pub(super) fn ended(state: &Path, ordinal: u64) -> Option<String> {
        state::read(state, &record_name("end", ordinal)).unwrap()
    }

    pub(super) fn opened(state: &Path, ordinal: u64) -> serde_json::Value {
        let text = state::read(state, &record_name("open", ordinal))
            .unwrap()
            .unwrap();
        serde_json::from_str(text.trim_end()).unwrap()
    }
}

fn custody_calls(source: &str) -> Vec<&'static str> {
    let body = &source[source.find("\nfn tenure(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let calls = [
        "binder.admitted(",
        "hand.back(",
        "hand.attached(",
        "held_last(",
        "taken(",
        "relinquished(",
        "arena(",
        "hand.looked()",
        "hand.until(",
        "hand.parted(",
    ];
    let mut found: Vec<(usize, &'static str)> = (calls.iter())
        .flat_map(|call| body.match_indices(call).map(move |(at, _)| (at, *call)))
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(_, call)| call).collect()
}

#[test]
fn the_gated_tenure_takes_custody_through_the_fixture_tenure_s_steps_in_its_order() {
    let fixture = custody_calls(include_str!("../cell/commands.rs"));
    let gated = custody_calls(include_str!("commands.rs"));
    assert_eq!(gated, fixture);
    assert_eq!(fixture.first(), Some(&"binder.admitted("));
    assert_eq!(fixture.last(), Some(&"hand.parted("));
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    let mut cycle = custody::Cycle::new();
    let caller = (super::super::cell::commands::own_euid(), (0, &host));
    let logs = [custody::Log::default(), custody::Log::default()];
    cycle.started(1);
    drop(custody::free(&cycle.state));
    let fixture =
        super::super::cell::commands::owner_with(&cycle.var(), caller, &cycle.kind(&logs[0]));
    cycle.started(2);
    drop(custody::free(&cycle.state));
    let records = cycle.records(&cycle.host.0);
    let gated = super::commands::owner_under(&cycle.var(), caller, &cycle.kind(&logs[1]), &records);
    super::super::cell::exercise::composing(Composition::Fixture);
    assert_eq!((fixture, gated), (1, 1));
    let [fixture, gated] = logs.map(|log| log.borrow().clone());
    let steps: Vec<&str> = fixture.iter().map(|(step, _, _)| step.as_str()).collect();
    assert_eq!(steps, ["admitted", "bound", "release"], "{fixture:?}");
    assert_eq!(
        gated, fixture,
        "one sequence of custody steps, took records and marks"
    );
    let (first, second) = (
        custody::opened(&cycle.state, 1),
        custody::opened(&cycle.state, 2),
    );
    assert_eq!(
        (&first["authority"], &first["coverage"]),
        (&"fixture".into(), &"harness".into())
    );
    assert_eq!(
        (&second["authority"], &second["coverage"]),
        (&"gated".into(), &"store".into())
    );
    assert_eq!(
        first["reason_code"], second["reason_code"],
        "{first} {second}"
    );
    for ordinal in [1, 2] {
        let end = custody::ended(&cycle.state, ordinal).expect("an end record");
        assert!(end.contains("\"status\":1"), "{end}");
        let took = super::super::cell::exercise::record_name("took", ordinal);
        assert!(
            !cycle.state.join(took).exists(),
            "start {ordinal} cleared its took record"
        );
    }
    assert!(
        !cycle.state.join("cell-unstopped").exists(),
        "no custody mark stands"
    );
}

struct Lingering {
    ran: Vec<Vec<String>>,
    stopped: Vec<String>,
    unit: String,
}

impl super::super::cell::units::Units for Lingering {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<super::super::cell::units::Live>, String> {
        let live = (!self.ran.is_empty() && !self.stopped.contains(&self.unit)).then(|| {
            super::super::cell::units::Live {
                unit: self.unit.clone(),
                state: Some("active".to_owned()),
                named: true,
            }
        });
        Ok(live.into_iter().collect())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<super::super::cell::units::Stopped, String> {
        self.stopped.push(unit.to_owned());
        Ok(super::super::cell::units::Stopped::Ended)
    }
}

impl super::super::cell::units::Runner for Lingering {
    fn run(&mut self, words: &[String]) -> Result<(), super::super::cell::units::Unlaunched> {
        self.ran.push(words.to_vec());
        Ok(())
    }

    fn deadline(&self) -> Result<u64, String> {
        Ok(5_000_000)
    }

    fn shows(
        &mut self,
        unit: &str,
        _: &std::path::Path,
        _: u64,
        _: Option<&super::super::cell::inputs::Launch>,
    ) -> Result<bool, String> {
        Ok(unit == self.unit)
    }
}

#[test]
fn a_gated_start_whose_owner_leaves_no_open_record_by_its_limit_stops_the_unit_and_releases() {
    let cycle = custody::Cycle::new();
    let base = cycle.base();
    let binder = super::commands::Cased(super::super::cell::binding::Binder::new(
        cycle.host.clone(),
        cycle.state.clone(),
    ));
    let unit = super::super::cell::units::unit_name(&base, 1);
    let mut units = Lingering {
        ran: Vec::new(),
        stopped: Vec::new(),
        unit: unit.clone(),
    };
    let now = Cell::new(0_u64);
    let clock = || {
        now.set(now.get() + 1_000_000);
        Some(now.get())
    };
    let (released, mut out) = (Cell::new(0), Vec::new());
    let digest = super::super::cell::tools::sha256_of(custody::WORKLOAD);
    let unopened = super::super::cell::commands::submitted(
        &cycle.var(),
        &binder,
        (&base, 1, "/usr/bin/true", &digest),
        &mut units,
        &clock,
        |opened| super::super::cell::commands::opened_by(opened, &mut out),
        |_| {
            released.set(released.get() + 1);
            true
        },
    );
    let reasons = unopened.clone().unwrap_err();
    assert!(
        reasons
            .iter()
            .any(|why| why.contains("did not stand inside the limit")),
        "{reasons:?}"
    );
    assert_eq!(super::super::cell::commands::exit_told(unopened), 1);
    assert_eq!((released.get(), &units.stopped[..]), (1, &[unit][..]));
    let words = &units.ran[0];
    let exact = words.iter().position(|word| word == "--exact").unwrap();
    assert_eq!(words[exact + 1], super::commands::OWNER_CASE, "{words:?}");
    assert!(out.is_empty(), "no OPEN line");
}

#[test]
fn a_gated_start_exits_2_ahead_of_its_launch_where_the_sizing_refuses_the_workload() {
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the start's rows need the host's PID namespace");
        return;
    }
    let mut cycle = custody::Cycle::new();
    let manifest = format!(
        "kernel=6.1.0-wc\nconfig_sha256={}\npatch=distribution-unpatched\n\
         module=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1\n",
        "aa".repeat(32),
        "bb".repeat(32)
    );
    let wc = cycle.root.join("wc");
    std::fs::write(&wc, manifest).unwrap();
    std::fs::set_permissions(&wc, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let large = String::from_utf8(custody::WORKLOAD.to_vec())
        .unwrap()
        .replace("200000", "300000");
    let rows = [
        ("keys 8", Some("8"), None, 7),
        ("the default key count", None, None, 2),
        (
            "a class past one extent's payload",
            Some("8"),
            Some(large),
            2,
        ),
    ];
    for (row, keys, workload, exit) in rows {
        match keys {
            Some(keys) => cycle
                .vars
                .insert("KESTRIKE_CELL_KEYS".to_owned(), keys.to_owned()),
            None => cycle.vars.remove("KESTRIKE_CELL_KEYS"),
        };
        let text =
            workload.unwrap_or_else(|| String::from_utf8(custody::WORKLOAD.to_vec()).unwrap());
        std::fs::write(cycle.root.join("workload.json"), text).unwrap();
        let launched = Cell::new(0);
        let started = super::commands::start_under(
            &cycle.var(),
            (super::super::cell::commands::own_euid(), (0, &host)),
            &super::commands::ebs,
            |_| Lingering {
                ran: Vec::new(),
                stopped: Vec::new(),
                unit: String::new(),
            },
            |_, _, _, _, _, _| {
                launched.set(launched.get() + 1);
                7
            },
        );
        assert_eq!(
            (started, launched.get()),
            (exit, u32::from(exit == 7)),
            "{row}"
        );
    }
}
