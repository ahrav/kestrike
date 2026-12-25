use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use serde_json::json;

use super::super::cell::boundary::{Excluded, INSTANCE, Record, Silent};
use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::commands::{self, lifecycle, own_euid, readied};
use super::super::cell::exercise::{
    Exercise, composing, open_record, record_name, start_record, tenure_record,
};
use super::super::cell::ledger::{Book, LEDGER, Ledger};
use super::super::cell::ops::{Op, Outcome, Request};
use super::super::cell::owner::{OpenRecord, Opened};
use super::super::cell::pattern::{Fate, Pattern};
use super::super::cell::rules::{Arm, Composition, Event, OPENED_WARM, Opening};
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::boundary::{
    ASKED, CODE, COPY, DETACHED, FORMER, LISTED, Listening, SESSION, SUCCESSOR, dated, marking,
    probing, refusing, standby_refused,
};
use super::commands_tests::{FIRST_BOOT, based};
use super::owner_tests::SEED;
use crate::bind::authority_tests::{Setup, owner_setup};

const KEYS: u64 = 8;
const WORKLOAD: &[u8] = include_bytes!("../cell/fixtures/workload.json");
const FIXTURE: &str = "src/storage/device/spdk/hardware_tests/cell/fixtures/workload.json";
const A: &str = "i-0123456789abcdef0";
const B: &str = "i-0fedcba9876543210";
const OPENED: u64 = (2 << 32) + 2;
const TAKEN: u64 = (2 << 32) + 4;
const WRITTEN: u64 = 1_798_106_370;

struct Former {
    setup: Setup,
    exercise: Exercise,
    acts: Pattern,
}

impl Former {
    fn new() -> Self {
        INSTANCE.set(Some(A.to_owned()));
        let setup = owner_setup();
        let exercise = Exercise {
            base: based(&setup.state),
            workload: Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE),
            seed: SEED,
            keys: KEYS,
            event: Event::Plain,
            arm: Arm::Event,
            peer: None,
            boundary: None,
        };
        let (acts, _) = exercise.loaded().unwrap();
        let (base, dir) = (&exercise.base, setup.state.as_path());
        let serial = crate::bind::mappings_tests::sample(None)
            .nvme
            .unwrap()
            .serial;
        let identity = super::super::cell::record::identity(base, &serial, "nvme1n1");
        let publish = |name: &str, line: String| {
            state::publish(dir, name, line.as_bytes()).unwrap();
        };
        publish(super::super::cell::record::IDENTITY, identity);
        let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
        publish(&record_name("start", 1), start);
        publish(&record_name("tenure", 1), tenure_record(base, 1));
        readied(base, 1, &sha256_of(WORKLOAD)).unwrap();
        let opened = OpenRecord {
            open: Opened::Warm,
            reason_code: OPENED_WARM.to_owned(),
            reason: None,
            generation: Some(OPENED >> 32),
            session: Some(OPENED),
            owner_file: false,
            fallback: false,
            unproven: false,
            stop: None,
            cut: None,
        };
        let words = composing(Composition::Cache { named: None });
        publish(&record_name("open", 1), open_record(base, 1, &opened));
        drop(words);
        let gated = json!({
            "form": 1,
            "run": base.run,
            "cycle": base.cycle,
            "ordinal": 1,
            "owner": "gated",
            "why": "both owners stand",
            "checkpoint_named": true,
            "seeded": ["shard-0"],
            "played": ["attachment-listing"],
            "first_publish": {"cause": "time-ceiling", "turn_us": 7},
            "seed": SEED,
            "keys": KEYS,
        });
        publish(&record_name("gated", 1), format!("{gated}\n"));
        Self {
            setup,
            exercise,
            acts,
        }
    }

    fn dir(&self) -> &Path {
        &self.setup.state
    }

    fn filled(&self, acts: usize) {
        let mut book = Book::create(self.dir(), &self.exercise.header()).unwrap();
        for act in self.acts.acts().iter().take(acts) {
            book.append(act.op, act.key, act.version, OPENED).unwrap();
        }
        drop(book);
        let ledger = std::fs::File::options()
            .write(true)
            .open(self.dir().join(LEDGER))
            .unwrap();
        let written = UNIX_EPOCH + Duration::from_secs(WRITTEN) + Duration::from_millis(400);
        ledger.set_modified(written).unwrap();
    }

    fn record(&self) -> Option<String> {
        state::read(self.dir(), &record_name("boundary", 1)).unwrap()
    }

    fn mark(&self, words: &HashMap<String, OsString>) -> (i32, String) {
        let mut out = Vec::new();
        let var = |name: &str| words.get(name).cloned();
        let exit = marking(&var, &self.exercise, own_euid(), &mut out);
        (exit, String::from_utf8(out).unwrap())
    }
}

fn words(more: &[(&str, &str)]) -> HashMap<String, OsString> {
    let given = [
        (FORMER, A),
        (SUCCESSOR, B),
        (DETACHED, "2026-12-24T10:00:00Z"),
        (LISTED[0], "2026-12-24T10:05:00Z"),
        (LISTED[1], "2026-12-24T10:10:00Z"),
    ];
    (given.iter().chain(more))
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), OsString::from(value)))
        .collect()
}

fn invalidated(former: &Former) -> Vec<(u64, u64)> {
    let gone = |key: &u64| former.acts.fate(*key) != Fate::Once;
    (0..KEYS).filter(gone).map(|key| (key, 1)).collect()
}

fn marked(former: &Former, last: Option<(u64, u64)>, invalidated: Vec<(u64, u64)>) -> Record {
    Record {
        run: former.exercise.base.run.clone(),
        cycle: former.exercise.base.cycle,
        former: (A.to_owned(), OPENED),
        successor: (B.to_owned(), None),
        last_acknowledged: last.map(|(seq, key)| super::super::cell::boundary::Last {
            seq,
            key,
            at: "2026-12-24T09:59:30Z".to_owned(),
        }),
        invalidated,
        excluded: Excluded::Listing {
            detached: "2026-12-24T10:00:00Z".to_owned(),
            at: [
                "2026-12-24T10:05:00Z".to_owned(),
                "2026-12-24T10:10:00Z".to_owned(),
            ],
        },
        replies: Vec::new(),
        silent: None,
    }
}

#[test]
fn mark_records_the_former_s_session_its_last_acknowledged_line_and_each_invalidation() {
    let former = Former::new();
    let acts = former.acts.acts();
    assert!(invalidated(&former).len() >= 2, "the pattern invalidates");
    former.filled(acts.len());
    let (exit, out) = former.mark(&words(&[]));
    let line = former.record().expect("the boundary record");
    assert_eq!((exit, out), (0, format!("\nBOUNDARY {line}")));
    let last = (acts.len() as u64 - 1, acts.last().unwrap().key);
    let whole = marked(&former, Some(last), invalidated(&former));
    assert_eq!(Record::parse(&line), Ok(whole));

    let (exit, out) = former.mark(&words(&[]));
    assert_eq!((exit, out.as_str()), (2, ""), "a second mark");
    assert_eq!(
        former.record(),
        Some(line),
        "the first mark's record stands"
    );
}

#[test]
fn mark_states_no_line_for_a_cycle_with_no_fill_and_the_lines_ahead_of_a_cut_fill() {
    let unfilled = Former::new();
    let (exit, _) = unfilled.mark(&words(&[]));
    let line = unfilled.record().expect("the boundary record");
    let none = marked(&unfilled, None, Vec::new());
    assert_eq!((exit, Record::parse(&line)), (0, Ok(none)));
    assert!(
        !unfilled.dir().join(LEDGER).exists(),
        "mark creates no ledger"
    );
    drop(unfilled);

    let cut = Former::new();
    let fills = KEYS as usize;
    cut.filled(fills + 1);
    let (exit, _) = cut.mark(&words(&[]));
    let line = cut.record().expect("the boundary record");
    let first = cut.acts.acts()[fills];
    assert_eq!(first.op, Op::Invalidate, "the first act behind the fills");
    let ahead = marked(&cut, Some((fills as u64, first.key)), vec![(first.key, 1)]);
    assert_eq!((exit, Record::parse(&line)), (0, Ok(ahead)));
}

#[test]
fn mark_refuses_a_fill_under_way_a_held_lifecycle_lock_and_each_word_outside_its_form() {
    let former = Former::new();
    former.filled(former.acts.acts().len());
    let refused = |words: &HashMap<String, OsString>, what: &str| {
        let (exit, out) = former.mark(words);
        assert_eq!((exit, out.as_str()), (2, ""), "{what}");
        assert_eq!(former.record(), None, "{what}: no record");
    };
    let filling = Book::open(former.dir(), &former.exercise.header()).unwrap();
    refused(&words(&[]), "a fill that holds the ledger");
    drop(filling);
    let held = lifecycle(former.dir()).unwrap();
    refused(&words(&[]), "a command that holds the lifecycle lock");
    drop(held);
    let swapped = words(&[(FORMER, B), (SUCCESSOR, A)]);
    refused(&swapped, "a former that is another host than this one");
    for (name, value, what) in [
        (FORMER, B, "one cell as the former and the successor"),
        (SUCCESSOR, "host-b", "a successor that is no instance ID"),
        (
            DETACHED,
            "2026-12-24T10:05:00Z",
            "a detach at the first listing",
        ),
        (
            LISTED[0],
            "2026-12-24T10:10:00Z",
            "two listings at one instant",
        ),
        (
            LISTED[1],
            "2026-12-24T10:04:59Z",
            "a second listing ahead of the first",
        ),
        (
            LISTED[1],
            "2026-12-24 10:10:00",
            "an instant in another form",
        ),
        (DETACHED, "1798106400", "an instant as a number"),
    ] {
        refused(&words(&[(name, value)]), what);
    }
    for name in [FORMER, SUCCESSOR, DETACHED, LISTED[0], LISTED[1]] {
        let mut without = words(&[]);
        without.remove(&format!("KESTRIKE_CELL_{name}"));
        refused(&without, name);
    }
    let (exit, _) = former.mark(&words(&[]));
    assert_eq!(exit, 0, "the same directory with the words whole");
}

#[test]
fn an_instant_is_dated_in_whole_seconds_of_utc() {
    for (seconds, text) in [
        (0, "1970-01-01T00:00:00Z"),
        (951_782_400, "2000-02-29T00:00:00Z"),
        (1_766_622_845, "2025-12-25T00:34:05Z"),
        (WRITTEN, "2026-12-24T09:59:30Z"),
        (4_102_444_799, "2099-12-31T23:59:59Z"),
        (253_402_300_799, "9999-12-31T23:59:59Z"),
    ] {
        let at = UNIX_EPOCH + Duration::from_secs(seconds) + Duration::from_millis(999);
        assert_eq!(dated(at).as_deref(), Some(text), "{seconds}");
    }
    assert_eq!(
        dated(UNIX_EPOCH + Duration::from_secs(253_402_300_800)),
        None
    );
    assert_eq!(dated(UNIX_EPOCH - Duration::from_secs(1)), None);
}

struct Owner {
    asked: Vec<Request>,
    replies: VecDeque<Result<Replied, String>>,
    session: u64,
}

impl Owner {
    fn answering(replies: impl IntoIterator<Item = Result<Replied, String>>) -> Self {
        Self {
            asked: Vec::new(),
            replies: replies.into_iter().collect(),
            session: OPENED,
        }
    }
}

impl Call for &mut Owner {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.asked.push(request);
        let replied = self.replies.pop_front().expect("a reply for each ask")?;
        Ok(Reply {
            session: self.session,
            replied,
        })
    }
}

fn hit(version: u64) -> Replied {
    Replied::Hit {
        version,
        bytes: vec![7],
        at_us: None,
        judged_error: false,
    }
}

struct Probe<'p> {
    former: &'p Former,
    listens: &'p [bool],
    looks: Cell<usize>,
    connects: Cell<u32>,
}

impl<'p> Probe<'p> {
    fn over(former: &'p Former, listens: &'p [bool]) -> Self {
        Self {
            former,
            listens,
            looks: Cell::new(0),
            connects: Cell::new(0),
        }
    }

    fn run(&self, session: &str, connected: Result<&mut Owner, String>) -> (i32, String) {
        let name = format!("KESTRIKE_CELL_{SESSION}");
        let var = |asked: &str| (asked == name).then(|| OsString::from(session));
        let listening = |_: &Path| {
            let look = self.looks.get();
            self.looks.set(look + 1);
            Ok(self.listens[look])
        };
        let connect = |_: &Exercise, _: &Pattern, _: &Opening| {
            self.connects.set(self.connects.get() + 1);
            connected
        };
        let mut out = Vec::new();
        let seams = (&listening as Listening<'_>, connect);
        let exit = probing(&var, &self.former.exercise, own_euid(), seams, &mut out);
        (exit, String::from_utf8(out).unwrap())
    }
}

fn marked_whole() -> (Former, String) {
    let former = Former::new();
    former.filled(former.acts.acts().len());
    assert_eq!(former.mark(&words(&[])).0, 0);
    let line = former.record().unwrap();
    (former, line)
}

#[test]
fn probe_asks_the_former_owner_for_one_fill_and_one_get_of_an_acknowledged_key_and_records_each_reply()
 {
    for (replies, outcomes) in [
        (
            [Replied::Refused, Replied::Miss],
            [Outcome::Refused, Outcome::Miss],
        ),
        (
            [Replied::Error, Replied::Error],
            [Outcome::Error, Outcome::Error],
        ),
        ([Replied::Acked, hit(1)], [Outcome::Acked, Outcome::Hit]),
        (
            [Replied::Refused, Replied::Mismatched],
            [Outcome::Refused, Outcome::Mismatched],
        ),
    ] {
        let (former, line) = marked_whole();
        let mut owner = Owner::answering(replies.clone().map(Ok));
        let probe = Probe::over(&former, &[true]);
        let (exit, out) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
        let probed = former.record().unwrap();
        assert_eq!(
            (exit, out),
            (0, format!("\nBOUNDARY {probed}")),
            "{replies:?}"
        );
        let key = (0..KEYS)
            .find(|key| former.acts.fate(*key) != Fate::Invalidated)
            .unwrap();
        let version = match former.acts.fate(key) {
            Fate::Twice => 2,
            _ => 1,
        };
        let class = former.acts.class(key);
        let fill = Request {
            op: Op::Fill,
            key,
            version,
            class,
        };
        let get = Request {
            op: Op::Get,
            key,
            version: 0,
            class,
        };
        assert_eq!(
            owner.asked,
            [fill, get],
            "one fill, one get, no invalidation"
        );
        let expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            replies: vec![(Op::Fill, outcomes[0]), (Op::Get, outcomes[1])],
            ..Record::parse(&line).unwrap()
        };
        assert_eq!(Record::parse(&probed), Ok(expected), "{replies:?}");
        assert_eq!((probe.looks.get(), probe.connects.get()), (1, 1));
    }
}

#[test]
fn probe_states_which_silence_it_saw_and_leaves_the_record_behind_any_other_failure() {
    let limit = || Err("the owner did not answer inside the limit".to_owned());
    let ended = || Err("the channel ended".to_owned());
    type Replies = Vec<Result<Replied, String>>;
    type Row<'r> = (&'r str, &'r [bool], Option<Replies>, &'r [Outcome], Silent);
    let rows: [Row<'_>; 5] = [
        ("nobody listens", &[false, false], None, &[], Silent::Ended),
        (
            "a listening owner that answers nothing",
            &[true, true],
            Some(vec![limit()]),
            &[],
            Silent::Unanswered,
        ),
        (
            "an owner that ends behind its first reply",
            &[true, false],
            Some(vec![Ok(Replied::Error), ended()]),
            &[Outcome::Error],
            Silent::Ended,
        ),
        (
            "an owner that stops answering behind its first reply",
            &[true, true],
            Some(vec![Ok(Replied::Refused), limit()]),
            &[Outcome::Refused],
            Silent::Unanswered,
        ),
        (
            "a channel that breaks under a listening owner",
            &[true, true],
            Some(vec![Err("the channel: BrokenPipe".to_owned())]),
            &[],
            Silent::Unanswered,
        ),
    ];
    for (what, listens, replies, outcomes, silent) in rows {
        let (former, line) = marked_whole();
        let asks = replies.is_some();
        let mut owner = Owner::answering(replies.unwrap_or_default());
        let probe = Probe::over(&former, listens);
        let (exit, _) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
        let expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            replies: outcomes
                .iter()
                .map(|outcome| (Op::Fill, *outcome))
                .collect(),
            silent: Some(silent),
            ..Record::parse(&line).unwrap()
        };
        let probed = former.record().unwrap();
        assert_eq!((exit, Record::parse(&probed)), (0, Ok(expected)), "{what}");
        assert_eq!(probe.connects.get(), u32::from(asks), "{what}");
    }

    let (former, line) = marked_whole();
    let probe = Probe::over(&former, &[true, true]);
    let unconnected = Err("the reply is of session 5".to_owned());
    let (exit, out) = probe.run(&TAKEN.to_string(), unconnected);
    assert_eq!((exit, out.as_str()), (1, ""), "an owner of another session");
    assert_eq!(
        former.record(),
        Some(line.clone()),
        "the record as mark left it"
    );
    let mut owner = Owner::answering([Err("the reply's outcome \"odd\"".to_owned())]);
    let probe = Probe::over(&former, &[true, true]);
    let (exit, out) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "a reply outside the channel's form"
    );
    assert_eq!(former.record(), Some(line));
}

#[test]
fn probe_refuses_a_session_at_or_below_the_former_s_a_missing_or_probed_record_and_a_fill_under_way()
 {
    let (former, line) = marked_whole();
    let refused = |session: &str, what: &str| {
        let mut owner = Owner::answering([]);
        let probe = Probe::over(&former, &[true]);
        let (exit, out) = probe.run(session, Ok(&mut owner));
        assert_eq!((exit, out.as_str()), (2, ""), "{what}");
        assert_eq!(
            (probe.looks.get(), owner.asked.len()),
            (0, 0),
            "{what}: no ask"
        );
        assert_eq!(former.record(), Some(line.clone()), "{what}");
    };
    refused(&OPENED.to_string(), "the former's own session");
    refused(
        &((1_u64 << 32) + 2).to_string(),
        "a session below the former's",
    );
    refused(
        &((2_u64 << 32) + 3).to_string(),
        "a session no tenure activated",
    );
    refused("", "no session");
    refused("0x20", "a session that is no decimal number");
    let filling = Book::open(former.dir(), &former.exercise.header()).unwrap();
    refused(&TAKEN.to_string(), "a fill that holds the ledger");
    drop(filling);
    INSTANCE.set(Some(B.to_owned()));
    refused(
        &TAKEN.to_string(),
        "a record of another former cell than this host",
    );
    INSTANCE.set(Some(A.to_owned()));

    let mut owner = Owner::answering([Ok(Replied::Refused), Ok(Replied::Miss)]);
    let probe = Probe::over(&former, &[true]);
    assert_eq!(probe.run(&TAKEN.to_string(), Ok(&mut owner)).0, 0);
    let probed = former.record().unwrap();
    let mut again = Owner::answering([]);
    let probe = Probe::over(&former, &[true]);
    let (exit, _) = probe.run(&TAKEN.to_string(), Ok(&mut again));
    assert_eq!((exit, again.asked.len()), (2, 0), "a second probe");
    assert_eq!(former.record(), Some(probed));
    drop(former);

    let unmarked = Former::new();
    unmarked.filled(unmarked.acts.acts().len());
    let mut owner = Owner::answering([]);
    let probe = Probe::over(&unmarked, &[true]);
    let (exit, _) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
    assert_eq!((exit, owner.asked.len()), (2, 0), "no record of mark");
    assert_eq!(unmarked.record(), None);
}

const ASKED_AT: &str = "2026-12-24T10:00:00Z";

/// `alone` is a former owner of the fixture composition whose state directory holds the soak store its own draw
/// makes over a mappings record of `kind`, with the tenancy that keeps that store. Under `DeviceKind::Hdd` the
/// shard record is of `Attached` reach.
fn alone(kind: crate::bind::DeviceKind) -> (Former, crate::soak::Tenancy) {
    let mut former = Former::new();
    let (base, dir) = (&former.exercise.base, former.setup.state.as_path());
    let opened = OpenRecord {
        open: Opened::Cold,
        reason_code: "Open".to_owned(),
        reason: None,
        generation: Some(OPENED >> 32),
        session: Some(OPENED),
        owner_file: false,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    };
    let open = open_record(base, 1, &opened);
    state::publish(dir, &record_name("open", 1), open.as_bytes()).unwrap();
    std::fs::remove_file(dir.join(record_name("gated", 1))).unwrap();
    let mut mappings = crate::bind::mappings_tests::sample(None);
    mappings.nvme.as_mut().unwrap().kind = kind;
    mappings.write(&dir.join("mappings")).unwrap();
    let own = crate::storage::gate_fixture::own();
    let _labelled = crate::storage::device::assume_label(kind);
    let tenancy = crate::soak::tenancy(&mut former.setup.lock, own);
    (former, tenancy)
}

fn refusal_words(more: &[(&str, &str)]) -> HashMap<String, OsString> {
    let given = [(SUCCESSOR, B), (ASKED, ASKED_AT), (CODE, "VolumeInUse")];
    (given.iter().chain(more))
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), OsString::from(value)))
        .collect()
}

fn refuse(
    former: &Former,
    words: &HashMap<String, OsString>,
    listens: &[bool],
    owner: &mut Owner,
) -> (i32, String) {
    let looks = Cell::new(0);
    let listening = |_: &Path| {
        let look = looks.get();
        looks.set(look + 1);
        Ok(listens[look])
    };
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(owner);
    let var = |name: &str| words.get(name).cloned();
    let mut out = Vec::new();
    let seams = (&listening as Listening<'_>, connect);
    let exit = refusing(&var, &former.exercise, own_euid(), seams, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

type Stood = (String, Vec<u8>, [i64; 4]);

/// `stored` reads the store directory of `former` and each of its files: the name, the bytes, and the
/// modification and status-change times.
fn stored(former: &Former) -> Vec<Stood> {
    use std::os::unix::fs::MetadataExt;
    let dir = former.dir().join(crate::soak::STORE_DIR);
    let times = |meta: &std::fs::Metadata| {
        [
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec(),
        ]
    };
    let own = std::fs::metadata(&dir).unwrap();
    let mut stood = vec![(".".to_owned(), Vec::new(), times(&own))];
    for entry in std::fs::read_dir(&dir).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let bytes = std::fs::read(entry.path()).unwrap();
        stood.push((name, bytes, times(&entry.metadata().unwrap())));
    }
    stood.sort();
    stood
}

fn copies(former: &Former) -> Vec<String> {
    let named = |entry: std::io::Result<std::fs::DirEntry>| {
        let name = entry.unwrap().file_name().into_string().unwrap();
        name.starts_with(COPY).then_some(name)
    };
    let entries = std::fs::read_dir(former.dir()).unwrap();
    entries.filter_map(named).collect()
}

/// The key `refused` asks for is the first whose last ledger line is a fill, at that line's version.
fn asked_key(former: &Former) -> (u64, u64) {
    let key = (0..KEYS)
        .find(|key| former.acts.fate(*key) != Fate::Invalidated)
        .unwrap();
    let version = match former.acts.fate(key) {
        Fate::Twice => 2,
        _ => 1,
    };
    (key, version)
}

fn held(former: &Former, (key, version): (u64, u64)) -> Replied {
    Replied::Hit {
        version: 0,
        bytes: former.acts.content(key, version),
        at_us: None,
        judged_error: false,
    }
}

fn ledger_lines(former: &Former) -> Vec<(Op, u64, u64, u64)> {
    let text = std::fs::read_to_string(former.dir().join(LEDGER)).unwrap();
    let ledger = Ledger::parse(&text, Some(&former.exercise.header())).unwrap();
    let lines = ledger.lines.iter();
    lines
        .map(|line| (line.op, line.key, line.version, line.session))
        .collect()
}

#[test]
fn refused_records_both_refusals_and_the_owner_s_acknowledged_fill_and_hit_over_a_store_it_leaves_as_it_stood()
 {
    let (former, _tenancy) = alone(crate::bind::DeviceKind::Hdd);
    let acts = former.acts.acts();
    former.filled(acts.len());
    let (key, version) = asked_key(&former);
    let (before, lines) = (stored(&former), ledger_lines(&former));
    assert!(before.len() >= 3, "the store's records: {before:?}");
    let mut owner = Owner::answering([Ok(Replied::Acked), Ok(held(&former, (key, version)))]);
    let (exit, out) = refuse(&former, &refusal_words(&[]), &[true], &mut owner);
    let line = former.record().expect("the boundary record");
    assert_eq!((exit, out), (0, format!("\nBOUNDARY {line}")));
    let last = (acts.len() as u64 - 1, acts.last().unwrap().key);
    let expected = Record {
        excluded: Excluded::Refused {
            asked: ASKED_AT.to_owned(),
        },
        replies: vec![(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Hit)],
        ..marked(&former, Some(last), invalidated(&former))
    };
    assert_eq!(Record::parse(&line), Ok(expected));
    for member in [
        r#""excluded_by":"refused""#,
        r#""store":"one-host""#,
        r#""refusals":{"product":"SingleReach","provider":{"at":"2026-12-24T10:00:00Z","code":"VolumeInUse"}}"#,
        r#""successor":{"cell":"i-0fedcba9876543210","session":null}"#,
    ] {
        assert!(line.contains(member), "{member}: {line}");
    }
    let class = former.acts.class(key);
    let (fill, get) = (Op::Fill, Op::Get);
    let asked = [(fill, version), (get, 0)].map(|(op, version)| Request {
        op,
        key,
        version,
        class,
    });
    assert_eq!(owner.asked, asked, "one fill and one get of the key");
    let mut filled = lines;
    filled.push((Op::Fill, key, version, OPENED));
    assert_eq!(ledger_lines(&former), filled, "the ledger holds the fill");
    assert_eq!(stored(&former), before, "the owner's store as it stood");
    assert_eq!(copies(&former), Vec::<String>::new(), "the copy is gone");

    let mut again = Owner::answering([]);
    let (exit, out) = refuse(&former, &refusal_words(&[]), &[true], &mut again);
    assert_eq!((exit, out.as_str()), (2, ""), "a second run");
    assert_eq!((again.asked.len(), former.record()), (0, Some(line)));
    assert_eq!(ledger_lines(&former), filled);
    assert_eq!(stored(&former), before);
}

#[test]
fn refused_takes_the_provider_s_code_volume_in_use_alone_and_refuses_each_word_outside_its_form() {
    let (former, _tenancy) = alone(crate::bind::DeviceKind::Hdd);
    former.filled(former.acts.acts().len());
    let before = (stored(&former), ledger_lines(&former));
    let refused = |words: &HashMap<String, OsString>, what: &str| {
        let mut owner = Owner::answering([]);
        let (exit, out) = refuse(&former, words, &[true], &mut owner);
        assert_eq!((exit, out.as_str()), (2, ""), "{what}");
        assert_eq!((owner.asked.len(), former.record()), (0, None), "{what}");
        assert_eq!((stored(&former), ledger_lines(&former)), before, "{what}");
        assert_eq!(copies(&former), Vec::<String>::new(), "{what}");
    };
    for (name, value, what) in [
        (
            CODE,
            "InvalidVolume.NotFound",
            "another code of the provider",
        ),
        (CODE, "IncorrectState", "a code of another refusal"),
        (CODE, "volumeinuse", "the code in another case"),
        (CODE, "", "an empty code"),
        (SUCCESSOR, A, "this host as the successor"),
        (SUCCESSOR, "host-b", "a successor that is no instance ID"),
        (ASKED, "2026-12-24 10:00:00", "an instant in another form"),
    ] {
        refused(&refusal_words(&[(name, value)]), what);
    }
    for name in [SUCCESSOR, ASKED, CODE] {
        let mut without = refusal_words(&[]);
        without.remove(&format!("KESTRIKE_CELL_{name}"));
        refused(&without, name);
    }
    let filling = Book::open(former.dir(), &former.exercise.header()).unwrap();
    refused(&refusal_words(&[]), "a fill that holds the ledger");
    drop(filling);
    let locked = lifecycle(former.dir()).unwrap();
    refused(
        &refusal_words(&[]),
        "a command that holds the lifecycle lock",
    );
    drop(locked);

    let (unfilled, _tenancy) = alone(crate::bind::DeviceKind::Hdd);
    let mut owner = Owner::answering([]);
    let (exit, _) = refuse(&unfilled, &refusal_words(&[]), &[true], &mut owner);
    assert_eq!((exit, owner.asked.len()), (2, 0), "no fill to ask for");
    assert_eq!((unfilled.record(), copies(&unfilled).len()), (None, 0));
}

#[test]
fn refused_fails_and_records_nothing_where_the_product_takes_the_standby_or_refuses_it_for_another_cause()
 {
    let (attached, _tenancy) = alone(crate::bind::DeviceKind::Hdd);
    assert_eq!(standby_refused(attached.dir(), B), Ok(()));
    assert_eq!(copies(&attached), Vec::<String>::new());

    let (shared, _tenancy) = alone(crate::bind::DeviceKind::Ebs);
    shared.filled(shared.acts.acts().len());
    let before = (stored(&shared), ledger_lines(&shared));
    let cause = format!("the product refused the standby of {B} for another cause: Conflict");
    assert_eq!(standby_refused(shared.dir(), B), Err(cause));
    let mut owner = Owner::answering([]);
    let (exit, out) = refuse(&shared, &refusal_words(&[]), &[true], &mut owner);
    assert_eq!((exit, out.as_str()), (1, ""), "a store of shared reach");
    assert_eq!((owner.asked.len(), shared.record()), (0, None));
    assert_eq!((stored(&shared), ledger_lines(&shared)), before);
    assert_eq!(copies(&shared), Vec::<String>::new());

    let taken = shared.dir().join(format!("{COPY}.{}", std::process::id()));
    std::fs::create_dir(&taken).unwrap();
    std::fs::write(taken.join("kept"), b"another writer's").unwrap();
    assert_eq!(
        standby_refused(shared.dir(), B),
        Err("the copy of the store: AlreadyExists".to_owned())
    );
    assert_eq!(
        std::fs::read(taken.join("kept")).unwrap(),
        b"another writer's"
    );
    std::fs::remove_dir_all(&taken).unwrap();

    let unstored = Former::new();
    assert_eq!(
        standby_refused(unstored.dir(), B),
        Err("the copy of the store: NotFound".to_owned())
    );
    assert_eq!(copies(&unstored), Vec::<String>::new());
}

#[test]
fn the_product_takes_the_standby_over_the_store_of_a_tenure_of_shared_reach_and_the_case_names_it()
{
    use super::owner_tests::{Doubled, Run, rig, shape, tenured_by};
    use crate::storage::owner_fixture::TestPlatform;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let tenured = tenured_by(&mut rig, &mut doubled, &setup, Run::of(1));
    assert_eq!(tenured.open, Opened::Cold, "{}", tenured.code);
    let taken =
        format!("the product took the standby of {B}: the store's shard record is of shared reach");
    assert_eq!(standby_refused(&setup.state, B), Err(taken));
}

struct Answered {
    what: &'static str,
    replies: Vec<Result<Replied, String>>,
    listens: &'static [bool],
    outcomes: Vec<(Op, Outcome)>,
    silent: Option<Silent>,
    filled: bool,
}

#[test]
fn refused_records_each_reply_of_the_owner_and_which_silence_it_saw() {
    let (pattern, _tenancy) = alone(crate::bind::DeviceKind::Hdd);
    let (key, version) = asked_key(&pattern);
    let mut flipped = pattern.acts.content(key, version);
    flipped[0] ^= 1;
    let other = Replied::Hit {
        version: 0,
        bytes: flipped,
        at_us: None,
        judged_error: false,
    };
    let limit = Err("the owner did not answer inside the limit".to_owned());
    let rows = [
        Answered {
            what: "a fill answered with an error",
            replies: vec![Ok(Replied::Error), Ok(Replied::Miss)],
            listens: &[true],
            outcomes: vec![(Op::Fill, Outcome::Error), (Op::Get, Outcome::Miss)],
            silent: None,
            filled: false,
        },
        Answered {
            what: "a get answered with a miss",
            replies: vec![Ok(Replied::Acked), Ok(Replied::Miss)],
            listens: &[true],
            outcomes: vec![(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Miss)],
            silent: None,
            filled: true,
        },
        Answered {
            what: "a hit of other bytes than the fill's",
            replies: vec![Ok(Replied::Acked), Ok(other)],
            listens: &[true],
            outcomes: vec![(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Mismatched)],
            silent: None,
            filled: true,
        },
        Answered {
            what: "nobody listens",
            replies: vec![],
            listens: &[false, false],
            outcomes: vec![],
            silent: Some(Silent::Ended),
            filled: false,
        },
        Answered {
            what: "an owner that stops answering behind its acknowledgment",
            replies: vec![Ok(Replied::Acked), limit],
            listens: &[true, true],
            outcomes: vec![(Op::Fill, Outcome::Acked)],
            silent: Some(Silent::Unanswered),
            filled: true,
        },
    ];
    drop(pattern);
    for row in rows {
        let what = row.what;
        let (former, _tenancy) = alone(crate::bind::DeviceKind::Hdd);
        former.filled(former.acts.acts().len());
        let mut lines = ledger_lines(&former);
        let mut owner = Owner::answering(row.replies);
        let (exit, _) = refuse(&former, &refusal_words(&[]), row.listens, &mut owner);
        let record = Record::parse(&former.record().expect(what)).unwrap();
        assert_eq!(exit, 0, "{what}");
        assert_eq!(
            (record.replies, record.silent),
            (row.outcomes, row.silent),
            "{what}"
        );
        if row.filled {
            lines.push((Op::Fill, key, version, OPENED));
        }
        assert_eq!(ledger_lines(&former), lines, "{what}");
    }

    let (former, _tenancy) = alone(crate::bind::DeviceKind::Hdd);
    former.filled(former.acts.acts().len());
    let lines = ledger_lines(&former);
    let mut owner = Owner {
        session: TAKEN,
        ..Owner::answering([Ok(Replied::Acked)])
    };
    let (exit, out) = refuse(&former, &refusal_words(&[]), &[true], &mut owner);
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "an acknowledgment of another session"
    );
    let lodged = Record::parse(&former.record().unwrap()).unwrap();
    assert_eq!((lodged.replies, lodged.silent), (vec![], None));
    assert_eq!(
        ledger_lines(&former),
        lines,
        "no line of that acknowledgment"
    );
}
