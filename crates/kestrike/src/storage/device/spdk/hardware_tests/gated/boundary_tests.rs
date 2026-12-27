use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::json;

use super::super::cell::boundary::{INSTANCE, Record, Silent};
use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::commands::{self, lifecycle, own_euid, readied};
use super::super::cell::exercise::{
    Exercise, composing, open_record, record_name, start_record, tenure_record,
};
use super::super::cell::ledger::{Book, LEDGER};
use super::super::cell::ops::{Op, Outcome, Request};
use super::super::cell::owner::{OpenRecord, Opened};
use super::super::cell::pattern::{Fate, Pattern};
use super::super::cell::rules::{Arm, Composition, Event, OPENED_WARM, Opening};
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::boundary::{
    ASKED, DETACHED, FORMER, LISTED, Listening, SESSION, SUCCESSOR, dated, marking, probing,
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
const MARKED: u64 = WRITTEN + 635;

struct Former {
    setup: Setup,
    exercise: Exercise,
    acts: Pattern,
}

impl Former {
    fn new() -> Self {
        Self::seeded(SEED)
    }

    fn seeded(seed: u64) -> Self {
        INSTANCE.set(Some(A.to_owned()));
        let setup = owner_setup();
        let exercise = Exercise {
            base: based(&setup.state),
            workload: Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE),
            seed,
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
            "seed": seed,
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
        self.mark_heard(words, true)
    }

    fn mark_heard(&self, words: &HashMap<String, OsString>, listened: bool) -> (i32, String) {
        let mut out = Vec::new();
        let var = |name: &str| words.get(name).cloned();
        let now = UNIX_EPOCH + Duration::from_secs(MARKED);
        let listening = |_: &Path| Ok(listened);
        let seen = (now, &listening as Listening<'_>);
        let exit = marking(&var, &self.exercise, own_euid(), seen, &mut out);
        (exit, String::from_utf8(out).unwrap())
    }
}

fn words(more: &[(&str, &str)]) -> HashMap<String, OsString> {
    let given = [
        (FORMER, A),
        (SUCCESSOR, B),
        (ASKED, "2026-12-24T09:59:58Z"),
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
        asked: "2026-12-24T09:59:58Z".to_owned(),
        detached: "2026-12-24T10:00:00Z".to_owned(),
        at: [
            "2026-12-24T10:05:00Z".to_owned(),
            "2026-12-24T10:10:00Z".to_owned(),
        ],
        marked: "2026-12-24T10:10:05Z".to_owned(),
        listened: true,
        ledger: None,
        replies: Vec::new(),
        silent: None,
        former_end: None,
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
        (SUCCESSOR, A, "this host as the former and the successor"),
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
        (
            ASKED,
            "2026-12-24T10:00:01Z",
            "an ask behind the detach's return",
        ),
        (ASKED, "2026-12-24 09:59:58", "an ask in another form"),
    ] {
        refused(&words(&[(name, value)]), what);
    }
    for name in [FORMER, SUCCESSOR, ASKED, DETACHED, LISTED[0], LISTED[1]] {
        let mut without = words(&[]);
        without.remove(&format!("KESTRIKE_CELL_{name}"));
        refused(&without, name);
    }
    let (exit, _) = former.mark(&words(&[(ASKED, "2026-12-24T10:00:00Z")]));
    assert_eq!(
        exit, 0,
        "the same directory with the words whole, the ask at the instant of its return"
    );
    let line = former.record().expect("the boundary record");
    let asked = Record::parse(&line).map(|record| record.asked);
    assert_eq!(asked.as_deref(), Ok("2026-12-24T10:00:00Z"));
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
    /// `Owner` snapshots the boundary record for start 1 in this directory before each ask.
    watched: Option<PathBuf>,
    stood: Vec<Option<String>>,
    /// `Owner` creates a file at the boundary record's staging path before the ask with this index.
    blocked: Option<usize>,
}

impl Owner {
    fn answering(replies: impl IntoIterator<Item = Result<Replied, String>>) -> Self {
        Self {
            asked: Vec::new(),
            replies: replies.into_iter().collect(),
            watched: None,
            stood: Vec::new(),
            blocked: None,
        }
    }

    fn watching(mut self, former: &Former, blocked: Option<usize>) -> Self {
        self.watched = Some(former.dir().to_owned());
        self.blocked = blocked;
        self
    }
}

fn staging(dir: &Path) -> PathBuf {
    dir.join(format!("{}.tmp", record_name("boundary", 1)))
}

impl Call for &mut Owner {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if let Some(dir) = &self.watched {
            let stands = state::read(dir, &record_name("boundary", 1)).unwrap();
            self.stood.push(stands);
            if self.blocked == Some(self.asked.len()) {
                std::fs::write(staging(dir), b"").unwrap();
            }
        }
        self.asked.push(request);
        let replied = self.replies.pop_front().expect("a reply for each ask")?;
        Ok(Reply {
            session: OPENED,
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
    fails: Cell<Option<usize>>,
    connects: Cell<u32>,
}

impl<'p> Probe<'p> {
    fn over(former: &'p Former, listens: &'p [bool]) -> Self {
        Self {
            former,
            listens,
            looks: Cell::new(0),
            fails: Cell::new(None),
            connects: Cell::new(0),
        }
    }

    fn run(&self, session: &str, connected: Result<&mut Owner, String>) -> (i32, String) {
        let name = format!("KESTRIKE_CELL_{SESSION}");
        let var = |asked: &str| (asked == name).then(|| OsString::from(session));
        let listening = |_: &Path| {
            let look = self.looks.get();
            self.looks.set(look + 1);
            match self.fails.get() == Some(look) {
                true => Err("the owner's socket: PermissionDenied".to_owned()),
                false => Ok(self.listens[look]),
            }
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

fn closed(former: &Former) -> (u64, String) {
    let bytes = std::fs::read(former.dir().join(LEDGER)).unwrap();
    (bytes.len() as u64, sha256_of(&bytes))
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
            ledger: Some(closed(&former)),
            replies: vec![(Op::Fill, outcomes[0]), (Op::Get, outcomes[1])],
            ..Record::parse(&line).unwrap()
        };
        assert_eq!(Record::parse(&probed), Ok(expected), "{replies:?}");
        assert_eq!((probe.looks.get(), probe.connects.get()), (1, 1));
    }
}

#[test]
fn probe_over_a_cut_fill_asks_for_a_key_whose_last_line_is_a_fill() {
    let former = (1..64)
        .map(Former::seeded)
        .find(|former| former.acts.fate(0) == Fate::Twice)
        .expect("a seed whose first key is filled twice");
    let fills = KEYS as usize;
    let gone = former.acts.acts()[fills];
    assert_eq!(
        (gone.op, gone.key),
        (Op::Invalidate, 0),
        "the fill is cut behind the invalidation of its first key, ahead of that key's second fill"
    );
    former.filled(fills + 1);
    assert_eq!(former.mark(&words(&[])).0, 0);
    let mut owner = Owner::answering([Replied::Error, Replied::Error].map(Ok));
    let probe = Probe::over(&former, &[true]);
    let (exit, _) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
    assert_eq!(exit, 0);
    let class = former.acts.class(1);
    let asked = [(Op::Fill, 1), (Op::Get, 0)].map(|(op, version)| Request {
        op,
        key: 1,
        version,
        class,
    });
    assert_eq!(
        owner.asked, asked,
        "the second key, at its one fill's version: the first was invalidated ahead of the cut"
    );
}

#[test]
fn probe_states_which_silence_it_saw_and_leaves_the_record_behind_any_other_failure() {
    let limit = || Err("the owner did not answer inside the limit".to_owned());
    let ended = || Err("the channel ended".to_owned());
    type Replies = Vec<Result<Replied, String>>;
    type Row<'r> = (&'r str, &'r [bool], Option<Replies>, &'r [Outcome], Silent);
    let rows: [Row<'_>; 6] = [
        (
            "an acknowledged fill behind which the get's reply is outside the channel's form",
            &[true, true],
            Some(vec![
                Ok(Replied::Acked),
                Err("the reply's outcome \"odd\"".to_owned()),
            ]),
            &[Outcome::Acked],
            Silent::Unanswered,
        ),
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
            ledger: Some(closed(&former)),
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
    let stands = former.record().unwrap();
    assert_eq!(
        Record::parse(&stands),
        Ok(pending(&former, &line, &[])),
        "the fill was sent, so the record stands as probe published it ahead of the fill"
    );
    unasked(
        &former,
        &stands,
        "a second probe behind a fill whose reply did not read",
    );

    let (former, line) = marked_whole();
    let mut owner = Owner::answering([]);
    let probe = Probe::over(&former, &[false, false]);
    probe.fails.set(Some(1));
    let (exit, out) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
    assert_eq!(
        (exit, out.as_str(), probe.connects.get()),
        (1, "", 0),
        "nobody listens, and the second look fails"
    );
    assert_eq!(
        former.record(),
        Some(line),
        "nothing was asked, so the record stands as mark left it"
    );
}

fn pending(former: &Former, marked: &str, replies: &[(Op, Outcome)]) -> Record {
    Record {
        successor: (B.to_owned(), Some(TAKEN)),
        ledger: Some(closed(former)),
        replies: replies.to_vec(),
        silent: Some(Silent::Unanswered),
        ..Record::parse(marked).unwrap()
    }
}

fn unasked(former: &Former, stands: &str, what: &str) {
    let mut later = Owner::answering([Ok(Replied::Refused), Ok(Replied::Miss)]);
    let again = Probe::over(former, &[true]);
    let (exit, out) = again.run(&TAKEN.to_string(), Ok(&mut later));
    assert_eq!((exit, out.as_str()), (2, ""), "{what}");
    assert_eq!(
        (again.looks.get(), later.asked.len()),
        (0, 0),
        "{what}: no ask"
    );
    assert_eq!(former.record().as_deref(), Some(stands), "{what}");
}

#[test]
fn a_look_that_fails_behind_an_ask_leaves_each_reply_in_the_record_and_admits_no_second_probe() {
    let limit = || Err("the owner did not answer inside the limit".to_owned());
    type Row<'r> = (&'r str, Vec<Result<Replied, String>>, &'r [(Op, Outcome)]);
    let rows: [Row<'_>; 2] = [
        (
            "an acknowledged fill and a get with no reply",
            vec![Ok(Replied::Acked), limit()],
            &[(Op::Fill, Outcome::Acked)],
        ),
        ("a fill with no reply", vec![limit()], &[]),
    ];
    for (what, replies, stand) in rows {
        let (former, line) = marked_whole();
        let mut owner = Owner::answering(replies);
        let probe = Probe::over(&former, &[true, true]);
        probe.fails.set(Some(1));
        let (exit, out) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
        assert_eq!((exit, out.as_str()), (1, ""), "{what}");
        let stands = former.record().unwrap();
        assert_eq!(
            Record::parse(&stands),
            Ok(pending(&former, &line, stand)),
            "{what}"
        );
        unasked(&former, &stands, what);
    }
}

#[test]
fn probe_publishes_the_record_ahead_of_its_first_ask_so_an_end_behind_an_ask_admits_no_second_probe()
 {
    let (former, line) = marked_whole();
    let replies = [Ok(Replied::Acked), Ok(hit(1))];
    let mut owner = Owner::answering(replies).watching(&former, Some(1));
    let probe = Probe::over(&former, &[true]);
    let (exit, out) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
    assert_eq!(
        (exit, out.as_str(), owner.asked.len()),
        (1, "", 2),
        "the last publication fails behind both replies"
    );
    let asked = pending(&former, &line, &[]);
    let at_the_fill = owner.stood[0].as_deref().map(Record::parse);
    assert_eq!(
        at_the_fill,
        Some(Ok(asked.clone())),
        "the record as it stands when the fill arrives"
    );
    let stands = former.record().unwrap();
    assert_eq!(Record::parse(&stands), Ok(asked));
    std::fs::remove_file(staging(former.dir())).unwrap();
    unasked(
        &former,
        &stands,
        "a second probe behind a publication that failed",
    );
    drop(former);

    let (former, line) = marked_whole();
    std::fs::write(staging(former.dir()), b"").unwrap();
    let mut owner = Owner::answering([]);
    let probe = Probe::over(&former, &[true]);
    let (exit, out) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
    assert_eq!(
        (exit, out.as_str(), probe.connects.get(), owner.asked.len()),
        (1, "", 1, 0),
        "the publication ahead of the asks fails: no ask"
    );
    assert_eq!(former.record(), Some(line), "the record as mark left it");
    std::fs::remove_file(staging(former.dir())).unwrap();
    let mut owner = Owner::answering([Ok(Replied::Refused), Ok(Replied::Miss)]);
    let probe = Probe::over(&former, &[true]);
    assert_eq!(
        probe.run(&TAKEN.to_string(), Ok(&mut owner)).0,
        0,
        "nothing was asked, so a further probe is admitted"
    );
}

#[test]
fn probe_records_a_reply_that_its_operation_does_not_produce_under_the_reply_s_own_word() {
    let served = |bytes: Vec<u8>, judged_error| Replied::Hit {
        version: 1,
        bytes,
        at_us: None,
        judged_error,
    };
    for (replies, outcomes) in [
        (
            [Replied::Refused, Replied::Acked],
            [Outcome::Refused, Outcome::Acked],
        ),
        ([hit(1), Replied::Miss], [Outcome::Hit, Outcome::Miss]),
        (
            [served(Vec::new(), false), Replied::Miss],
            [Outcome::Hit, Outcome::Miss],
        ),
        (
            [served(vec![7], true), Replied::Miss],
            [Outcome::Mismatched, Outcome::Miss],
        ),
        (
            [Replied::Mismatched, Replied::Miss],
            [Outcome::Mismatched, Outcome::Miss],
        ),
        (
            [Replied::Miss, Replied::Miss],
            [Outcome::Miss, Outcome::Miss],
        ),
    ] {
        let (former, line) = marked_whole();
        let mut owner = Owner::answering(replies.clone().map(Ok));
        let probe = Probe::over(&former, &[true]);
        let (exit, _) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
        let expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            ledger: Some(closed(&former)),
            replies: vec![(Op::Fill, outcomes[0]), (Op::Get, outcomes[1])],
            ..Record::parse(&line).unwrap()
        };
        let probed = former.record().unwrap();
        assert_eq!(
            (exit, Record::parse(&probed)),
            (0, Ok(expected)),
            "{replies:?}"
        );
    }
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

const LOST: &str = "Exit::Rerun(ControllerEvent): DeviceRequest";
const ENDED: u64 = WRITTEN + 33;

/// The end record of the former's start 1, written out by hand for the fixture's run and cycle.
fn end_line(former: &Former, cause: Option<&str>, status: u64) -> String {
    let base = &former.exercise.base;
    let cause = cause.map_or(String::new(), |cause| format!("\"cause\":\"{cause}\","));
    format!(
        "{{{cause}\"cycle\":{},\"form\":1,\"ordinal\":1,\"run\":\"{}\",\"status\":{status}}}\n",
        base.cycle, base.run
    )
}

fn lodged(former: &Former, line: &str) {
    let name = record_name("end", 1);
    state::publish(former.dir(), &name, line.as_bytes()).unwrap();
    let path = former.dir().join(name);
    let entry = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    let written = UNIX_EPOCH + Duration::from_secs(ENDED) + Duration::from_millis(700);
    entry.set_modified(written).unwrap();
}

fn unheard() -> (Former, String) {
    let former = Former::new();
    former.filled(former.acts.acts().len());
    assert_eq!(former.mark_heard(&words(&[]), false).0, 0);
    let line = former.record().unwrap();
    assert_eq!(
        Record::parse(&line).map(|record| record.listened),
        Ok(false)
    );
    (former, line)
}

#[test]
fn probe_states_the_end_of_a_former_that_nobody_heard_from_the_end_record_of_its_last_start() {
    let at = "2026-12-24T10:00:03Z".to_owned();
    assert_eq!(
        dated(UNIX_EPOCH + Duration::from_secs(ENDED)),
        Some(at.clone())
    );
    type Row<'r> = (
        &'r str,
        Option<(Option<&'r str>, u64)>,
        Option<Option<&'r str>>,
    );
    let rows: [Row<'_>; 5] = [
        (
            "an end on the loss of the device",
            Some((Some(LOST), 1)),
            Some(Some(LOST)),
        ),
        (
            "another cause",
            Some((Some("Exit::Deposed"), 1)),
            Some(Some("Exit::Deposed")),
        ),
        (
            "a failed end that states no cause",
            Some((None, 1)),
            Some(None),
        ),
        ("a clean stop", Some((None, 0)), Some(None)),
        ("a killed owner, which leaves no end record", None, None),
    ];
    for (what, end, stated) in rows {
        let (former, line) = unheard();
        if let Some((cause, status)) = end {
            lodged(&former, &end_line(&former, cause, status));
        }
        let mut owner = Owner::answering([]);
        let probe = Probe::over(&former, &[false, false]);
        let (exit, out) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
        let probed = former.record().unwrap();
        assert_eq!((exit, out), (0, format!("\nBOUNDARY {probed}")), "{what}");
        let expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            ledger: Some(closed(&former)),
            silent: Some(Silent::Ended),
            former_end: stated.map(|cause| (cause.map(str::to_owned), at.clone())),
            ..Record::parse(&line).unwrap()
        };
        assert_eq!(Record::parse(&probed), Ok(expected), "{what}");
        assert_eq!((probe.connects.get(), owner.asked.len()), (0, 0), "{what}");
    }
}

#[test]
fn probe_states_no_end_for_an_end_record_of_another_start_run_or_cycle_and_for_an_owner_it_heard() {
    fn other(from: &'static str, to: &'static str) -> impl Fn(String) -> String {
        move |line| line.replacen(from, to, 1)
    }
    type Change<'c> = &'c dyn Fn(String) -> String;
    let rows: [(&str, Change<'_>); 5] = [
        ("another start", &other("\"ordinal\":1", "\"ordinal\":2")),
        ("another run", &other("\"run\":\"", "\"run\":\"other-")),
        ("another cycle", &other("\"cycle\":", "\"cycle\":1")),
        ("another form", &other("\"form\":1", "\"form\":2")),
        ("no canonical line", &other("{\"cause\":", "{\"cause\": ")),
    ];
    for (what, change) in rows {
        let (former, line) = unheard();
        let own = end_line(&former, Some(LOST), 1);
        let planted = change(own.clone());
        assert_ne!(planted, own, "{what}");
        lodged(&former, &planted);
        let mut owner = Owner::answering([]);
        let probe = Probe::over(&former, &[false, false]);
        let (exit, _) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
        let expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            ledger: Some(closed(&former)),
            silent: Some(Silent::Ended),
            ..Record::parse(&line).unwrap()
        };
        let probed = former.record().unwrap();
        assert_eq!((exit, Record::parse(&probed)), (0, Ok(expected)), "{what}");
    }
    let ended = || Err("the channel ended".to_owned());
    type Heard<'h> = (&'h str, &'h [bool], Vec<Result<Replied, String>>, Silent);
    let heard: [Heard<'_>; 2] = [
        (
            "an owner that listened at the first look and was gone at the second",
            &[true, false],
            vec![ended()],
            Silent::Ended,
        ),
        (
            "an owner that listens at the second look",
            &[false, true],
            Vec::new(),
            Silent::Unanswered,
        ),
    ];
    for (what, listens, replies, silent) in heard {
        let (former, line) = unheard();
        lodged(&former, &end_line(&former, Some(LOST), 1));
        let mut owner = Owner::answering(replies);
        let probe = Probe::over(&former, listens);
        let (exit, _) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
        let expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            ledger: Some(closed(&former)),
            silent: Some(silent),
            ..Record::parse(&line).unwrap()
        };
        let probed = former.record().unwrap();
        assert_eq!((exit, Record::parse(&probed)), (0, Ok(expected)), "{what}");
    }
    let (former, line) = unheard();
    std::fs::create_dir(former.dir().join(record_name("end", 1))).unwrap();
    let mut owner = Owner::answering([]);
    let probe = Probe::over(&former, &[false, false]);
    let (exit, out) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
    assert_eq!(
        (exit, out.as_str()),
        (2, ""),
        "an end record's name whose entry is no regular file"
    );
    assert_eq!(former.record(), Some(line), "the record as mark left it");
    assert_eq!(probe.looks.get(), 0, "no look at the socket");
}
