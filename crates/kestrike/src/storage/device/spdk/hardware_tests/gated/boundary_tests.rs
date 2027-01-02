use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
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
    ASKED, ATTACH_ASKED, CODE, COPY, DETACHED, FORMER, LISTED, Listening, SESSION, SUCCESSOR,
    VOLUME, asked_standby, dated, marking, probing, refusing, standby_refused, stands,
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
            "form": 3,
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
            "queue": null,
            "ceiling_ns": 1_000_000,
            "recovery": null,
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
        excluded: Excluded::Listing {
            asked: "2026-12-24T09:59:58Z".to_owned(),
            detached: "2026-12-24T10:00:00Z".to_owned(),
            at: [
                "2026-12-24T10:05:00Z".to_owned(),
                "2026-12-24T10:10:00Z".to_owned(),
            ],
            marked: "2026-12-24T10:10:05Z".to_owned(),
            listened: true,
            ledger: None,
        },
        replies: Vec::new(),
        silent: None,
        former_end: None,
        former_end_refused: None,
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
fn mark_writes_no_record_whose_invalidations_pass_the_bound_its_readers_take() {
    let marked_over = |count: u64| {
        let former = Former::new();
        drop(Book::create(former.dir(), &former.exercise.header()).unwrap());
        let ledger = former.dir().join(LEDGER);
        let mut text = std::fs::read_to_string(&ledger).unwrap();
        let op = Op::Invalidate.word();
        for seq in 0..count {
            let version = u64::MAX;
            let line =
                json!({"seq": seq, "op": op, "key": 0, "version": version, "session": OPENED});
            text.push_str(&format!("{line}\n"));
        }
        std::fs::write(&ledger, text).unwrap();
        let (exit, out) = former.mark(&words(&[]));
        (exit, out, former.record())
    };
    let (exit, _, record) = marked_over(41_000);
    let whole = Record::parse(&record.expect("a record under the bound")).unwrap();
    assert_eq!((exit, whole.invalidated.len()), (0, 41_000));
    assert_eq!(marked_over(42_000), (1, String::new(), None));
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
    let held = super::super::io2::tenure_tests::lifecycle_once_free(former.dir()).unwrap();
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
    let asked = Record::parse(&line).map(|mut record| record.asked_mut().clone());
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
    session: u64,
    /// `Owner` snapshots the boundary record for start 1 in this directory before each ask.
    watched: Option<PathBuf>,
    stood: Vec<Option<String>>,
    /// Before the ask at index `blocked`, `Owner` writes `b"kept"` to the watched boundary record's staging path.
    blocked: Option<usize>,
}

impl Owner {
    fn answering(replies: impl IntoIterator<Item = Result<Replied, String>>) -> Self {
        Self {
            asked: Vec::new(),
            replies: replies.into_iter().collect(),
            session: OPENED,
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
                std::fs::write(staging(dir), b"kept").unwrap();
            }
        }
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

pub(crate) fn probed_an_owner_of_another_session(root: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let noted = |path: &Path, bytes: &[u8]| {
        let mut file = std::fs::File::create_new(path).unwrap();
        std::io::Write::write_all(&mut file, bytes).unwrap();
    };
    let (former, _) = marked_whole();
    noted(&root.join("state"), former.dir().as_os_str().as_bytes());
    let session = format!("KESTRIKE_CELL_{SESSION}");
    let var = |asked: &str| (asked == session).then(|| OsString::from(TAKEN.to_string()));
    let listening = |dir: &Path| {
        let taken = lifecycle(dir).map(drop).map_err(|error| error.kind());
        assert_eq!(taken, Err(std::io::ErrorKind::WouldBlock));
        noted(&root.join("held"), b"");
        Ok(true)
    };
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| {
        Err::<&mut Owner, _>("the reply is of session 5".to_owned())
    };
    let seams = (&listening as Listening<'_>, connect);
    let exit = probing(&var, &former.exercise, own_euid(), seams, &mut Vec::new());
    noted(&root.join("ended"), exit.to_string().as_bytes());
}

pub(crate) fn probed_over_an_empty_leftover(root: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let noted = |path: &Path, bytes: &[u8]| {
        let mut file = std::fs::File::create_new(path).unwrap();
        std::io::Write::write_all(&mut file, bytes).unwrap();
    };
    let (former, _) = marked_whole();
    let staging = format!("{}.tmp", record_name("boundary", 1));
    noted(&former.dir().join(staging), b"");
    noted(&root.join("state"), former.dir().as_os_str().as_bytes());
    let mut owner = Owner::answering([Replied::Acked, hit(1)].map(Ok));
    let session = format!("KESTRIKE_CELL_{SESSION}");
    let var = |asked: &str| (asked == session).then(|| OsString::from(TAKEN.to_string()));
    let listening = |dir: &Path| {
        let taken = lifecycle(dir).map(drop).map_err(|error| error.kind());
        assert_eq!(taken, Err(std::io::ErrorKind::WouldBlock));
        noted(&root.join("held"), b"");
        Ok(true)
    };
    let asked = &mut owner;
    let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(asked);
    let seams = (&listening as Listening<'_>, connect);
    let exit = probing(&var, &former.exercise, own_euid(), seams, &mut Vec::new());
    noted(&root.join("ended"), exit.to_string().as_bytes());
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
        let mut expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            replies: vec![(Op::Fill, outcomes[0]), (Op::Get, outcomes[1])],
            ..Record::parse(&line).unwrap()
        };
        *expected.ledger_mut() = Some(closed(&former));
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
        let mut expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            replies: outcomes
                .iter()
                .map(|outcome| (Op::Fill, *outcome))
                .collect(),
            silent: Some(silent),
            ..Record::parse(&line).unwrap()
        };
        *expected.ledger_mut() = Some(closed(&former));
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
    let mut pending = Record {
        successor: (B.to_owned(), Some(TAKEN)),
        replies: replies.to_vec(),
        silent: Some(Silent::Unanswered),
        ..Record::parse(marked).unwrap()
    };
    *pending.ledger_mut() = Some(closed(former));
    pending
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
    std::fs::write(staging(former.dir()), b"kept").unwrap();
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
            [Replied::Refused, served(Vec::new(), false)],
            [Outcome::Refused, Outcome::Hit],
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
        let mut expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            replies: vec![(Op::Fill, outcomes[0]), (Op::Get, outcomes[1])],
            ..Record::parse(&line).unwrap()
        };
        *expected.ledger_mut() = Some(closed(&former));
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
        Record::parse(&line).map(|mut record| *record.listened_mut()),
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
        let mut expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            silent: Some(Silent::Ended),
            former_end: stated.map(|cause| (cause.map(str::to_owned), at.clone())),
            ..Record::parse(&line).unwrap()
        };
        *expected.ledger_mut() = Some(closed(&former));
        assert_eq!(Record::parse(&probed), Ok(expected), "{what}");
        assert_eq!((probe.connects.get(), owner.asked.len()), (0, 0), "{what}");
    }
}

/// A look at the former's end record shows none only where the name is absent. A look that failed shows nothing.
#[test]
fn a_look_that_failed_at_a_name_shows_no_absent_entry() {
    use std::io::{Error, ErrorKind};
    let looked =
        |kind: ErrorKind| stands::<()>(Err(Error::from(kind))).map_err(|error| error.kind());
    assert_eq!(looked(ErrorKind::NotFound), Ok(false));
    for kind in [ErrorKind::PermissionDenied, ErrorKind::NotADirectory] {
        assert_eq!(looked(kind), Err(kind));
    }
    assert!(stands(Ok(())).unwrap());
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
        let mut expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            silent: Some(Silent::Ended),
            ..Record::parse(&line).unwrap()
        };
        *expected.ledger_mut() = Some(closed(&former));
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
        let mut expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            silent: Some(silent),
            ..Record::parse(&line).unwrap()
        };
        *expected.ledger_mut() = Some(closed(&former));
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

const ASKED_AT: &str = "2026-12-24T10:00:00Z";
const ATTACHED: &str = "vol-0123456789abcdef0";

/// Behind a detach `probe` states no end for an end record that names another launch than the start's open record: an
/// ordinal and a session can repeat in a restored directory, and the other launch's lost device would stand for a former
/// that fell silent. It states the end of the open record's own launch, and one that names no launch, as an owner of an
/// earlier build leaves it, also beside an open record that names one. A `probe` that read the cause and dropped the
/// launch would state each of them.
#[test]
fn probe_states_no_end_of_another_launch_than_the_start_s_open_record_names() {
    let at = dated(UNIX_EPOCH + Duration::from_secs(ENDED)).unwrap();
    let named = |id: &str| format!("\"form\":1,\"launch\":\"{}\",", id.repeat(32));
    let rows: [(&str, Option<&str>, Option<&str>, bool); 5] = [
        (
            "another launch than the open's",
            Some("a"),
            Some("b"),
            false,
        ),
        ("a launch beside an open of none", None, Some("b"), false),
        ("the open's own launch", Some("a"), Some("a"), true),
        ("no launch beside an open of one", Some("a"), None, true),
        ("no launch in either", None, None, true),
    ];
    for (what, opened, ended, stated) in rows {
        let (former, line) = unheard();
        if let Some(id) = opened {
            let open = former.dir().join(record_name("open", 1));
            let text = std::fs::read_to_string(&open).unwrap();
            let mut record: serde_json::Value = serde_json::from_str(&text).unwrap();
            record["launch"] = id.repeat(32).into();
            std::fs::write(open, format!("{record}\n")).unwrap();
        }
        let own = end_line(&former, Some(LOST), 1);
        let end = ended.map_or(own.clone(), |id| own.replacen("\"form\":1,", &named(id), 1));
        assert_eq!(end != own, ended.is_some(), "{what}");
        lodged(&former, &end);
        let mut owner = Owner::answering([]);
        let probe = Probe::over(&former, &[false, false]);
        let (exit, _) = probe.run(&TAKEN.to_string(), Ok(&mut owner));
        let mut expected = Record {
            successor: (B.to_owned(), Some(TAKEN)),
            silent: Some(Silent::Ended),
            former_end: stated.then(|| (Some(LOST.to_owned()), at.clone())),
            ..Record::parse(&line).unwrap()
        };
        *expected.ledger_mut() = Some(closed(&former));
        let probed = former.record().unwrap();
        assert_eq!((exit, Record::parse(&probed)), (0, Ok(expected)), "{what}");
        // The record of a listing states no refused reading of the end: its probe states none.
        let mut refused: serde_json::Value = serde_json::from_str(&probed).unwrap();
        refused["former_end_refused"] = "the end record was not read".into();
        let rule = "the boundary record's former_end_refused: it stands in a probed record of a preempt that states no former_end, and nowhere else";
        let read = Record::parse(&format!("{refused}\n"));
        assert_eq!(read, Err(rule.to_owned()), "{what}");
    }
}

/// `alone` is a former owner of the fixture composition under an open of `open`, whose state directory holds
/// the soak store its own draw makes over a mappings record of `kind`, with the tenancy that keeps that
/// store. Under `DeviceKind::Hdd` the shard record is of `Attached` reach.
fn alone(kind: crate::bind::DeviceKind, open: Opened) -> (Former, crate::soak::Tenancy) {
    let former = Former::new();
    let (base, dir) = (&former.exercise.base, former.setup.state.as_path());
    let opened = OpenRecord {
        open,
        reason_code: "Open".to_owned(),
        reason: None,
        generation: Some(OPENED >> 32),
        session: Some(OPENED),
        owner_file: open == Opened::Warm,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    };
    let line = open_record(base, 1, &opened);
    state::publish(dir, &record_name("open", 1), line.as_bytes()).unwrap();
    std::fs::remove_file(dir.join(record_name("gated", 1))).unwrap();
    stored_over(former, kind)
}

fn stored_over(
    mut former: Former,
    kind: crate::bind::DeviceKind,
) -> (Former, crate::soak::Tenancy) {
    mapped(&former, kind);
    let own = crate::storage::gate_fixture::own();
    let _labelled = crate::storage::device::assume_label(kind);
    let tenancy = crate::soak::tenancy(&mut former.setup.lock, own);
    (former, tenancy)
}

fn one_host() -> (Former, crate::soak::Tenancy) {
    alone(crate::bind::DeviceKind::Hdd, Opened::Cold)
}

/// `mapped` writes the state directory's mappings record with the sample volume under `kind`.
fn mapped(former: &Former, kind: crate::bind::DeviceKind) {
    let mut mappings = crate::bind::mappings_tests::sample(None);
    mappings.nvme.as_mut().unwrap().kind = kind;
    mappings.write(&former.dir().join("mappings")).unwrap();
}

/// `local` writes the state directory's mappings record with the sample volume as a rotating disk of the
/// instance's own, whose reach the product's identity table states as `Instance`.
fn local(former: &Former) {
    use crate::bind::DeviceKind::Hdd;
    let pci = (0x1d0f, 0xcd02);
    assert_eq!(
        crate::bind::identity_reach(Hdd, pci),
        crate::failover::records::Reach::Instance
    );
    let mut mappings = crate::bind::mappings_tests::sample(None);
    let nvme = mappings.nvme.as_mut().unwrap();
    (nvme.kind, nvme.pci) = (Hdd, pci);
    mappings.write(&former.dir().join("mappings")).unwrap();
}

fn refusal_words(more: &[(&str, &str)]) -> HashMap<String, OsString> {
    let given = [
        (SUCCESSOR, B),
        (ATTACH_ASKED, ASKED_AT),
        (CODE, "VolumeInUse"),
        (VOLUME, ATTACHED),
    ];
    (given.iter().chain(more))
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), OsString::from(value)))
        .collect()
}

fn refuse_through<C: Call>(
    former: &Former,
    words: &HashMap<String, OsString>,
    listens: &[bool],
    owner: C,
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

fn refuse(
    former: &Former,
    words: &HashMap<String, OsString>,
    listens: &[bool],
    owner: &mut Owner,
) -> (i32, String) {
    refuse_through(former, words, listens, owner)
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

/// The case asks for the first ledger row that is a fill and its key's last row: the lowest key the pattern
/// fills once, at version 1, or the lowest it fills twice, at version 2, where it fills none once.
fn asked_key(former: &Former) -> (u64, u64) {
    let lowest = |fate: Fate| (0..KEYS).find(|&key| former.acts.fate(key) == fate);
    let once = lowest(Fate::Once).map(|key| (key, 1));
    once.or(lowest(Fate::Twice).map(|key| (key, 2))).unwrap()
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

/// `refused_record` is the record the case leaves over the whole pattern, behind `replies`, with a laid
/// volume record.
fn refused_record(former: &Former, replies: &[(Op, Outcome)]) -> Record {
    use super::super::cell::boundary::Probe as Named;
    let acts = former.acts.acts();
    let last = (acts.len() as u64 - 1, acts.last().unwrap().key);
    let (key, version) = asked_key(former);
    let acked = replies.first() == Some(&(Op::Fill, Outcome::Acked));
    Record {
        invalidated: Vec::new(),
        excluded: Excluded::Refused {
            asked: ASKED_AT.to_owned(),
            volume: ATTACHED.to_owned(),
            laid: true,
            probe: Named {
                key,
                version,
                seq: acked.then_some(last.0 + 1),
            },
        },
        replies: replies.to_vec(),
        ..marked(former, Some(last), Vec::new())
    }
}

#[test]
fn refused_records_both_refusals_the_volume_and_the_probed_line_over_a_store_it_leaves_as_it_stood()
{
    let (former, _tenancy) = one_host();
    former.filled(former.acts.acts().len());
    let (key, version) = asked_key(&former);
    let (before, lines) = (stored(&former), ledger_lines(&former));
    assert!(before.len() >= 3, "the store's records: {before:?}");
    let hit = || Ok(held(&former, (key, version)));
    let mut owner = Owner::answering([hit(), Ok(Replied::Acked), hit()]);
    let (exit, out) = refuse(&former, &refusal_words(&[]), &[true], &mut owner);
    let line = former.record().expect("the boundary record");
    assert_eq!((exit, out), (0, format!("\nBOUNDARY {line}")));
    let served = [(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Hit)];
    assert_eq!(Record::parse(&line), Ok(refused_record(&former, &served)));
    let seq = lines.len();
    for member in [
        r#""excluded_by":"refused""#.to_owned(),
        r#""store":"one-host""#.to_owned(),
        r#""limits":["store-copied","provider-answer-stated","volume-record-laid"]"#.to_owned(),
        format!(r#""probe":{{"key":{key},"seq":{seq},"version":{version}}}"#),
        concat!(
            r#""refusals":{"product":"SingleReach","provider":{"at":"2026-12-24T10:00:00Z","#,
            r#""code":"VolumeInUse","volume":"vol-0123456789abcdef0"}}"#
        )
        .to_owned(),
        r#""successor":{"cell":"i-0fedcba9876543210","session":null}"#.to_owned(),
    ] {
        assert!(line.contains(&member), "{member}: {line}");
    }
    assert!(!line.contains("invalidated"), "{line}");
    let class = former.acts.class(key);
    let asked = [(Op::Get, 0), (Op::Fill, version), (Op::Get, 0)].map(|(op, version)| Request {
        op,
        key,
        version,
        class,
    });
    assert_eq!(owner.asked, asked, "a get, then one fill and one get");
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
fn refused_exits_2_over_a_gated_open_with_no_copy_and_no_request() {
    let (former, _tenancy) = stored_over(Former::new(), crate::bind::DeviceKind::Hdd);
    former.filled(former.acts.acts().len());
    let (key, version) = asked_key(&former);
    let (before, lines) = (stored(&former), ledger_lines(&former));
    let hit = || Ok(held(&former, (key, version)));
    let mut owner = Owner::answering([hit(), Ok(Replied::Acked), hit()]);
    let (exit, out) = refuse(&former, &refusal_words(&[]), &[true], &mut owner);
    assert_eq!((exit, out.as_str()), (2, ""));
    assert_eq!((owner.asked.len(), former.record()), (0, None));
    assert_eq!(copies(&former), Vec::<String>::new(), "no copy");
    assert_eq!(ledger_lines(&former), lines);
    assert_eq!(stored(&former), before);
}

#[test]
fn refused_takes_the_code_volume_in_use_and_the_attached_volume_alone_and_refuses_each_other_word()
{
    let (former, _tenancy) = one_host();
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
        (
            ATTACH_ASKED,
            "2026-12-24 10:00:00",
            "an instant in another form",
        ),
        (
            VOLUME,
            "vol-0fedcba9876543210",
            "another volume than the mappings record's",
        ),
        (VOLUME, "vol0123456789abcdef0", "the volume's serial"),
    ] {
        refused(&refusal_words(&[(name, value)]), what);
    }
    for name in [SUCCESSOR, ATTACH_ASKED, CODE, VOLUME] {
        let mut without = refusal_words(&[]);
        without.remove(&format!("KESTRIKE_CELL_{name}"));
        refused(&without, name);
    }
    let filling = Book::open(former.dir(), &former.exercise.header()).unwrap();
    refused(&refusal_words(&[]), "a fill that holds the ledger");
    drop(filling);
    let locked = super::super::io2::tenure_tests::lifecycle_once_free(former.dir()).unwrap();
    refused(
        &refusal_words(&[]),
        "a command that holds the lifecycle lock",
    );
    drop(locked);
    mapped(&former, crate::bind::DeviceKind::Ebs);
    refused(&refusal_words(&[]), "a mappings record of shared reach");
    local(&former);
    refused(&refusal_words(&[]), "a disk of the instance's own");
    std::fs::remove_file(former.dir().join("mappings")).unwrap();
    refused(&refusal_words(&[]), "no mappings record");

    let (unfilled, _tenancy) = one_host();
    let mut owner = Owner::answering([]);
    let (exit, _) = refuse(&unfilled, &refusal_words(&[]), &[true], &mut owner);
    assert_eq!((exit, owner.asked.len()), (2, 0), "no fill to ask for");
    assert_eq!((unfilled.record(), copies(&unfilled).len()), (None, 0));
}

/// Over the copy of a one-host store the product's answer follows the store's records: `Store(Absent)` while
/// the copy holds no volume record, and `SingleReach` behind the laid one. An answer taken from the reach
/// alone gives the second in both.
#[test]
fn the_product_is_asked_over_the_copy_and_answers_by_the_copy_s_records() {
    use crate::failover::reconcile::ReconcileError;
    use crate::storage::store::StoreError;
    let (attached, _tenancy) = one_host();
    let before = stored(&attached);
    let words = (B, ATTACHED);
    let bare = asked_standby(attached.dir(), words, false).unwrap();
    let absent = Err(ReconcileError::Store(StoreError::Absent));
    assert_eq!((bare.answer, bare.laid), (absent, false));
    let laid = asked_standby(attached.dir(), words, true).unwrap();
    assert_eq!(
        (laid.answer, laid.laid),
        (Err(ReconcileError::SingleReach), true)
    );
    assert_eq!(standby_refused(attached.dir(), words), Ok(true));
    let other = asked_standby(attached.dir(), (B, "vol-0fedcba9876543210"), true);
    assert_eq!(
        other.map(drop),
        Err(format!(
            "the copy's shard record names the active volume {ATTACHED}, and the refused attach names vol-0fedcba9876543210"
        ))
    );
    assert_eq!(stored(&attached), before);
    assert_eq!(copies(&attached), Vec::<String>::new());
}

#[test]
fn refused_fails_and_records_nothing_where_the_product_takes_the_standby_or_refuses_it_for_another_cause()
 {
    let (shared, _tenancy) = alone(crate::bind::DeviceKind::Ebs, Opened::Cold);
    shared.filled(shared.acts.acts().len());
    mapped(&shared, crate::bind::DeviceKind::Hdd);
    let before = (stored(&shared), ledger_lines(&shared));
    let words = (B, ATTACHED);
    let cause = format!("the product refused the standby of {B} for another cause: Conflict");
    assert_eq!(standby_refused(shared.dir(), words), Err(cause));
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
        standby_refused(shared.dir(), words),
        Err("the copy of the store: AlreadyExists".to_owned())
    );
    assert_eq!(
        std::fs::read(taken.join("kept")).unwrap(),
        b"another writer's"
    );
    std::fs::remove_dir_all(&taken).unwrap();

    let unstored = Former::new();
    assert_eq!(
        standby_refused(unstored.dir(), words),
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
    assert_eq!(standby_refused(&setup.state, (B, ATTACHED)), Err(taken));
    let asked = asked_standby(&setup.state, (B, ATTACHED), true).unwrap();
    assert!(!asked.laid, "the tenure's store holds its volume record");
}

/// The case reads the key ahead of its fill and writes no record where the owner does not hold it: a fill of
/// the same version behind such a read would put the bytes back and hide the loss.
#[test]
fn refused_reads_the_key_ahead_of_its_fill_and_leaves_no_record_where_the_owner_lost_it() {
    let lost = |open: Opened, first: &dyn Fn(&Former) -> Replied, what: &str| {
        let (former, _tenancy) = alone(crate::bind::DeviceKind::Hdd, open);
        former.filled(former.acts.acts().len());
        let before = (stored(&former), ledger_lines(&former));
        let mut owner = Owner::answering([Ok(first(&former))]);
        let (exit, out) = refuse(&former, &refusal_words(&[]), &[true], &mut owner);
        assert_eq!((exit, out.as_str()), (1, ""), "{what}");
        let asked: Vec<Op> = owner.asked.iter().map(|request| request.op).collect();
        assert_eq!(asked, [Op::Get], "{what}: one get and no fill");
        assert_eq!(former.record(), None, "{what}");
        assert_eq!((stored(&former), ledger_lines(&former)), before, "{what}");
        assert_eq!(copies(&former), Vec::<String>::new(), "{what}");
    };
    let flipped = |former: &Former| {
        let (key, version) = asked_key(former);
        let mut bytes = former.acts.content(key, version);
        bytes[0] ^= 1;
        Replied::Hit {
            version: 0,
            bytes,
            at_us: None,
            judged_error: false,
        }
    };
    lost(Opened::Cold, &flipped, "a hit of other bytes");
    lost(
        Opened::Warm,
        &flipped,
        "a hit of other bytes behind a warm open",
    );
    lost(
        Opened::Warm,
        &|_| Replied::Miss,
        "a miss behind a warm open",
    );
    lost(Opened::Cold, &|_| Replied::Error, "an error");
    lost(Opened::Cold, &|_| Replied::Refused, "a refusal");

    let (former, _tenancy) = one_host();
    former.filled(former.acts.acts().len());
    let mut owner = Owner {
        session: TAKEN,
        ..Owner::answering([Ok(held(&former, asked_key(&former)))])
    };
    let (exit, _) = refuse(&former, &refusal_words(&[]), &[true], &mut owner);
    assert_eq!((exit, former.record()), (1, None), "another session");
    let mut owner = Owner::answering([]);
    let (exit, _) = refuse(&former, &refusal_words(&[]), &[false], &mut owner);
    assert_eq!((exit, former.record()), (1, None), "nobody listens");
    assert_eq!(owner.asked.len(), 0);

    let (former, _tenancy) = one_host();
    former.filled(former.acts.acts().len());
    let hit = Ok(held(&former, asked_key(&former)));
    let mut owner = Owner::answering([Ok(Replied::Miss), Ok(Replied::Acked), hit]);
    let (exit, _) = refuse(&former, &refusal_words(&[]), &[true], &mut owner);
    let served = [(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Hit)];
    let record = former.record().map(|line| Record::parse(&line));
    assert_eq!(
        (exit, record),
        (0, Some(Ok(refused_record(&former, &served)))),
        "a miss behind a cold open, which the fill then puts back"
    );
}

struct Answered {
    what: &'static str,
    replies: Vec<Result<Replied, String>>,
    listens: &'static [bool],
    outcomes: Vec<(Op, Outcome)>,
    silent: Option<Silent>,
}

#[test]
fn refused_records_each_reply_of_the_owner_and_which_silence_it_saw() {
    let (pattern, _tenancy) = one_host();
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
        },
        Answered {
            what: "a get answered with a miss",
            replies: vec![Ok(Replied::Acked), Ok(Replied::Miss)],
            listens: &[true],
            outcomes: vec![(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Miss)],
            silent: None,
        },
        Answered {
            what: "a hit of other bytes than the fill's",
            replies: vec![Ok(Replied::Acked), Ok(other)],
            listens: &[true],
            outcomes: vec![(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Mismatched)],
            silent: None,
        },
        Answered {
            what: "a get answered with an acknowledgment, which no get produces",
            replies: vec![Ok(Replied::Acked), Ok(Replied::Acked)],
            listens: &[true],
            outcomes: vec![(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Error)],
            silent: None,
        },
        Answered {
            what: "an owner that stops answering behind its acknowledgment",
            replies: vec![Ok(Replied::Acked), limit],
            listens: &[true, true],
            outcomes: vec![(Op::Fill, Outcome::Acked)],
            silent: Some(Silent::Unanswered),
        },
    ];
    drop(pattern);
    for row in rows {
        let what = row.what;
        let (former, _tenancy) = one_host();
        former.filled(former.acts.acts().len());
        let mut lines = ledger_lines(&former);
        let mut replies = vec![Ok(held(&former, (key, version)))];
        replies.extend(row.replies);
        let mut owner = Owner::answering(replies);
        let (exit, _) = refuse(&former, &refusal_words(&[]), row.listens, &mut owner);
        let record = Record::parse(&former.record().expect(what));
        let expected = Record {
            silent: row.silent,
            ..refused_record(&former, &row.outcomes)
        };
        assert_eq!((exit, record), (0, Ok(expected)), "{what}");
        if row.outcomes.first() == Some(&(Op::Fill, Outcome::Acked)) {
            lines.push((Op::Fill, key, version, OPENED));
        }
        assert_eq!(ledger_lines(&former), lines, "{what}");
    }
}

/// `Sessions` answers each request in turn under the session beside its reply.
struct Sessions(VecDeque<(u64, Replied)>);

impl Call for &mut Sessions {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        let (session, replied) = self.0.pop_front().expect("a reply for each ask");
        Ok(Reply { session, replied })
    }
}

#[test]
fn refused_ends_with_1_on_a_reply_of_another_session_and_keeps_the_fill_it_wrote() {
    for (sessions, filled, what) in [
        ([OPENED, TAKEN, OPENED], false, "the acknowledgment"),
        ([OPENED, OPENED, TAKEN], true, "the hit behind the fill"),
    ] {
        let (former, _tenancy) = one_host();
        former.filled(former.acts.acts().len());
        let (key, version) = asked_key(&former);
        let mut lines = ledger_lines(&former);
        let hit = || held(&former, (key, version));
        let replies = [hit(), Replied::Acked, hit()];
        let mut owner = Sessions(sessions.into_iter().zip(replies).collect());
        let (exit, out) = refuse_through(&former, &refusal_words(&[]), &[true], &mut owner);
        assert_eq!((exit, out.as_str()), (1, ""), "{what}");
        let lodged = Record::parse(&former.record().unwrap()).unwrap();
        assert_eq!(lodged, refused_record(&former, &[]), "{what}");
        if filled {
            lines.push((Op::Fill, key, version, OPENED));
        }
        assert_eq!(ledger_lines(&former), lines, "{what}");
    }
}

/// `Holding` is an owner that holds each key at a version: it acknowledges a fill and takes its version, and
/// answers a get with the pattern's bytes at the held version.
struct Holding<'f> {
    former: &'f Former,
    held: HashMap<u64, u64>,
}

impl<'f> Holding<'f> {
    fn of(former: &'f Former) -> Self {
        let held = (0..KEYS).filter_map(|key| match former.acts.fate(key) {
            Fate::Once => Some((key, 1)),
            Fate::Twice => Some((key, 2)),
            Fate::Invalidated => None,
        });
        Self {
            former,
            held: held.collect(),
        }
    }
}

impl Call for &mut Holding<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let replied = match request.op {
            Op::Fill => {
                self.held.insert(request.key, request.version);
                Replied::Acked
            }
            Op::Invalidate => {
                self.held.remove(&request.key);
                Replied::Acked
            }
            Op::Get => match self.held.get(&request.key) {
                Some(&version) => Replied::Hit {
                    version,
                    bytes: self.former.acts.content(request.key, version),
                    at_us: None,
                    judged_error: false,
                },
                None => Replied::Miss,
            },
        };
        Ok(Reply {
            session: OPENED,
            replied,
        })
    }
}

/// `checked` runs the cell's `check` of a successor over the state directory of `former` with the record at
/// `given`, and returns its exit and `RESULT`'s `ok` and `reason_code`.
fn checked(
    former: &Former,
    given: &Path,
    owner: &mut Holding<'_>,
) -> (i32, Option<(bool, String)>) {
    let exercise = Exercise {
        event: Event::Successor,
        boundary: Some(given.to_owned()),
        ..former.exercise.clone()
    };
    let seen = commands::Seen {
        boot: Some(FIRST_BOOT.to_owned()),
        host_time: true,
    };
    let listening = |_: &Path| -> Result<bool, String> { Ok(true) };
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(owner);
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let seams = (listening, connect);
    let publisher = None::<commands::Publish<'_>>;
    let exit = commands::checked(&exercise, &seen, seams, &mut clock, &mut out, publisher);
    let out = String::from_utf8(out).unwrap();
    let result = out.lines().find_map(|line| line.strip_prefix("RESULT "));
    let result = result.map(|line| {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        let reason = value["reason_code"].as_str().unwrap().to_owned();
        (value["ok"].as_bool().unwrap(), reason)
    });
    (exit, result)
}

/// The record the case writes is the record `check` passes: one owner answers the case and then the check.
#[test]
fn the_record_the_case_leaves_passes_the_check_of_the_same_owner_and_no_other_record_does() {
    let (former, _tenancy) = one_host();
    former.filled(former.acts.acts().len());
    let workload = former.exercise.snapshot().unwrap();
    let (pattern, _) = commands::patterned(&former.exercise, &workload).unwrap();
    state::publish(former.dir(), "cell-pattern", pattern.as_bytes()).unwrap();
    let mut owner = Holding::of(&former);
    let (exit, _) = refuse_through(&former, &refusal_words(&[]), &[true], &mut owner);
    let line = former.record().expect("the boundary record");
    assert_eq!(exit, 0, "{line}");
    let outside = crate::scratch::own_dir(former.dir().parent().unwrap(), "given", 0o700);
    let given = outside.join("boundary");
    std::fs::write(&given, &line).unwrap();
    let passed = Some((true, "Open".to_owned()));
    assert_eq!(checked(&former, &given, &mut owner), (0, passed));
    local(&former);
    assert_eq!(
        checked(&former, &given, &mut owner),
        (2, None),
        "a disk of the instance's own"
    );
    mapped(&former, crate::bind::DeviceKind::Hdd);

    let earlier = line.replacen(ASKED_AT, "2026-12-24T09:00:00Z", 1);
    assert!(Record::parse(&earlier).is_ok(), "{earlier}");
    std::fs::write(&given, &earlier).unwrap();
    assert_eq!(
        checked(&former, &given, &mut owner),
        (2, None),
        "another record than the one the case left"
    );
    std::fs::write(&given, &line).unwrap();
    std::fs::remove_file(former.dir().join(record_name("boundary", 1))).unwrap();
    assert_eq!(
        checked(&former, &given, &mut owner),
        (2, None),
        "a state directory that holds no record"
    );
    std::fs::remove_dir_all(&outside).unwrap();
}

#[test]
fn probe_takes_no_record_of_a_refused_successor() {
    for whole in [false, true] {
        let (former, _tenancy) = one_host();
        former.filled(former.acts.acts().len());
        let hit = || Ok(held(&former, asked_key(&former)));
        let odd = Err("the reply's outcome \"odd\"".to_owned());
        let replies = match whole {
            true => vec![hit(), Ok(Replied::Acked), hit()],
            false => vec![hit(), odd],
        };
        let mut owner = Owner::answering(replies);
        let (exit, _) = refuse(&former, &refusal_words(&[]), &[true], &mut owner);
        assert_eq!(exit, i32::from(!whole), "the record as the case left it");
        let (record, lines) = (former.record(), ledger_lines(&former));
        assert!(record.is_some(), "whole: {whole}");
        let mut asked = Owner::answering([]);
        let probe = Probe::over(&former, &[true]);
        let (exit, out) = probe.run(&TAKEN.to_string(), Ok(&mut asked));
        assert_eq!((exit, out.as_str()), (2, ""), "whole: {whole}");
        assert_eq!((probe.looks.get(), asked.asked.len()), (0, 0), "no ask");
        assert_eq!((former.record(), ledger_lines(&former)), (record, lines));
    }
}

/// The copy's directory is held by its descriptor: where another directory takes its name behind its
/// creation, the copy, the lock and the removal stay in the held one, and the directory at the name keeps
/// its entries.
#[test]
fn a_directory_that_takes_the_copy_s_name_behind_its_creation_gets_no_entry_and_is_not_removed() {
    let (former, _tenancy) = one_host();
    let aside = former.dir().join("moved-copy");
    let swapped = aside.clone();
    super::boundary::MADE.set(Some(Box::new(move |made: &Path| {
        std::fs::rename(made, &swapped).unwrap();
        std::fs::create_dir(made).unwrap();
        std::fs::write(made.join("kept"), b"another writer's").unwrap();
    })));
    let asked = asked_standby(former.dir(), (B, ATTACHED), true).unwrap();
    assert_eq!(
        asked.answer,
        Err(crate::failover::reconcile::ReconcileError::SingleReach)
    );
    let taken = former.dir().join(format!("{COPY}.{}", std::process::id()));
    let entries: Vec<_> = std::fs::read_dir(&taken)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries, ["kept"], "no lock and no store at the name");
    assert_eq!(
        std::fs::read(taken.join("kept")).unwrap(),
        b"another writer's"
    );
    assert_eq!(
        std::fs::read_dir(&aside).unwrap().count(),
        0,
        "the held directory is emptied where it stands"
    );
    std::fs::remove_dir_all(&taken).unwrap();
    std::fs::remove_dir(&aside).unwrap();
}
