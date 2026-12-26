use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::Permissions;
use std::io::{Read as _, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::binding::{Binder, Host};
use super::channel::{Call, Desk, Replied, Reply, SOCKET, Server, parse_reply, request_line};
use super::commands::Owner;
use super::commands::{Seen, readied};
use super::commands_tests::{euid, state_scratch};
use super::exercise::{Exercise, open_record, record_name, start_record, tenure_record};
use super::exercise_tests::{base, shape};
use super::holds::{self, Instant, Standing};
use super::ledger::{Book, LEDGER};
use super::ops::{Local, Op, Ops, Outcome, Request, TRIES, budget, key_bytes};
use super::owner::{FORM, OpenRecord, Opened, Storages, open, stop};
use super::owner_tests::Scratch;
use super::pattern::{Act, Fate, Pattern};
use super::rules::Composition;
use super::rules::{Arm, Event, Opening};
use super::rules_tests::{KEYS, SEED, pattern};
use super::sim::Sim;
use super::state;
use super::tools::sha256_of;
use crate::storage::device::Operation;
use crate::storage::device::sim::SimControl;
use crate::storage::test_platform::TestPlatform;
use serde_json::Value;

/// The park unwinds with `Parked` to stop the case at the hold.
struct Parked;

const TURNS: u32 = 4096;

/// Driver calls, write commands accepted and write completions delivered, over the device's life.
type Counts = (usize, usize, usize);

fn counts(control: &SimControl) -> Counts {
    (
        control.driver_calls(),
        control.accepted(Operation::Write),
        control.delivered(Operation::Write),
    )
}

/// `Read` captures device counters, index state, and client socket bytes at the hold.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Read {
    /// Write commands the device accepted after the client sent the held fill.
    accepted: usize,
    /// `delivered` counts completions the driver delivered for writes counted by `accepted`.
    delivered: usize,
    /// True when the driver took a call other than an accepted write after the turn's clock reading.
    /// The clock reading follows the turn's poll, so a later poll sets `polled`.
    polled: bool,
    /// True when a lookup of the held key finds an index entry.
    published: bool,
    received: Vec<u8>,
}

fn script(key: u64) -> [Request; 3] {
    let class = pattern().class(key);
    let asked = |op, version| Request {
        op,
        key,
        version,
        class,
    };
    [
        asked(Op::Fill, 1),
        asked(Op::Invalidate, 1),
        asked(Op::Fill, 2),
    ]
}

fn acked_line(id: u64, session: u64) -> String {
    format!(
        "{{\"form\":{FORM},\"id\":{id},\"session\":{session},\"outcome\":\"acked\",\"version\":null,\
         \"at_us\":null,\"host_time\":null,\"bytes\":null}}\n"
    )
}

struct Ran {
    stood: Option<(Standing, Read)>,
    replies: Vec<Replied>,
    turns: Vec<Counts>,
    /// `whole` counts writes the device accepted from the `sent_at` snapshot through the final scripted reply.
    whole: Option<usize>,
    reopened: Option<(Opened, bool)>,
    session: u64,
    dir: std::path::PathBuf,
    _scratch: Scratch,
}

/// `ran` serves the held act's script over the simulated device, under a hold at `instant` when one is given.
/// With `halted`, the device executes no command from the held fill's request on.
fn ran(instant: Option<Instant>, halted: bool) -> Ran {
    ran_over(instant, halted, Device::Serves)
}

/// The cell's pools with a receive pool of two buffers: the held fill's header segment keeps one through the
/// fill, and a segment in flight keeps the other.
fn tight_arena() -> crate::storage::device::BufferArena<TestPlatform> {
    use crate::storage::device::{BufferConfig, PoolKind, PoolSpec};
    let values = shape().values();
    let pool = |kind, count, buffer_len| PoolSpec {
        kind,
        count,
        buffer_len,
    };
    let pools = [
        pool(
            PoolKind::ReadResponse,
            values.read_buffers().unwrap(),
            values.buffer_bytes,
        ),
        pool(PoolKind::ReceiveWrite, 2, values.buffer_bytes),
        pool(
            PoolKind::Maintenance,
            values.maintenance(),
            values.buffer_bytes,
        ),
        pool(
            PoolKind::Reservation,
            2,
            crate::storage::device::IO_UNIT as u32,
        ),
    ];
    let config = BufferConfig {
        hugepage: crate::storage::os::HugepageSize::TwoMiB,
        nodes: crate::storage::placement::NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    };
    let pools = config.validate().unwrap();
    super::shape::unbudgeted_arena(&pools, TestPlatform::heap(4096)).unwrap()
}

/// What the device does behind the held fill's request.
#[derive(Clone, Copy)]
enum Device {
    Serves,
    /// Over [`tight_arena`], the device refuses the first submit.
    RefusesOnce,
    /// The given call scripts the device's loss, and the tenure ends with its cut.
    #[allow(
        dead_code,
        reason = "the case of `gone.rs` alone names it, and the start form compiles that file empty"
    )]
    Lost(fn(&SimControl)),
}

/// [`ran`] over a device that does `device` behind the held fill's request.
fn ran_over(instant: Option<Instant>, halted: bool, device: Device) -> Ran {
    let scratch = state_scratch();
    let arena = match device {
        Device::RefusesOnce => tight_arena(),
        Device::Serves | Device::Lost(_) => shape().arena(TestPlatform::heap(4096)),
    };
    let mut rig = Sim::new(&arena, shape().bytes);
    let (dir, shape) = (scratch.path().to_owned(), shape());
    let storages: &'static Storages = Box::leak(Box::new(Storages::default()));
    let (_, tenure) = open(&mut rig, &dir, &shape, storages, &mut || Ok(()));
    let tenure = tenure.unwrap();
    let (storage, session) = (tenure.volume().storage(), tenure.volume().session());
    let control = rig.control().unwrap().clone();
    let (_, act) = holds::held_act(&pattern()).unwrap();
    let script = script(act.key);

    let stream = Rc::new(RefCell::new(None::<UnixStream>));
    let sent_at = Rc::new(Cell::new(None::<Counts>));
    let at_clock = Rc::new(Cell::new(counts(&control)));
    let turns = Rc::new(RefCell::new(Vec::new()));
    let stood = Rc::new(RefCell::new(None));
    let replies = Rc::new(RefCell::new(Vec::new()));
    let ended_at = Rc::new(Cell::new(None::<Counts>));

    let _held = instant.map(|instant| {
        let (control, stream) = (control.clone(), Rc::clone(&stream));
        let (sent_at, at_clock, stood) =
            (Rc::clone(&sent_at), Rc::clone(&at_clock), Rc::clone(&stood));
        let park = move |standing: &Standing| {
            let (calls, accepted, delivered) = counts(&control);
            let (_, accepted_at, delivered_at) = sent_at.get().unwrap();
            let (calls_clock, accepted_clock, _) = at_clock.get();
            let mut reader = storage.register().unwrap();
            let found = reader.lookup(&key_bytes(act.key), TRIES, &mut budget());
            let mut received = Vec::new();
            let client = stream.borrow();
            let _ = client.as_ref().unwrap().read_to_end(&mut received);
            let read = Read {
                accepted: accepted - accepted_at,
                delivered: delivered - delivered_at,
                polled: calls - calls_clock > accepted - accepted_clock,
                published: found.is_ok(),
                received,
            };
            *stood.borrow_mut() = Some((standing.clone(), read));
            std::panic::resume_unwind(Box::new(Parked));
        };
        let clock = Box::new(|| Some(7_000_000));
        holds::installed(
            (instant, script[2]),
            (&base(&dir), 1),
            clock,
            Box::new(park),
        )
    });

    let (path, run) = (dir.join(SOCKET), base(&dir));
    let overdue = Rc::new(Cell::new(false));
    let mut inbox = Vec::new();
    let requested = {
        let (stream, sent_at, replies) =
            (Rc::clone(&stream), Rc::clone(&sent_at), Rc::clone(&replies));
        let ended_at = Rc::clone(&ended_at);
        let control = control.clone();
        let (overdue, mut asked) = (Rc::clone(&overdue), 0u32);
        move || {
            asked += 1;
            if asked > TURNS {
                overdue.set(true);
                return true;
            }
            let mut client = stream.borrow_mut();
            let send = |client: &mut UnixStream, at: usize| {
                if at + 1 == script.len() {
                    sent_at.set(Some(counts(&control)));
                    control.set_halted(halted);
                    match device {
                        Device::Serves => {}
                        Device::RefusesOnce => {
                            let reason = crate::storage::RefusalReason::QueueFull;
                            control
                                .refuse_next(crate::storage::SubmitRefusal { reason, code: None });
                        }
                        Device::Lost(script) => script(&control),
                    }
                }
                let line = request_line(at as u64, &run.run, run.cycle, script[at]);
                client.write_all(line.as_bytes()).unwrap();
            };
            let Some(client) = client.as_mut() else {
                let mut dialed = UnixStream::connect(&path).unwrap();
                dialed.set_nonblocking(true).unwrap();
                send(&mut dialed, 0);
                *client = Some(dialed);
                return false;
            };
            let _ = client.read_to_end(&mut inbox);
            if inbox.last() != Some(&b'\n') {
                return false;
            }
            let line = String::from_utf8(std::mem::take(&mut inbox)).unwrap();
            let answered = replies.borrow().len();
            let reply = parse_reply(line.trim_end(), answered as u64).unwrap();
            replies.borrow_mut().push(reply.replied);
            if answered + 1 < script.len() {
                send(client, answered + 1);
            }
            if answered + 1 == script.len() {
                ended_at.set(Some(counts(&control)));
            }
            answered + 1 == script.len()
        }
    };
    let clock = {
        let (at_clock, turns, control) = (Rc::clone(&at_clock), Rc::clone(&turns), control.clone());
        let (overdue, mut late) = (Rc::clone(&overdue), 0u64);
        move || {
            at_clock.set(counts(&control));
            turns.borrow_mut().push(counts(&control));
            if overdue.get() {
                late += 60_000_000;
            }
            Some(late)
        }
    };
    let served = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let limits = (clock, || true, 60);
        let run = ("made-run-1", 4);
        let served = super::exercise::serve(
            &mut rig,
            &dir,
            (&shape, SEED),
            run,
            tenure,
            requested,
            limits,
        );
        served.map(drop).map_err(|cut| cut.what)
    }));
    match served {
        Ok(served) if matches!(device, Device::Lost(_)) => {
            assert!(
                served.is_err(),
                "a tenure over a lost device ends with its cut"
            )
        }
        Ok(served) => assert_eq!(served, Ok(()), "a tenure that held nothing stops clean"),
        Err(payload) => assert!(payload.is::<Parked>(), "the unwind is the park's"),
    }
    let whole = (sent_at.get().zip(ended_at.get())).map(|(sent, ended)| ended.1 - sent.1);
    let reopened = stood.borrow().is_some().then(|| {
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, &dir, &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap();
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
        let missed = (0..KEYS).all(|key| {
            let request = Request {
                op: Op::Get,
                key,
                version: 0,
                class: pattern().class(key),
            };
            ops.start(key, request) == Some(Outcome::Miss)
        });
        drop(ops);
        stop(&mut rig, tenure).unwrap();
        (record.open, missed)
    });
    Ran {
        stood: stood.take(),
        replies: replies.take(),
        turns: turns.take(),
        whole,
        reopened,
        session,
        dir,
        _scratch: scratch,
    }
}

/// Runs a hold at `instant` and returns the park's argument, the case's reading and the run. It holds the
/// record to the word, the held fill of the pattern and start 1, and the next open to a cold one whose keys
/// all miss.
fn held(instant: Instant, halted: bool) -> (Standing, Read, Ran) {
    held_over(instant, halted, Device::Serves)
}

fn held_over(instant: Instant, halted: bool, device: Device) -> (Standing, Read, Ran) {
    let mut ran = ran_over(Some(instant), halted, device);
    let (standing, read) = ran
        .stood
        .take()
        .expect("the owner holds at the word's state");
    let (_, act) = holds::held_act(&pattern()).unwrap();
    let record = &standing.record;
    assert_eq!((record.form, record.ordinal), (1, 1));
    assert_eq!((record.run.as_str(), record.cycle), ("made-run-1", 4));
    assert_eq!(record.instant, instant.word());
    assert_eq!((record.key, record.version), (act.key, 2));
    assert_eq!(record.at_us, Some(7_000_000));
    assert!(standing.lodged);
    let line = std::fs::read_to_string(ran.dir.join("cell-hold.1")).unwrap();
    assert_eq!(line, record.line(), "the record stands whole at its name");
    assert_eq!(holds::Record::read(&ran.dir, 1), Ok(Some(record.clone())));
    assert_eq!(ran.replies, [Replied::Acked, Replied::Acked]);
    assert_eq!(ran.reopened, Some((Opened::Cold, true)));
    (standing, read, ran)
}

/// The count of write commands the held fill submits, read from a tenure that holds nothing.
fn whole() -> usize {
    let unheld = ran(None, false);
    assert_eq!(unheld.stood, None);
    assert_eq!(unheld.replies, vec![Replied::Acked; 3]);
    unheld.whole.unwrap()
}

#[test]
fn data_begun_holds_behind_the_first_accepted_write_and_ahead_of_the_next_poll() {
    let (standing, read, _ran) = held(Instant::DataBegun, false);
    assert!(read.accepted >= 1, "{read:?}");
    assert_eq!(read.delivered, 0, "{read:?}");
    assert!(
        !read.polled,
        "no poll ran behind the accepted write: {read:?}"
    );
    assert!(!read.published);
    assert_eq!((standing.owed, read.received.len()), (None, 0));
}

/// A receive that submits the fill's first write and returns `PoolExhausted` for the next segment's buffer
/// lodges `data-begun` as a receive that returns a count does. The device refuses the fill's first submit,
/// so the retrying receive submits that segment with both buffers of the receive pool taken.
#[test]
fn data_begun_holds_behind_a_first_write_that_a_refused_receive_submitted() {
    let (standing, read, _ran) = held_over(Instant::DataBegun, false, Device::RefusesOnce);
    assert_eq!((read.accepted, read.delivered), (1, 0), "{read:?}");
    assert!(!read.published);
    assert_eq!((standing.owed, read.received.len()), (None, 0));
}
#[test]
fn data_sent_holds_behind_a_poll_with_a_write_of_the_fill_outstanding() {
    let (standing, read, _ran) = held(Instant::DataSent, true);
    assert!(read.accepted >= 1, "{read:?}");
    assert!(
        read.delivered < read.accepted,
        "a write has not ended: {read:?}"
    );
    assert!(
        read.polled,
        "a poll ran behind the accepted write: {read:?}"
    );
    assert!(!read.published);
    assert_eq!((standing.owed, read.received.len()), (None, 0));
}

#[test]
fn data_written_holds_with_every_write_ended_and_the_fill_unpublished() {
    let (standing, read, _ran) = held(Instant::DataWritten, false);
    assert_eq!((read.accepted, read.delivered), (whole(), whole()));
    assert!(!read.published, "the index holds no entry of the held key");
    assert_eq!((standing.owed, read.received.len()), (None, 0));
}

#[test]
fn published_holds_with_the_index_entry_committed_and_no_reply_queued() {
    let (standing, read, _ran) = held(Instant::Published, false);
    assert_eq!((read.accepted, read.delivered), (whole(), whole()));
    assert!(read.published, "the index holds the held key's entry");
    assert_eq!(standing.owed, None, "the server queued no reply");
    assert_eq!(read.received.len(), 0);
}

#[test]
fn ack_begun_holds_with_the_reply_queued_and_no_byte_of_it_written() {
    let (standing, read, ran) = held(Instant::AckBegun, false);
    assert!(read.published);
    let reply = acked_line(2, ran.session);
    assert_eq!(
        standing.owed,
        Some(reply.len()),
        "the server owes the whole line"
    );
    assert_eq!(read.received.len(), 0, "the client's socket holds no byte");
}

#[test]
fn acked_holds_behind_the_write_of_the_whole_reply_line() {
    let (standing, read, ran) = held(Instant::Acked, false);
    assert!(read.published);
    assert_eq!(standing.owed, Some(0), "the server owes no byte");
    let reply = acked_line(2, ran.session);
    assert_eq!(String::from_utf8(read.received).unwrap(), reply);
}

/// The simulated device ends every write of the fill inside the poll behind its submit, so `data-sent` never
/// stands: the owner acknowledges the fill and lodges no record.
#[test]
fn a_device_that_ends_every_write_inside_one_poll_passes_data_sent_unheld() {
    let ran = ran(Some(Instant::DataSent), false);
    assert_eq!(ran.stood, None);
    assert_eq!(ran.replies, vec![Replied::Acked; 3]);
    assert!(!ran.dir.join("cell-hold.1").exists());
}

/// The device's counts at each clock reading of a tenure that serves the held act's script with no hold
/// installed. The values were recorded on the tree ahead of the hooks, at the commit this branch starts from.
const UNHOOKED: [Counts; 15] = [
    (12, 2, 2),
    (13, 2, 2),
    (21, 9, 9),
    (28, 15, 15),
    (29, 15, 15),
    (30, 15, 15),
    (31, 15, 15),
    (32, 15, 15),
    (40, 22, 22),
    (47, 28, 28),
    (47, 28, 28),
    (47, 28, 28),
    (47, 28, 28),
    (47, 28, 28),
    (50, 29, 29),
];

/// Each entry gives the expected device counts at one clock reading when `binding.rs` matches `binding_start.rs`.
const UNHOOKED_START: [Counts; 19] = [
    (12, 2, 2),
    (13, 2, 2),
    (18, 6, 6),
    (23, 10, 10),
    (28, 14, 14),
    (30, 15, 15),
    (31, 15, 15),
    (32, 15, 15),
    (33, 15, 15),
    (34, 15, 15),
    (39, 19, 19),
    (44, 23, 23),
    (49, 27, 27),
    (51, 28, 28),
    (51, 28, 28),
    (51, 28, 28),
    (51, 28, 28),
    (51, 28, 28),
    (54, 29, 29),
];

#[test]
fn with_no_word_the_tenure_makes_the_device_calls_of_the_tree_ahead_of_the_hooks() {
    let ran = ran(None, false);
    assert_eq!(ran.stood, None);
    assert_eq!(ran.replies, vec![Replied::Acked; 3]);
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let unhooked: &[Counts] = match head_form {
        true => &UNHOOKED,
        false => &UNHOOKED_START,
    };
    assert_eq!(ran.turns, unhooked);
}

#[test]
fn a_hook_on_a_thread_with_no_hold_calls_no_probe() {
    let request = script(0)[2];
    holds::asked(2, request);
    holds::staged(2, || panic!("an unarmed hook read a fill's progress"));
    holds::polled(|_| panic!("an unarmed hook read a fill's progress"));
    holds::ready(2);
    holds::published(2);
    holds::answered(Some(2), Outcome::Acked, Some(116));
    holds::written();
}

const B1: &str = "00000000-0000-4000-8000-0000000000b1";
const B2: &str = "00000000-0000-4000-8000-0000000000b2";
const B3: &str = "00000000-0000-4000-8000-0000000000b3";
const OWN: u64 = (3 << 32) + 2;
const LATER: u64 = (3 << 32) + 4;

/// A state directory of one cycle under the fixture owner. `new` lays start 1 on boot `b1` with a cold open
/// under session `OWN`; `start` adds a further start.
struct Stood {
    scratch: Scratch,
    exercise: Exercise,
    _quiet: Rc<super::binding::Quiet>,
}

thread_local! {
    static QUIET: RefCell<std::rc::Weak<super::binding::Quiet>> = const { RefCell::new(std::rc::Weak::new()) };
}

/// The spawn guard of this thread's standing directories, taken with the first and released with the last.
/// A child forked by another case holds a copy of a locked ledger's descriptor up to its exec, and the
/// ledger's next open would read another writer.
fn quiet() -> Rc<super::binding::Quiet> {
    QUIET.with_borrow_mut(|held| {
        held.upgrade().unwrap_or_else(|| {
            let quiet = Rc::new(super::binding::spawn_quiet());
            *held = Rc::downgrade(&quiet);
            quiet
        })
    })
}

fn opened(open: Opened, session: u64) -> OpenRecord {
    let (warm, accepted) = (open == Opened::Warm, open != Opened::Refused);
    OpenRecord {
        open,
        reason_code: if accepted { "Open" } else { "StaleSession" }.to_owned(),
        reason: None,
        generation: accepted.then_some(session >> 32),
        session: accepted.then_some(session),
        owner_file: warm,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    }
}

impl Stood {
    fn new() -> Self {
        let _quiet = quiet();
        let scratch = state_scratch();
        let dir = scratch.path().join("state");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
        let mut base = base(&dir);
        base.bytes = 1 << 30;
        let identity = super::record::identity(&base, "vol0simulated", "nvme1n1");
        state::publish(&dir, super::record::IDENTITY, identity.as_bytes()).unwrap();
        let workload = scratch.path().join("workload.json");
        std::fs::write(&workload, include_str!("fixtures/workload.json")).unwrap();
        let exercise = Exercise {
            base,
            workload,
            seed: SEED,
            keys: KEYS,
            event: Event::Plain,
            arm: Arm::Event,
            peer: None,
        };
        let stood = Self {
            scratch,
            exercise,
            _quiet,
        };
        stood.start(1, B1, &opened(Opened::Cold, OWN));
        stood
    }

    fn dir(&self) -> &Path {
        &self.exercise.base.state
    }

    fn put(&self, kind: &str, ordinal: u64, line: &str) {
        state::publish(self.dir(), &record_name(kind, ordinal), line.as_bytes()).unwrap();
    }

    fn start(&self, ordinal: u64, boot: &str, open: &OpenRecord) {
        let base = &self.exercise.base;
        let clocks = (1_000_000, None, None);
        self.put(
            "start",
            ordinal,
            &start_record(base, ordinal, boot, clocks, true),
        );
        self.put("tenure", ordinal, &tenure_record(base, ordinal));
        if open.open != Opened::Refused {
            let digest = sha256_of(include_bytes!("fixtures/workload.json"));
            readied(base, ordinal, &digest).unwrap();
        }
        self.put("open", ordinal, &open_record(base, ordinal, open));
    }

    fn rows(&self) -> Vec<(Op, u64, u64)> {
        let read = Book::open(self.dir(), &self.exercise.header()).unwrap();
        let rows = read.map(|(ledger, _)| ledger.lines).unwrap_or_default();
        (rows.iter().map(|row| (row.op, row.key, row.version))).collect()
    }

    fn record(&self, instant: &str, act: Act) -> holds::Record {
        let base = &self.exercise.base;
        holds::Record {
            form: 1,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal: 1,
            instant: instant.to_owned(),
            key: act.key,
            version: act.version,
            at_us: Some(9),
        }
    }
}

fn words(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let set: Vec<(String, OsString)> = (pairs.iter())
        .map(|(short, value)| (format!("KESTRIKE_CELL_{short}"), OsString::from(value)))
        .collect();
    move |name| (set.iter().find(|(set, _)| set == name)).map(|(_, value)| value.clone())
}

/// The fill's clock observes the captured output. When `ledger` is set, `Out` records the number of ledger
/// rows after the header before appending the first write.
#[derive(Clone, Default)]
struct Out {
    bytes: Arc<Mutex<Vec<u8>>>,
    ledger: Option<std::path::PathBuf>,
    rows: Arc<Mutex<Option<usize>>>,
}

impl Write for Out {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut rows = self.rows.lock().unwrap();
        if let (None, Some(ledger)) = (*rows, &self.ledger) {
            let text = std::fs::read_to_string(ledger).unwrap_or_default();
            *rows = Some(text.lines().count().saturating_sub(1));
        }
        self.bytes.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Out {
    fn text(&self) -> String {
        String::from_utf8(self.bytes.lock().unwrap().clone()).unwrap()
    }

    /// A clock that reads 0 until the fill printed a line, and from then on a reading one limit above the
    /// reading before it.
    fn clock(&self) -> impl FnMut() -> Option<u64> + use<> {
        let (out, mut readings) = (self.clone(), 0u64);
        move || {
            if out.bytes.lock().unwrap().is_empty() {
                return Some(0);
            }
            readings += 1;
            Some(readings * 1_000_000_000)
        }
    }
}

/// An owner that acknowledges each act ahead of the held one. At the held act it lodges `record`, where the
/// case gives one, and then answers `answer`.
struct Holder {
    dir: std::path::PathBuf,
    at: usize,
    record: Option<String>,
    answer: Result<Replied, String>,
    asked: usize,
}

impl Call for &mut Holder {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        self.asked += 1;
        let replied = match self.asked - 1 == self.at {
            false => Replied::Acked,
            true => {
                if let Some(record) = &self.record {
                    state::lodged_first(&self.dir, "cell-hold.1", record.as_bytes()).unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(60));
                }
                self.answer.clone()?
            }
        };
        Ok(Reply {
            session: OWN,
            replied,
        })
    }
}

const UNANSWERED: &str = "the owner did not answer inside the limit";

/// Runs the fill of a cycle under `word` against an owner that lodges `record` at the held act and answers
/// it with `answer`. It returns the fill's exit, its output and the ledger's rows.
fn filled(
    word: &str,
    record: impl FnOnce(&Stood, Act) -> Option<String>,
    answer: Result<Replied, String>,
) -> (i32, String, Vec<(Op, u64, u64)>, Stood) {
    let (exit, out, rows, stood) = filled_seen(word, record, answer);
    (exit, out.text(), rows, stood)
}

fn filled_seen(
    word: &str,
    record: impl FnOnce(&Stood, Act) -> Option<String>,
    answer: Result<Replied, String>,
) -> (i32, Out, Vec<(Op, u64, u64)>, Stood) {
    let stood = Stood::new();
    let (at, act) = holds::held_act(&pattern()).unwrap();
    let mut holder = Holder {
        dir: stood.dir().to_owned(),
        at,
        record: record(&stood, act),
        answer,
        asked: 0,
    };
    let var = words(&[("INSTANT", word)]);
    let mut out = Out {
        ledger: Some(stood.dir().join(LEDGER)),
        ..Out::default()
    };
    let mut clock = out.clock();
    let shown = out.clone();
    let holder = &mut holder;
    let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(holder);
    let exit = holds::filled(
        &var,
        (&stood.exercise, euid()),
        connect,
        (&mut out, &mut clock),
    );
    let rows = stood.rows();
    (exit, shown, rows, stood)
}

fn ahead_of_the_held_act() -> Vec<(Op, u64, u64)> {
    let (at, _) = holds::held_act(&pattern()).unwrap();
    let acts = pattern().acts().into_iter().take(at);
    acts.map(|act| (act.op, act.key, act.version)).collect()
}

#[test]
fn fill_prints_the_instant_behind_the_owners_record_and_appends_no_row_for_the_unanswered_act() {
    for instant in &Instant::ALL[..5] {
        let word = instant.word();
        let lodged = |stood: &Stood, act| Some(stood.record(word, act).line());
        let (exit, out, rows, _stood) = filled(word, lodged, Err(UNANSWERED.to_owned()));
        assert_eq!(exit, 1, "{word}");
        assert_eq!(out, format!("\nINSTANT {word}\n"));
        assert_eq!(
            rows,
            ahead_of_the_held_act(),
            "{word}: no row of the held act"
        );
    }
}

#[test]
fn under_acked_the_ledger_holds_the_held_fills_row_ahead_of_the_instant_line() {
    let lodged = |stood: &Stood, act| Some(stood.record("acked", act).line());
    let (exit, out, rows, _stood) = filled_seen("acked", lodged, Ok(Replied::Acked));
    assert_eq!(exit, 1);
    assert_eq!(out.text(), "\nINSTANT acked\n");
    let (_, act) = holds::held_act(&pattern()).unwrap();
    let mut expected = ahead_of_the_held_act();
    expected.push((Op::Fill, act.key, act.version));
    assert_eq!(rows, expected);
    let at_the_line = *out.rows.lock().unwrap();
    assert_eq!(
        at_the_line,
        Some(expected.len()),
        "the held fill's row stood in the ledger when the line was written"
    );
}

#[test]
fn fill_prints_no_instant_for_a_record_that_is_absent_or_names_another_start_state_or_act() {
    type Lodged = Box<dyn Fn(&Stood, Act) -> Option<String>>;
    let other = |edit: fn(&mut holds::Record)| -> Lodged {
        Box::new(move |stood: &Stood, act| {
            let mut record = stood.record("data-sent", act);
            edit(&mut record);
            Some(record.line())
        })
    };
    let lodged: [(&str, Lodged); 8] = [
        ("absent", Box::new(|_, _| None)),
        ("of another start", other(|record| record.ordinal = 2)),
        (
            "of another run",
            other(|record| record.run = "other".to_owned()),
        ),
        ("of another cycle", other(|record| record.cycle = 5)),
        (
            "of another state",
            other(|record| record.instant = "data-written".to_owned()),
        ),
        ("of another key", other(|record| record.key += 1)),
        ("of another version", other(|record| record.version = 1)),
        ("no record's line", Box::new(|_, _| Some("{}\n".to_owned()))),
    ];
    for (what, lodged) in lodged {
        let (exit, out, rows, _stood) = filled("data-sent", lodged, Err(UNANSWERED.to_owned()));
        assert_eq!((exit, out.as_str()), (1, ""), "{what}");
        assert_eq!(rows, ahead_of_the_held_act(), "{what}");
    }
}

/// An owner that passed the state unheld acknowledges the act: the fill appends the row of the acknowledged
/// act, prints no line and exits 1.
#[test]
fn an_acknowledgment_of_the_held_act_under_another_word_than_acked_ends_the_fill_with_1() {
    let (exit, out, rows, _stood) = filled("data-sent", |_, _| None, Ok(Replied::Acked));
    assert_eq!((exit, out.as_str()), (1, ""));
    assert_eq!(rows.len(), ahead_of_the_held_act().len() + 1);
}

/// The words of the gated owner's two readers: the nine states of the write path and the three of a crash.
const GATED: [&str; 12] = [
    "activation-write",
    "root-slot-write",
    "root-slot-landed",
    "segment-write",
    "segment-landed",
    "header-write",
    "header-landed",
    "suffix-write",
    "suffix-landed",
    "payload-write-outstanding",
    "suffix-write-outstanding",
    "streaming",
];

#[test]
fn the_word_is_unset_or_one_of_six_and_the_control_arm_arms_none() {
    let six = [
        ("data-begun", Instant::DataBegun),
        ("data-sent", Instant::DataSent),
        ("data-written", Instant::DataWritten),
        ("published", Instant::Published),
        ("ack-begun", Instant::AckBegun),
        ("acked", Instant::Acked),
    ];
    assert_eq!(six.map(|(_, instant)| instant), Instant::ALL);
    assert_eq!(holds::named(&words(&[])), Ok(None));
    assert_eq!(holds::named(&words(&[("ARM", "control")])), Ok(None));
    for (word, instant) in six {
        assert_eq!(instant.word(), word);
        assert_eq!(
            holds::named(&words(&[("INSTANT", word)])),
            Ok(Some(instant))
        );
        let event = [("INSTANT", word), ("ARM", "event")];
        assert_eq!(holds::named(&words(&event)), Ok(Some(instant)));
        let control = [("INSTANT", word), ("ARM", "control")];
        assert_eq!(holds::named(&words(&control)), Ok(None), "{word}");
    }
    let others = ["", "Acked", "acked ", "data_sent", "none", "held"];
    for word in others.into_iter().chain(GATED) {
        for arm in ["event", "control"] {
            let refused = holds::named(&words(&[("INSTANT", word), ("ARM", arm)])).unwrap_err();
            let named = refused.starts_with("KESTRIKE_CELL_INSTANT: ");
            assert!(
                named && refused.ends_with(holds::WORDS),
                "{word:?} under {arm}"
            );
        }
    }
    let arm = holds::named(&words(&[("INSTANT", "acked"), ("ARM", "both")]));
    assert_eq!(arm, Err("KESTRIKE_CELL_ARM".to_owned()));
    let undecodable = |name: &str| {
        use std::os::unix::ffi::OsStringExt;
        (name == "KESTRIKE_CELL_INSTANT").then(|| OsString::from_vec(vec![0xff]))
    };
    assert!(holds::named(&undecodable).is_err());
}

#[test]
fn a_fixture_start_hands_its_unit_the_word_it_arms_and_has_it_unset_both_names_otherwise() {
    let scratch = Scratch::new();
    let kind = |binder: Binder, _: Option<&str>| Ok(Box::new(binder) as Box<dyn Owner>);
    let made = |pairs: &[(&str, &str)]| {
        let var = words(pairs);
        let binder = Binder::new(Host::system(), scratch.path().to_owned());
        holds::owning(&var, &kind)(binder, None).map(|owner| (owner.passed(), owner.read_names()))
    };
    let names = vec![
        "KESTRIKE_CELL_ARM".to_owned(),
        "KESTRIKE_CELL_INSTANT".to_owned(),
    ];
    assert_eq!(made(&[]), Ok((Vec::new(), names.clone())));
    let armed = vec![
        (names[0].clone(), "event".to_owned()),
        (names[1].clone(), "published".to_owned()),
    ];
    assert_eq!(
        made(&[("INSTANT", "published")]),
        Ok((armed, names.clone()))
    );
    let control = [("INSTANT", "published"), ("ARM", "control")];
    assert_eq!(made(&control), Ok((Vec::new(), names)));
    for word in GATED {
        let refused = made(&[("INSTANT", word)]).unwrap_err();
        assert!(refused.starts_with("KESTRIKE_CELL_INSTANT: "), "{word}");
    }
}

#[test]
fn fill_and_check_hold_the_word_to_the_six_behind_a_fixture_open_and_leave_it_unread_behind_a_gated_one()
 {
    let stood = Stood::new();
    let by = |pairs: &[(&str, &str)]| holds::filled_ahead(&words(pairs), &stood.exercise);
    let fill = |word: &str| {
        let reached = Cell::new(false);
        let connect = |_: &Exercise, _: &Pattern, _: &Opening| {
            reached.set(true);
            Err::<&mut Holder, _>(UNANSWERED.to_owned())
        };
        let (mut out, mut clock) = (Out::default(), || Some(0));
        let fill = (&stood.exercise, euid());
        let exit = holds::filled(
            &words(&[("INSTANT", word)]),
            fill,
            connect,
            (&mut out, &mut clock),
        );
        (exit, reached.get())
    };
    assert_eq!(by(&[]), Ok(None));
    assert_eq!(by(&[("INSTANT", "acked")]), Ok(Some(Instant::Acked)));
    assert_eq!(by(&[("INSTANT", "acked"), ("ARM", "control")]), Ok(None));
    assert_eq!(fill("acked"), (1, true));
    for word in GATED {
        assert!(by(&[("INSTANT", word)]).is_err(), "{word}");
        assert!(
            by(&[("INSTANT", word), ("ARM", "control")]).is_err(),
            "{word}"
        );
        assert_eq!(fill(word), (2, false), "{word}");
    }
    let gated = OpenRecord {
        reason_code: super::rules::OPENED_COLD.to_owned(),
        ..opened(Opened::Cold, OWN)
    };
    let words_of = super::exercise::composing(Composition::Cache { named: None });
    stood.put("open", 1, &open_record(&stood.exercise.base, 1, &gated));
    drop(words_of);
    gated_noted(&stood, 1);
    for word in GATED.into_iter().chain(["acked", "none"]) {
        assert_eq!(by(&[("INSTANT", word)]), Ok(None), "{word}");
        assert_eq!(fill(word), (1, true), "{word}");
    }
}

fn gated_noted(stood: &Stood, ordinal: u64) {
    let base = &stood.exercise.base;
    let noted = serde_json::json!({
        "form": 1,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": ordinal,
        "owner": "gated",
        "why": "both owners stand",
        "checkpoint_named": false,
        "seeded": ["shard-0"],
        "played": ["attachment-listing"],
        "first_publish": {"cause": "time-ceiling", "turn_us": 7},
        "seed": SEED,
        "keys": KEYS,
    });
    stood.put("gated", ordinal, &format!("{noted}\n"));
}

#[test]
fn a_word_that_is_no_instant_behind_the_admitted_open_exits_2_with_no_ledger_and_no_pattern_record()
{
    let stood = Stood::new();
    let mut holder = Holder {
        dir: stood.dir().to_owned(),
        at: usize::MAX,
        record: None,
        answer: Ok(Replied::Acked),
        asked: 0,
    };
    let (mut out, mut clock) = (Out::default(), || Some(0));
    let exit = {
        let holder = &mut holder;
        let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(holder);
        holds::filled_behind(
            &words(&[("INSTANT", "segment-write")]),
            &stood.exercise,
            connect,
            (&mut out, &mut clock),
        )
    };
    assert_eq!((exit, holder.asked), (2, 0));
    for name in [LEDGER, "cell-pattern"] {
        assert!(!stood.dir().join(name).exists(), "{name}");
    }
}
