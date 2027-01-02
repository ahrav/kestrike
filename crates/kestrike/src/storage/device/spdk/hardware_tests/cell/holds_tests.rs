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
use super::commands::{Seen, owned, readied};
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
    /// Whether the tenure record of the start 1 and its hold record stood at the hold's reading of the clock, which
    /// it takes ahead of its record's first write.
    first: Option<(bool, bool)>,
    session: u64,
    dir: std::path::PathBuf,
    _scratch: Scratch,
}

/// `ran` enters the start 1 through the cell's entry and serves the held act's script over the simulated device, under
/// a hold at `instant` when one is given.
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
    let _quiet = quiet();
    let scratch = state_scratch();
    let arena = match device {
        Device::RefusesOnce => tight_arena(),
        Device::Serves | Device::Lost(_) => shape().arena(TestPlatform::heap(4096)),
    };
    let mut rig = Sim::new(&arena, shape().bytes);
    let (dir, shape) = (scratch.path().to_owned(), shape());
    let own = base(&dir);
    let start = start_record(&own, 1, B1, (1_000_000, None, None), true);
    state::publish(&dir, &record_name("start", 1), start.as_bytes()).unwrap();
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
    let first = Rc::new(Cell::new(None));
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
        let (dir, first) = (dir.clone(), Rc::clone(&first));
        let clock = move || {
            let stands = |kind| dir.join(record_name(kind, 1)).is_file();
            first.set(Some((stands("tenure"), stands("hold"))));
            Some(7_000_000)
        };
        holds::installed(
            (instant, script[2]),
            (&own, 1),
            Box::new(clock),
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
        let mut ended = None;
        owned(&own, 1, None, |_lock| {
            let served = super::exercise::serve(
                &mut rig,
                &dir,
                (&shape, SEED),
                run,
                tenure,
                requested,
                limits,
            );
            let clean = served.is_ok();
            ended = Some(served.map(drop).map_err(|cut| cut.what));
            clean
        });
        ended.expect("the owner enters the start 1")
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
        first: first.take(),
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

/// The readers of a start's owner records take an entry at the hold record's name as an entered tenure of its start,
/// so the start's tenure record has to stand at the hold record's first write. The owner enters the start 1 through
/// the cell's entry and serves the held fill. At each of the six states the hold reads its clock ahead of that write
/// and finds the tenure record and no hold record. An entry that published the tenure record behind the owner's tenure
/// would leave the hold record with none.
#[test]
fn the_hold_record_finds_its_start_s_tenure_record_at_its_first_write() {
    for instant in Instant::ALL {
        let ran = ran(Some(instant), instant == Instant::DataSent);
        let word = instant.word();
        assert_eq!(ran.first, Some((true, false)), "{word}");
        assert!(ran.dir.join(record_name("hold", 1)).is_file(), "{word}");
    }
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

mod gone;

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

/// Each entry gives the expected device counts at one clock reading when the held act's script runs unheld.
const UNHOOKED: [Counts; 15] = [
    (52, 2, 2),
    (53, 2, 2),
    (61, 9, 9),
    (68, 15, 15),
    (69, 15, 15),
    (70, 15, 15),
    (71, 15, 15),
    (72, 15, 15),
    (80, 22, 22),
    (87, 28, 28),
    (87, 28, 28),
    (87, 28, 28),
    (87, 28, 28),
    (87, 28, 28),
    (90, 29, 29),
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
    assert_eq!(
        ran.turns, unhooked,
        "the first count of each turn is the driver's calls, 18 of them for the nine reads of the open's second reading of its delta region"
    );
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
            boundary: None,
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

/// An owner behind a cold open: it holds the versions the case gives it, takes each refill and answers each
/// read from what it holds, under session `LATER`.
struct Mem(HashMap<u64, u64>);

impl Call for &mut Mem {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let replied = match request.op {
            Op::Fill => {
                self.0.insert(request.key, request.version);
                Replied::Acked
            }
            Op::Invalidate => Replied::Error,
            Op::Get => match self.0.get(&request.key) {
                Some(&version) => Replied::Hit {
                    version,
                    bytes: pattern().content(request.key, version),
                    at_us: None,
                    judged_error: false,
                },
                None => Replied::Miss,
            },
        };
        Ok(Reply {
            session: LATER,
            replied,
        })
    }
}

/// A cycle whose first start the owner held at `data-sent`: the ledger holds the rows ahead of the held act
/// and `cell-hold.1` stands.
fn interrupted() -> Stood {
    let lodged = |stood: &Stood, act| Some(stood.record("data-sent", act).line());
    let (exit, out, _, stood) = filled("data-sent", lodged, Err(UNANSWERED.to_owned()));
    assert_eq!((exit, out.as_str()), (1, "\nINSTANT data-sent\n"));
    stood
}

/// Runs the check of `stood` under the word `data-sent` and returns its exit with its `RESULT` object.
fn checked(stood: &Stood, mem: Option<&mut Mem>) -> (i32, Option<Value>) {
    checked_on(stood, Some(B2), mem)
}

fn checked_on(stood: &Stood, boot: Option<&str>, mem: Option<&mut Mem>) -> (i32, Option<Value>) {
    let seen = Seen {
        boot: boot.map(str::to_owned),
        host_time: true,
    };
    let answers = mem.is_some();
    let listening = move |_: &Path| -> Result<bool, String> { Ok(answers) };
    let connect =
        move |_: &Exercise, _: &Pattern, _: &Opening| mem.ok_or("no owner answers".to_owned());
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let word = words(&[("INSTANT", "data-sent")]);
    let exit = holds::held_check(
        &word,
        stood.exercise.clone(),
        (euid(), &seen),
        (listening, connect),
        &mut clock,
        &mut out,
        Instant::DataSent,
    );
    let out = String::from_utf8(out).unwrap();
    let line = |tag: &str| {
        let mut lines = out.lines().filter_map(|line| line.strip_prefix(tag));
        lines
            .next()
            .filter(|_| lines.next().is_none())
            .map(str::to_owned)
    };
    let result = line("RESULT ").map(|line| serde_json::from_str::<Value>(&line).unwrap());
    assert_eq!(result.is_some(), line("CLOCK ").is_some(), "{out}");
    if let Some(result) = &result {
        let ordinal = super::exercise::last_start(stood.dir()).unwrap();
        let report = state::read(stood.dir(), &record_name("check", ordinal)).unwrap();
        let report: Value = serde_json::from_str(report.unwrap().trim_end()).unwrap();
        assert_eq!(
            &report["result"], result,
            "the report holds the printed result"
        );
    }
    (exit, result)
}

fn verdict(stood: &Stood, mem: Option<&mut Mem>) -> (bool, String) {
    let (exit, result) = checked(stood, mem);
    let result = result.unwrap_or_else(|| panic!("exit {exit} and no RESULT"));
    assert_eq!(exit, 0);
    let code = result["reason_code"].as_str().unwrap().to_owned();
    (result["ok"].as_bool().unwrap(), code)
}

/// The keys whose last ledger row is a fill, with that row's version.
fn filled_keys(stood: &Stood) -> HashMap<u64, u64> {
    let mut last = HashMap::new();
    for (op, key, version) in stood.rows() {
        match op {
            Op::Fill => last.insert(key, version),
            _ => last.remove(&key),
        };
    }
    last
}

#[test]
fn a_cold_open_on_another_boot_behind_the_hold_record_passes_where_every_key_misses() {
    let stood = interrupted();
    stood.start(2, B2, &opened(Opened::Cold, LATER));
    let mut mem = Mem(HashMap::new());
    assert_eq!(verdict(&stood, Some(&mut mem)), (true, "Open".to_owned()));
    assert_eq!(
        mem.0,
        filled_keys(&stood),
        "the check refilled each key that missed"
    );
}

#[test]
fn a_hold_record_that_is_absent_of_another_start_or_of_another_state_fails_the_check() {
    let (_, act) = holds::held_act(&pattern()).unwrap();
    let other = |edit: fn(&mut holds::Record)| {
        move |stood: &Stood| {
            let mut record = stood.record("data-sent", act);
            edit(&mut record);
            std::fs::write(stood.dir().join("cell-hold.1"), record.line()).unwrap();
        }
    };
    type Plant = Box<dyn Fn(&Stood)>;
    let plants: [(&str, Plant); 6] = [
        (
            "absent",
            Box::new(|stood| std::fs::remove_file(stood.dir().join("cell-hold.1")).unwrap()),
        ),
        (
            "of another start",
            Box::new(other(|record| record.ordinal = 2)),
        ),
        (
            "of another run",
            Box::new(other(|record| record.run = "other".to_owned())),
        ),
        (
            "of another state",
            Box::new(other(|record| record.instant = "published".to_owned())),
        ),
        (
            "truncated",
            Box::new(|stood| {
                std::fs::write(stood.dir().join("cell-hold.1"), "{\"form\":1").unwrap()
            }),
        ),
        (
            "at a later start's name",
            Box::new(|stood| {
                let (from, to) = (
                    stood.dir().join("cell-hold.1"),
                    stood.dir().join("cell-hold.2"),
                );
                std::fs::rename(from, to).unwrap();
            }),
        ),
    ];
    for (what, plant) in plants {
        let stood = interrupted();
        stood.start(2, B2, &opened(Opened::Cold, LATER));
        plant(&stood);
        let verdict = verdict(&stood, Some(&mut Mem(HashMap::new())));
        assert_eq!(verdict, (false, "check:hold-record".to_owned()), "{what}");
    }
}

#[test]
fn an_open_on_the_boot_of_the_interrupted_start_fails_the_check() {
    let stood = interrupted();
    stood.start(2, B1, &opened(Opened::Cold, LATER));
    let verdict = verdict(&stood, Some(&mut Mem(HashMap::new())));
    assert_eq!(verdict, (false, "check:same-boot".to_owned()));
}

#[test]
fn a_hit_of_the_interrupted_tenure_ahead_of_a_refill_fails_the_check() {
    let stood = interrupted();
    stood.start(2, B2, &opened(Opened::Cold, LATER));
    let (key, version) = filled_keys(&stood).into_iter().min().unwrap();
    let mut mem = Mem(HashMap::from([(key, version)]));
    let verdict = verdict(&stood, Some(&mut mem));
    assert_eq!(verdict, (false, "check:hit-ahead-of-refill".to_owned()));
}

#[test]
fn a_warm_open_behind_the_cut_fails_the_check_and_a_refused_one_reads_check_open() {
    let stood = interrupted();
    stood.start(2, B2, &opened(Opened::Warm, LATER));
    let mut mem = Mem(filled_keys(&stood));
    let verdict_warm = verdict(&stood, Some(&mut mem));
    assert_eq!(verdict_warm, (false, "check:cold-open".to_owned()));
    let stood = interrupted();
    stood.start(2, B2, &opened(Opened::Refused, LATER));
    assert_eq!(verdict(&stood, None), (false, "check:open".to_owned()));
}

/// The held key's first fill was invalidated ahead of the hold, and its ledger rows say so. An owner that
/// answers that fill's version lost the invalidation: the cell's rule 2 names it.
#[test]
fn a_lost_invalidation_ahead_of_the_hold_reads_check_2() {
    let stood = interrupted();
    stood.start(2, B2, &opened(Opened::Cold, LATER));
    let (_, act) = holds::held_act(&pattern()).unwrap();
    let mut mem = Mem(HashMap::from([(act.key, 1)]));
    assert_eq!(
        verdict(&stood, Some(&mut mem)),
        (false, "check:2".to_owned())
    );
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
fn a_fixture_start_hands_its_unit_the_words_it_admits_and_has_it_unset_each_name_otherwise() {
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
        "KESTRIKE_CELL_EXERCISE".to_owned(),
        "KESTRIKE_CELL_CLOCK".to_owned(),
        "KESTRIKE_CELL_LIFETIME".to_owned(),
        "KESTRIKE_CELL_RESTART".to_owned(),
    ];
    assert_eq!(made(&[]), Ok((Vec::new(), names.clone())));
    // The clock's word reaches the unit as segment alone, with the lifetime it names; the made clock hands none.
    let shipped = vec![(names[3].clone(), "segment".to_owned())];
    assert_eq!(
        made(&[("CLOCK", "segment")]),
        Ok((shipped.clone(), names.clone()))
    );
    assert_eq!(
        made(&[("CLOCK", "scripted")]),
        Ok((Vec::new(), names.clone()))
    );
    let lived = [shipped, vec![(names[4].clone(), "3:60".to_owned())]].concat();
    assert_eq!(
        made(&[("CLOCK", "segment"), ("LIFETIME", "3:60")]),
        Ok((lived, names.clone()))
    );
    // The restart's word is check's to act on; a start holds it to its form and hands its unit none.
    assert_eq!(
        made(&[("RESTART", "host-clock")]),
        Ok((Vec::new(), names.clone()))
    );
    let unfit = [
        ("CLOCK", ""),
        ("CLOCK", "host"),
        ("LIFETIME", "3:60"),
        ("RESTART", ""),
        ("RESTART", "host"),
    ];
    for (name, word) in unfit {
        let refused = made(&[(name, word)]).unwrap_err();
        let named = format!("KESTRIKE_CELL_{name}: ");
        assert!(refused.starts_with(&named), "{word:?}: {refused}");
    }
    let exercise = vec![(names[2].clone(), "volume-in-service".to_owned())];
    assert_eq!(
        made(&[("EXERCISE", "volume-in-service")]),
        Ok((exercise, names.clone()))
    );
    for word in ["", "volume-in-service ", "Volume-in-service", "start-old"] {
        let refused = made(&[("EXERCISE", word)]).unwrap_err();
        assert!(refused.starts_with("KESTRIKE_CELL_EXERCISE: "), "{word:?}");
    }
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
        "form": 3,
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
        "queue": null,
        "ceiling_ns": 1_000_000,
        "recovery": null,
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

#[test]
fn a_gated_owners_open_behind_a_hold_record_is_refused_by_the_check_at_both_reads() {
    let reopened = "KESTRIKE_CELL_INSTANT: the cycle holds a hold record, and the open the check judges is no fixture owner's";
    let stood = interrupted();
    let gated = OpenRecord {
        reason_code: super::rules::OPENED_COLD.to_owned(),
        ..opened(Opened::Cold, LATER)
    };
    let words_of = super::exercise::composing(Composition::Cache { named: None });
    stood.start(2, B2, &gated);
    drop(words_of);
    gated_noted(&stood, 2);
    let (open, _) = super::exercise::opening(stood.dir(), 2, &stood.exercise.base)
        .unwrap()
        .unwrap();
    let word = ("INSTANT", "data-sent");
    let sets: [&[(&str, &str)]; 4] = [
        &[],
        &[("ARM", "control")],
        &[word],
        &[word, ("ARM", "control")],
    ];
    let seen = Seen {
        boot: Some(B2.to_owned()),
        host_time: true,
    };
    let second = |pairs: &[(&str, &str)], held: bool| {
        let (mut mem, asked) = (Mem(HashMap::new()), Cell::new(0));
        let counting = Counting(&mut mem, &asked);
        let listening = |_: &Path| -> Result<bool, String> { Ok(true) };
        let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(counting);
        let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
        let (var, exercise) = (words(pairs), stood.exercise.clone());
        let (by, seams) = ((euid(), &seen), (listening, connect));
        let exit = match held {
            true => {
                let instant = Instant::DataSent;
                holds::held_check(&var, exercise, by, seams, &mut clock, &mut out, instant)
            }
            false => holds::plain_check(&var, seams, |seams| {
                super::commands::checked_held(exercise, by.0, by.1, seams, &mut clock, &mut out)
            }),
        };
        (exit, out.len(), asked.get())
    };
    for pairs in sets {
        let ahead = holds::checked_ahead(&words(pairs), &stood.exercise);
        assert_eq!(ahead, Err(reopened.to_owned()), "{pairs:?}");
        let plainly = holds::plainly(&words(pairs), &stood.exercise, &open);
        assert_eq!(plainly, Err(reopened.to_owned()), "{pairs:?}");
        assert_eq!(second(pairs, false), (2, 0, 0), "{pairs:?}");
        assert_eq!(second(pairs, true), (2, 0, 0), "{pairs:?}");
    }
    std::fs::remove_file(stood.dir().join("cell-hold.1")).unwrap();
    for pairs in sets {
        let ahead = holds::checked_ahead(&words(pairs), &stood.exercise);
        assert_eq!(ahead, Ok(None), "{pairs:?}");
        let (exit, _, asked) = second(pairs, false);
        assert!(
            exit != 2 && asked > 0,
            "{pairs:?}: exit {exit}, {asked} requests"
        );
    }
}

#[test]
fn the_held_act_is_the_first_fill_behind_an_invalidation_of_the_largest_class() {
    let pattern = pattern();
    let (at, act) = holds::held_act(&pattern).unwrap();
    let acts = pattern.acts();
    assert_eq!(acts[at], act);
    assert_eq!((act.op, act.version), (Op::Fill, 2));
    assert_eq!(pattern.fate(act.key), Fate::Twice);
    let largest = pattern
        .classes()
        .iter()
        .map(|class| class.staged())
        .max()
        .unwrap();
    assert_eq!(pattern.length(act.key), largest);
    let earlier = (0..act.key).filter(|&key| pattern.fate(key) == Fate::Twice);
    assert!(earlier.clone().all(|key| pattern.length(key) < largest));
    assert_eq!(
        acts[at - 1],
        Act {
            op: Op::Invalidate,
            key: act.key,
            version: 1
        }
    );

    let classes = pattern.classes().to_vec();
    let small = (1u64..).find_map(|seed| {
        let small = Pattern::new(seed, KEYS, classes.clone(), &[1, 0]).unwrap();
        (0..KEYS)
            .any(|key| small.fate(key) == Fate::Twice)
            .then_some(small)
    });
    let small = small.unwrap();
    let (_, first) = holds::held_act(&small).unwrap();
    let twice = (0..KEYS)
        .find(|&key| small.fate(key) == Fate::Twice)
        .unwrap();
    assert_eq!(
        first,
        Act {
            op: Op::Fill,
            key: twice,
            version: 2
        }
    );

    let none = (1u64..).find_map(|seed| {
        let one = Pattern::new(seed, 1, classes.clone(), &[1, 3]).unwrap();
        (one.fate(0) != Fate::Twice).then_some(one)
    });
    assert_eq!(holds::held_act(&none.unwrap()), None);
}

/// Whether the calling thread's hooks stand armed after `arm`, read through `armed`.
fn arming(stood: &Stood, pairs: &[(&str, &str)], ordinal: u64) -> Result<bool, String> {
    let loaded = sha256_of(include_bytes!("fixtures/workload.json"));
    let installed = holds::arm(&words(pairs), &stood.exercise, (ordinal, &loaded))?;
    Ok(matches!(installed, Some(holds::Armed::Hold(_))))
}

#[test]
fn an_owner_arms_under_a_word_of_the_event_arm_alone() {
    let stood = Stood::new();
    assert_eq!(arming(&stood, &[], 1), Ok(false));
    assert_eq!(arming(&stood, &[("INSTANT", "published")], 1), Ok(true));
    let control = [("INSTANT", "published"), ("ARM", "control")];
    assert_eq!(arming(&stood, &control, 1), Ok(false));
    let refused = arming(&stood, &[("INSTANT", "segment-write")], 1).unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_INSTANT: "), "{refused}");
}

/// The cycle's second start runs with the first start's words. It installs no hold where the hold record of
/// an earlier start stands.
#[test]
fn an_owner_behind_an_earlier_starts_hold_record_installs_no_hold() {
    let stood = interrupted();
    let word = [("INSTANT", "data-sent")];
    assert_eq!(arming(&stood, &word, 2), Ok(false));
    assert_eq!(arming(&stood, &word, 3), Ok(false));
}

#[test]
fn an_owner_refuses_a_hold_record_of_its_own_start_or_of_a_later_one() {
    let word = [("INSTANT", "data-sent")];
    let stood = interrupted();
    let refused = "a hold record of start 1 or of a later start stands".to_owned();
    assert_eq!(arming(&stood, &word, 1), Err(refused));
    let (from, to) = (
        stood.dir().join("cell-hold.1"),
        stood.dir().join("cell-hold.4"),
    );
    std::fs::rename(from, to).unwrap();
    let refused = "a hold record of start 2 or of a later start stands".to_owned();
    assert_eq!(arming(&stood, &word, 2), Err(refused));
}

#[test]
fn an_owner_refuses_to_arm_over_other_workload_bytes_or_a_pattern_with_no_act_to_hold() {
    let stood = Stood::new();
    let word = [("INSTANT", "data-sent")];
    let other = sha256_of(b"other bytes");
    let refused = holds::arm(&words(&word), &stood.exercise, (1, &other)).err();
    let refused = refused.unwrap();
    assert!(refused.starts_with("KESTRIKE_CELL_WORKLOAD: "), "{refused}");

    let mut stood = Stood::new();
    let classes = pattern().classes().to_vec();
    let seed = (1u64..).find(|&seed| {
        let one = Pattern::new(seed, 1, classes.clone(), &[1, 3]).unwrap();
        one.fate(0) != Fate::Twice
    });
    (stood.exercise.seed, stood.exercise.keys) = (seed.unwrap(), 1);
    let no_act = "KESTRIKE_CELL_INSTANT: the pattern holds no fill behind an invalidation";
    assert_eq!(arming(&stood, &word, 1), Err(no_act.to_owned()));

    let (mut out, var) = (Out::default(), words(&word));
    let mut clock = out.clock();
    let unreached = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("a fill with no act to hold connected")
    };
    let exit = holds::filled(
        &var,
        (&stood.exercise, euid()),
        unreached,
        (&mut out, &mut clock),
    );
    assert_eq!(exit, 2);
    assert!(!stood.dir().join("cell-ledger").exists() && stood.rows().is_empty());
}

/// The six words are the fixture owner's alone, so a hold installed for start 1 holds where the owner
/// serves, and the guard's drop leaves the thread's hooks unarmed.
#[test]
fn the_installed_hold_ends_with_its_guard() {
    let stood = Stood::new();
    let parked = Rc::new(Cell::new(0));
    let counted = Rc::clone(&parked);
    let request = script(3)[2];
    let drive = || {
        holds::asked(1, script(3)[1]);
        holds::answered(Some(1), Outcome::Acked, Some(1));
        holds::asked(2, request);
        holds::ready(2);
    };
    let installed = holds::installed(
        (Instant::DataWritten, request),
        (&stood.exercise.base, 1),
        Box::new(|| None),
        Box::new(move |_| counted.set(counted.get() + 1)),
    );
    drive();
    assert_eq!(parked.get(), 1);
    let record = holds::Record::read(stood.dir(), 1).unwrap().unwrap();
    assert_eq!((record.key, record.version, record.at_us), (3, 2, None));
    drive();
    assert_eq!(parked.get(), 1, "a hold stands once");
    drop(installed);
    drive();
    assert_eq!(parked.get(), 1);
}

/// The hold stands for the plan's fill alone. A fill of the held key at another version or of another class
/// is served as any request and lodges no record.
#[test]
fn a_fill_of_the_held_key_at_another_version_or_class_than_the_plans_stands_no_hold() {
    let plan = script(3)[2];
    let others = [
        Request {
            version: plan.version + 1,
            ..plan
        },
        Request {
            class: plan.class + 1,
            ..plan
        },
    ];
    for (other, parks) in [(others[0], 0), (others[1], 0), (plan, 1)] {
        let stood = Stood::new();
        let parked = Rc::new(Cell::new(0));
        let counted = Rc::clone(&parked);
        let _installed = holds::installed(
            (Instant::DataWritten, plan),
            (&stood.exercise.base, 1),
            Box::new(|| None),
            Box::new(move |_| counted.set(counted.get() + 1)),
        );
        holds::asked(1, script(3)[1]);
        holds::answered(Some(1), Outcome::Acked, Some(1));
        holds::asked(2, other);
        holds::ready(2);
        assert_eq!(parked.get(), parks, "{other:?}");
        let lodged = holds::Record::read(stood.dir(), 1).unwrap().is_some();
        assert_eq!(lodged, parks == 1, "{other:?}");
    }
}

/// The fixture owner attaches under one constant pair, so the open behind a reset registers and acquires
/// under the host identifier and key of the open before it. Over a device that answers reservation
/// commands from a registrant table, that open passes the gate where the table holds no registrant and
/// where it holds the pair as registrant and holder, and leaves the pair as the one registrant and holder.
#[test]
fn the_fixture_pair_passes_the_reservation_gate_over_its_own_standing_reservation_and_over_none() {
    use crate::failover::evidence::Registrant;
    use crate::storage::gate_fixture::{self, attach_reserving, gate_log, own, ticks};
    use crate::storage::{MetadataOutcome, ServingAuthority};
    for standing in [false, true] {
        let (arena, storage) = (gate_fixture::arena(), gate_fixture::storage());
        let authority = ServingAuthority::fixture_under(super::binding::session_at(3, 2));
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        if standing {
            let mut registry = registry.borrow_mut();
            registry.entries.push(Registrant {
                cntlid: 10,
                holder: true,
                pair: own(),
            });
            registry.rtype = 2;
        }
        ticks(&mut volume, &control, 32);
        let registry = registry.borrow();
        assert_eq!(registry.log[..3], gate_log(), "standing {standing}");
        assert_eq!(registry.admissions, [(3, false)], "standing {standing}");
        let held: Vec<_> = (registry.entries.iter())
            .map(|entry| (entry.pair, entry.holder))
            .collect();
        assert_eq!(held, [(own(), true)], "standing {standing}");
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Unformatted);
    }
}

/// A host can name a disk's node otherwise behind a reset. The cycle's state directory then admits the start
/// of the same volume under the new name, `fill` and `check` read the identity record under it, and the
/// check of the held cycle passes.
#[test]
fn a_held_cycle_whose_node_took_another_name_behind_the_reset_admits_its_start_and_passes_its_check()
 {
    let mut stood = interrupted();
    stood.exercise.base.device = "/dev/nvme0n1".into();
    let base = stood.exercise.base.clone();
    let moved = super::record::identity(&base, "vol0simulated", "nvme0n1");
    let admitted = super::measure::admitted(stood.dir(), &moved, super::record::Binding::Bind);
    assert_eq!(admitted, Ok(()), "the start's admission under the new name");
    let serial = super::exercise::serial_held(stood.dir(), &base);
    assert_eq!(serial, Ok("vol0simulated".to_owned()));
    stood.start(2, B2, &opened(Opened::Cold, LATER));
    let mut mem = Mem(HashMap::new());
    assert_eq!(verdict(&stood, Some(&mut mem)), (true, "Open".to_owned()));
}

fn verdict_on(stood: &Stood, boot: Option<&str>, mem: Option<&mut Mem>) -> (bool, String) {
    let (exit, result) = checked_on(stood, boot, mem);
    let result = result.unwrap_or_else(|| panic!("exit {exit} and no RESULT"));
    assert_eq!(exit, 0);
    let code = result["reason_code"].as_str().unwrap().to_owned();
    (result["ok"].as_bool().unwrap(), code)
}

/// The check holds the interrupted start's boot against the boot id it read of its own host, and the judged
/// start's boot to that reading. A reading it lacks fails the rule.
#[test]
fn the_check_holds_the_interrupted_boot_against_the_boot_it_reads_of_its_host() {
    let failed = (false, "check:same-boot".to_owned());
    for boot in [None, Some(""), Some(B1), Some(B3)] {
        let stood = interrupted();
        stood.start(2, B2, &opened(Opened::Cold, LATER));
        let verdict = verdict_on(&stood, boot, Some(&mut Mem(HashMap::new())));
        assert_eq!(verdict, failed, "the check reads {boot:?} of its host");
    }
    let stood = interrupted();
    stood.start(2, B1, &opened(Opened::Cold, LATER));
    let verdict = verdict_on(&stood, Some(B1), Some(&mut Mem(HashMap::new())));
    assert_eq!(verdict, failed, "the host kept its boot");
}

#[test]
fn a_hold_record_of_another_key_or_version_than_the_patterns_held_act_fails_the_check() {
    let (_, act) = holds::held_act(&pattern()).unwrap();
    let edits: [fn(&mut holds::Record); 2] =
        [|record| record.key += 1, |record| record.version = 1];
    for edit in edits {
        let stood = interrupted();
        stood.start(2, B2, &opened(Opened::Cold, LATER));
        let mut record = stood.record("data-sent", act);
        edit(&mut record);
        std::fs::write(stood.dir().join("cell-hold.1"), record.line()).unwrap();
        let verdict = verdict(&stood, Some(&mut Mem(HashMap::new())));
        assert_eq!(verdict, (false, "check:hold-record".to_owned()));
    }
}

#[test]
fn the_reader_of_the_hold_record_syncs_its_directory_ahead_of_the_line_and_waits_for_its_gate() {
    let stood = interrupted();
    let (_, act) = holds::held_act(&pattern()).unwrap();
    let expected = holds::Record {
        at_us: None,
        ..stood.record("data-sent", act)
    };
    let (done, shut, open) = (
        AtomicBool::new(true),
        AtomicBool::new(false),
        AtomicBool::new(true),
    );
    let out = Out::default();
    let printed = out.clone();
    let synced = std::sync::atomic::AtomicUsize::new(0);
    let state = stood.dir().to_owned();
    let sync = |dir: &Path| {
        assert_eq!(dir, state);
        assert_eq!(printed.text(), "", "the sync runs ahead of the line");
        synced.fetch_add(1, Ordering::Relaxed);
        Ok(())
    };
    let refused = |_: &Path| Err(std::io::ErrorKind::Other.into());
    let read = |gate, sync: &(dyn Fn(&Path) -> std::io::Result<()> + Sync)| {
        holds::watched(
            stood.dir(),
            &expected,
            (&done, gate),
            sync,
            &mut out.clone(),
        )
    };
    let unsynced = read(None, &refused).unwrap_err();
    assert!(
        unsynced.starts_with("cell-hold.1: its directory: "),
        "{unsynced}"
    );
    assert_eq!(
        read(Some(&shut), &sync),
        Ok(false),
        "a shut gate holds the line back"
    );
    assert_eq!(
        (out.text().as_str(), synced.load(Ordering::Relaxed)),
        ("", 0)
    );
    assert_eq!(read(Some(&open), &sync), Ok(true));
    assert_eq!(
        (out.text().as_str(), synced.load(Ordering::Relaxed)),
        ("\nINSTANT data-sent\n", 1)
    );
}

/// A reply that the server queued for the held fill and dropped with its connection is not written. The
/// write of a later reply then stands no hold.
#[test]
fn a_reply_dropped_with_its_connection_ends_the_arming() {
    let stood = Stood::new();
    let parked = Rc::new(Cell::new(0));
    let counted = Rc::clone(&parked);
    let _installed = holds::installed(
        (Instant::Acked, script(3)[2]),
        (&stood.exercise.base, 1),
        Box::new(|| None),
        Box::new(move |_| counted.set(counted.get() + 1)),
    );
    holds::asked(1, script(3)[1]);
    holds::answered(Some(1), Outcome::Acked, Some(116));
    holds::written();
    holds::asked(2, script(3)[2]);
    holds::answered(Some(2), Outcome::Acked, Some(116));
    holds::left();
    holds::written();
    assert_eq!(parked.get(), 0);
    assert_eq!(holds::Record::read(stood.dir(), 1), Ok(None));
}

#[test]
fn fill_and_check_refuse_an_open_record_that_stands_and_does_not_read() {
    let stood = Stood::new();
    let word = words(&[("INSTANT", "acked")]);
    std::fs::write(stood.dir().join("cell-open.1"), "{\"form\":1}\n").unwrap();
    assert!(holds::filled_ahead(&word, &stood.exercise).is_err());
    assert!(holds::checked_ahead(&word, &stood.exercise).is_err());
    assert_eq!(holds::filled_ahead(&words(&[]), &stood.exercise), Ok(None));
    std::fs::remove_file(stood.dir().join("cell-open.1")).unwrap();
    assert_eq!(
        holds::filled_ahead(&word, &stood.exercise),
        Ok(None),
        "no open record"
    );
    assert_eq!(
        holds::checked_ahead(&word, &stood.exercise),
        Ok(None),
        "no open record"
    );
}

#[test]
fn an_owner_refuses_an_earlier_hold_record_that_does_not_read_and_a_staging_entry_at_its_own() {
    let word = [("INSTANT", "data-sent")];
    let stood = interrupted();
    std::fs::write(stood.dir().join("cell-hold.1"), "{}\n").unwrap();
    assert_eq!(
        arming(&stood, &word, 2),
        Err("cell-hold.1 is no hold record".to_owned())
    );
    let (_, act) = holds::held_act(&pattern()).unwrap();
    let mut other = stood.record("data-sent", act);
    other.run = "other".to_owned();
    std::fs::write(stood.dir().join("cell-hold.1"), other.line()).unwrap();
    let refused = "cell-hold.1 is no hold record of this run, cycle and start".to_owned();
    assert_eq!(arming(&stood, &word, 2), Err(refused));
    let stood = Stood::new();
    std::fs::write(stood.dir().join("cell-hold.1.tmp"), "").unwrap();
    let refused = "cell-hold.1.tmp stands, and the hold's record could not be lodged".to_owned();
    assert_eq!(arming(&stood, &word, 1), Err(refused));
}

/// A call that unwinds at the held act unwinds out of the fill: the reader of the hold record ends with the
/// fill's scope.
#[test]
fn a_held_act_whose_call_unwinds_ends_the_reader_of_the_hold_record() {
    struct Unwinding(usize, usize);
    impl Call for Unwinding {
        fn call(&mut self, _: Request) -> Result<Reply, String> {
            self.0 += 1;
            if self.0 - 1 == self.1 {
                std::panic::resume_unwind(Box::new("the held act's call unwinds"));
            }
            Ok(Reply {
                session: OWN,
                replied: Replied::Acked,
            })
        }
    }
    let stood = Stood::new();
    let (at, _) = holds::held_act(&pattern()).unwrap();
    let (mut out, var) = (Out::default(), words(&[("INSTANT", "data-sent")]));
    let mut clock = out.clock();
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(Unwinding(0, at));
    let filled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        holds::filled(
            &var,
            (&stood.exercise, euid()),
            connect,
            (&mut out, &mut clock),
        )
    }));
    let payload = filled.unwrap_err();
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"the held act's call unwinds")
    );
}

/// Drops the ledger's last row, or with `whole` false removes the ledger.
fn ledger_cut(stood: &Stood, whole: bool) {
    let path = stood.dir().join(LEDGER);
    if !whole {
        return std::fs::remove_file(path).unwrap();
    }
    let text = std::fs::read_to_string(&path).unwrap();
    let rows: Vec<&str> = text.lines().collect();
    let kept = rows[..rows.len() - 1].join("\n") + "\n";
    std::fs::write(path, kept).unwrap();
}

/// A cycle whose first start the owner held at `acked`: the ledger holds the held fill's row.
fn interrupted_at_acked() -> Stood {
    let lodged = |stood: &Stood, act| Some(stood.record("acked", act).line());
    let (exit, out, _, stood) = filled("acked", lodged, Ok(Replied::Acked));
    assert_eq!((exit, out.as_str()), (1, "\nINSTANT acked\n"));
    stood
}

fn verdict_under<C: Call>(stood: &Stood, word: &str, mem: C) -> (bool, String) {
    let seen = Seen {
        boot: Some(B2.to_owned()),
        host_time: true,
    };
    let listening = |_: &Path| -> Result<bool, String> { Ok(true) };
    let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(mem);
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let var = words(&[("INSTANT", word)]);
    let seams = (listening, connect);
    let instant = Instant::parse(word).unwrap();
    let exercise = stood.exercise.clone();
    let exit = holds::held_check(
        &var,
        exercise,
        (euid(), &seen),
        seams,
        &mut clock,
        &mut out,
        instant,
    );
    let out = String::from_utf8(out).unwrap();
    let line = out.lines().find_map(|line| line.strip_prefix("RESULT "));
    let result: Value =
        serde_json::from_str(line.unwrap_or_else(|| panic!("exit {exit}"))).unwrap();
    let code = result["reason_code"].as_str().unwrap().to_owned();
    (result["ok"].as_bool().unwrap(), code)
}

/// The ledger, as it stood ahead of the check's refills, holds the rows of the acts ahead of the held one,
/// and the held fill's row under `acked` alone. A shorter, an absent or a longer ledger fails the check.
#[test]
fn the_check_holds_the_ledger_to_the_patterns_rows_ahead_of_the_held_act() {
    let failed = (false, "check:held-ledger".to_owned());
    for whole in [true, false] {
        let stood = interrupted();
        stood.start(2, B2, &opened(Opened::Cold, LATER));
        ledger_cut(&stood, whole);
        let verdict = verdict(&stood, Some(&mut Mem(HashMap::new())));
        assert_eq!(
            verdict, failed,
            "a ledger cut short, or removed with {whole}"
        );
    }
    let stood = interrupted_at_acked();
    stood.start(2, B2, &opened(Opened::Cold, LATER));
    let passed = verdict_under(&stood, "acked", &mut Mem(HashMap::new()));
    assert_eq!(
        passed,
        (true, "Open".to_owned()),
        "the held fill's row under acked"
    );
    let stood = interrupted_at_acked();
    stood.start(2, B2, &opened(Opened::Cold, LATER));
    ledger_cut(&stood, true);
    let unrowed = verdict_under(&stood, "acked", &mut Mem(HashMap::new()));
    assert_eq!(unrowed, failed, "no row of the held fill under acked");
    let stood = interrupted_at_acked();
    let (_, act) = holds::held_act(&pattern()).unwrap();
    let relodged = stood.record("data-sent", act).line();
    std::fs::write(stood.dir().join("cell-hold.1"), relodged).unwrap();
    stood.start(2, B2, &opened(Opened::Cold, LATER));
    let rowed = verdict(&stood, Some(&mut Mem(HashMap::new())));
    assert_eq!(rowed, failed, "a row of the held fill under data-sent");
}

#[test]
fn the_held_checks_report_names_what_it_judged() {
    let stood = interrupted();
    stood.start(2, B2, &opened(Opened::Cold, LATER));
    assert!(verdict(&stood, Some(&mut Mem(HashMap::new()))).0);
    let report = state::read(stood.dir(), "cell-check.2").unwrap().unwrap();
    let report: Value = serde_json::from_str(report.trim_end()).unwrap();
    let (_, act) = holds::held_act(&pattern()).unwrap();
    let hold = serde_json::json!({
        "instant": "data-sent",
        "interrupted": 1,
        "interrupted_boot_id": B1,
        "judged_boot_id": B2,
        "boot_id": B2,
        "key": act.key,
        "version": 2,
    });
    assert_eq!(report["hold"], hold);
}

#[test]
fn a_start_that_failed_ahead_of_its_open_stands_between_the_held_start_and_a_passing_check() {
    for refused in [false, true] {
        let stood = interrupted();
        let base = &stood.exercise.base;
        match refused {
            true => stood.start(2, B2, &opened(Opened::Refused, LATER)),
            false => {
                let clocks = (1_000_000, None, None);
                stood.put("start", 2, &start_record(base, 2, B2, clocks, true));
            }
        }
        stood.start(3, B2, &opened(Opened::Cold, LATER));
        let mut mem = Mem(HashMap::new());
        let verdict = verdict(&stood, Some(&mut mem));
        assert_eq!(verdict, (true, "Open".to_owned()), "{refused}");
        let report = state::read(stood.dir(), "cell-check.3").unwrap().unwrap();
        let report: Value = serde_json::from_str(report.trim_end()).unwrap();
        let read = &report["hold"];
        let judged = (&read["interrupted"], &read["interrupted_boot_id"]);
        assert_eq!(judged, (&Value::from(1), &Value::from(B1)), "{refused}");
    }
}

#[test]
fn a_tenure_between_the_held_start_and_the_judged_one_fails_the_check() {
    for opened_between in [true, false] {
        let stood = interrupted();
        let base = &stood.exercise.base;
        match opened_between {
            true => stood.start(2, B2, &opened(Opened::Cold, LATER)),
            false => {
                let clocks = (1_000_000, None, None);
                stood.put("start", 2, &start_record(base, 2, B2, clocks, true));
                stood.put("tenure", 2, &tenure_record(base, 2));
            }
        }
        stood.start(3, B2, &opened(Opened::Cold, LATER + 2));
        let mut mem = Mem(HashMap::new());
        let verdict = verdict_under(&stood, "data-sent", Under(&mut mem, LATER + 2));
        let failed = (false, "check:hold-record".to_owned());
        assert_eq!(verdict, failed, "{opened_between}");
    }
}

#[test]
fn a_refused_open_between_the_two_that_names_a_session_or_the_code_publication_fails_the_check() {
    let sessioned = OpenRecord {
        reason_code: "Replay".to_owned(),
        generation: Some(LATER >> 32),
        session: Some(LATER),
        ..opened(Opened::Refused, LATER)
    };
    for between in [sessioned, super::commands::refusal("publication")] {
        let stood = interrupted();
        stood.start(2, B2, &between);
        stood.start(3, B2, &opened(Opened::Cold, LATER + 2));
        let mut mem = Mem(HashMap::new());
        let verdict = verdict_under(&stood, "data-sent", Under(&mut mem, LATER + 2));
        let failed = (false, "check:hold-record".to_owned());
        assert_eq!(verdict, failed, "{}", between.reason_code);
    }
}

/// A check that lost its word must not pass by the cell's own rules. Behind a fixture owner's open record
/// and under the event arm, a check with no word is refused where the cycle holds a hold record.
#[test]
fn a_check_with_no_word_is_refused_where_the_cycle_holds_a_hold_record() {
    let unnamed = "KESTRIKE_CELL_INSTANT: the cycle holds a hold record, and the check's words arm no instant";
    let stood = interrupted();
    stood.start(2, B2, &opened(Opened::Cold, LATER));
    let ahead = |pairs: &[(&str, &str)]| holds::checked_ahead(&words(pairs), &stood.exercise);
    assert_eq!(ahead(&[]), Err(unnamed.to_owned()));
    assert_eq!(ahead(&[("ARM", "event")]), Err(unnamed.to_owned()));
    let control = [("INSTANT", "data-sent"), ("ARM", "control")];
    assert_eq!(ahead(&[("ARM", "control")]), Err(unnamed.to_owned()));
    assert_eq!(ahead(&control), Err(unnamed.to_owned()));
    assert_eq!(
        ahead(&[("INSTANT", "data-sent")]),
        Ok(Some(Instant::DataSent))
    );
    let (open, _) = super::exercise::opening(stood.dir(), 2, &stood.exercise.base)
        .unwrap()
        .unwrap();
    let plainly = |pairs: &[(&str, &str)]| holds::plainly(&words(pairs), &stood.exercise, &open);
    assert_eq!(plainly(&[]), Err(unnamed.to_owned()));
    assert!(
        plainly(&[("INSTANT", "data-sent")]).is_err(),
        "the judged open asks the held check"
    );
    assert_eq!(plainly(&[("ARM", "control")]), Err(unnamed.to_owned()));
    assert_eq!(plainly(&control), Err(unnamed.to_owned()));
    let unheld = Stood::new();
    for pairs in [&[][..], &[("ARM", "control")], &control] {
        let ahead = holds::checked_ahead(&words(pairs), &unheld.exercise);
        assert_eq!(ahead, Ok(None), "{pairs:?}");
    }
}

/// Under `acked` the line waits for the held fill's row. Where that row's sync fails, the fill prints no
/// line and the ledger holds no row of the held act.
#[test]
fn under_acked_a_failed_sync_of_the_held_fills_row_prints_no_instant() {
    struct Unsynced(Holder);
    impl Call for &mut Unsynced {
        fn call(&mut self, request: Request) -> Result<Reply, String> {
            let held = self.0.asked == self.0.at;
            let reply = (&mut self.0).call(request);
            if held {
                super::ledger::FAILED_SYNCS.set(1);
            }
            reply
        }
    }
    let stood = Stood::new();
    let (at, act) = holds::held_act(&pattern()).unwrap();
    let mut owner = Unsynced(Holder {
        dir: stood.dir().to_owned(),
        at,
        record: Some(stood.record("acked", act).line()),
        answer: Ok(Replied::Acked),
        asked: 0,
    });
    let (mut out, var) = (Out::default(), words(&[("INSTANT", "acked")]));
    let mut clock = out.clock();
    let shown = out.clone();
    let owner = &mut owner;
    let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(owner);
    let exit = holds::filled(
        &var,
        (&stood.exercise, euid()),
        connect,
        (&mut out, &mut clock),
    );
    assert_eq!(
        super::ledger::FAILED_SYNCS.get(),
        0,
        "the held row's sync failed"
    );
    assert_eq!((exit, shown.text().as_str()), (1, ""));
    assert_eq!(stood.rows(), ahead_of_the_held_act());
}

/// An owner behind an earlier start's hold record refuses a medium whose roots read unformatted: a format
/// there would hand the check an empty cache that reads as a cold open. With no such record the harness
/// formats the blank medium and opens cold. The mark follows the record: an owner whose words name no instant,
/// or name the control arm, refuses the same medium.
#[test]
fn an_owner_behind_an_earlier_starts_hold_record_refuses_an_unformatted_medium() {
    let opened_on_a_blank_medium = || {
        let (scratch, arena) = (state_scratch(), shape().arena(TestPlatform::heap(4096)));
        let mut rig = Sim::new(&arena, shape().bytes);
        let storages = Storages::default();
        let (record, tenure) = open(
            &mut rig,
            scratch.path(),
            &shape(),
            &storages,
            &mut || Ok(()),
        );
        if let Some(tenure) = tenure {
            stop(&mut rig, tenure).unwrap();
        }
        (record.open, record.reason_code)
    };
    assert!(holds::formats());
    assert_eq!(opened_on_a_blank_medium().0, Opened::Cold);
    let loaded = sha256_of(include_bytes!("fixtures/workload.json"));
    let control = ("ARM", "control");
    let word = ("INSTANT", "data-sent");
    for pairs in [&[word][..], &[], &[control], &[word, control]] {
        let stood = interrupted();
        let armed = holds::arm(&words(pairs), &stood.exercise, (2, &loaded)).unwrap();
        assert!(matches!(armed, Some(holds::Armed::Behind(_))), "{pairs:?}");
        assert!(!holds::formats(), "{pairs:?}");
        let refused = (Opened::Refused, "Unformatted".to_owned());
        assert_eq!(opened_on_a_blank_medium(), refused, "{pairs:?}");
        drop(armed);
        assert!(holds::formats());
    }
    assert_eq!(opened_on_a_blank_medium().0, Opened::Cold);
}

/// The unit's park returns only with the process's end, also behind an unpark of its thread.
#[test]
fn the_units_park_does_not_return_behind_an_unpark() {
    let stood = Stood::new();
    let (_, act) = holds::held_act(&pattern()).unwrap();
    let standing = Standing {
        record: stood.record("acked", act),
        lodged: true,
        owed: None,
    };
    let returned = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&returned);
    let parked = std::thread::spawn(move || {
        let mut park = holds::parked();
        park(&standing);
        flag.store(true, Ordering::Release);
    });
    for _ in 0..20 {
        parked.thread().unpark();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!parked.is_finished() && !returned.load(Ordering::Acquire));
}

/// A held fill holds the state directory it admitted. Where the directory's path names another directory
/// behind the fill's connection, the fill reads the hold record, writes its ledger and syncs in the one it
/// admitted, and the path's new directory stays empty.
#[test]
fn a_held_fill_keeps_the_state_directory_it_admitted_where_its_path_names_another_later() {
    let stood = Stood::new();
    let (at, act) = holds::held_act(&pattern()).unwrap();
    let aside = stood.scratch.path().join("aside");
    let mut holder = Holder {
        dir: aside.clone(),
        at,
        record: Some(stood.record("data-sent", act).line()),
        answer: Err(UNANSWERED.to_owned()),
        asked: 0,
    };
    let (mut out, var) = (Out::default(), words(&[("INSTANT", "data-sent")]));
    let mut clock = out.clock();
    let shown = out.clone();
    let (holder, state) = (&mut holder, stood.dir().to_owned());
    let connect = move |_: &Exercise, _: &Pattern, _: &Opening| {
        std::fs::rename(&state, &aside).unwrap();
        std::fs::create_dir(&state).unwrap();
        std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
        Ok::<_, String>(holder)
    };
    let exit = holds::filled(
        &var,
        (&stood.exercise, euid()),
        connect,
        (&mut out, &mut clock),
    );
    assert_eq!((exit, shown.text().as_str()), (1, "\nINSTANT data-sent\n"));
    let entries = std::fs::read_dir(stood.dir()).unwrap().count();
    assert_eq!(
        entries, 0,
        "the fill wrote in the directory it admitted alone"
    );
}

/// A start record's boot id that has another form than the kernel's is no reading: the check fails
/// `check:same-boot` for it on either start and for such a reading of its own host.
#[test]
fn the_check_takes_no_text_of_another_form_than_a_boot_ids_as_a_boot() {
    let failed = (false, "check:same-boot".to_owned());
    for (before, judged, now) in [("b1", B2, B2), (B1, "b2", "b2"), (B1, B2, "b2")] {
        let stood = interrupted();
        let base = stood.exercise.base.clone();
        let clocks = (1_000_000, None, None);
        stood.put("start", 1, &start_record(&base, 1, before, clocks, true));
        stood.start(2, judged, &opened(Opened::Cold, LATER));
        let verdict = verdict_on(&stood, Some(now), Some(&mut Mem(HashMap::new())));
        assert_eq!(verdict, failed, "{before} {judged} {now}");
    }
}

/// `Counting` counts the requests a check sends.
struct Counting<'c>(&'c mut Mem, &'c Cell<usize>);

impl Call for Counting<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.1.set(self.1.get() + 1);
        (&mut *self.0).call(request)
    }
}

/// The held check reads the instant for the open the cell's check connects under and refuses the connection
/// where that reading differs from the instant the check chose. It exits 1 with no line and no report,
/// sends no request and adds no row.
#[test]
fn a_held_check_whose_judged_open_reads_another_instant_sends_no_request_and_adds_no_row() {
    let stood = interrupted();
    stood.start(2, B2, &opened(Opened::Cold, LATER));
    let rows = stood.rows();
    let seen = Seen {
        boot: Some(B2.to_owned()),
        host_time: true,
    };
    let (mut mem, asked) = (Mem(HashMap::new()), Cell::new(0));
    let counting = Counting(&mut mem, &asked);
    let listening = |_: &Path| -> Result<bool, String> { Ok(true) };
    let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(counting);
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let var = words(&[("INSTANT", "published")]);
    let seams = (listening, connect);
    let exercise = stood.exercise.clone();
    let chosen = Instant::DataSent;
    let exit = holds::held_check(
        &var,
        exercise,
        (euid(), &seen),
        seams,
        &mut clock,
        &mut out,
        chosen,
    );
    assert_eq!((exit, out.len(), asked.get()), (1, 0, 0));
    assert_eq!(stood.rows(), rows);
    assert!(!stood.dir().join("cell-check.2").exists());
}

/// A held cycle is checked once. A second check exits 2 ahead of its connection, and the first check's
/// report and the ledger stand as they stood.
#[test]
fn a_second_check_of_a_held_cycle_exits_2_and_leaves_the_first_report() {
    let stood = interrupted();
    stood.start(2, B2, &opened(Opened::Cold, LATER));
    let mut mem = Mem(HashMap::new());
    assert_eq!(verdict(&stood, Some(&mut mem)), (true, "Open".to_owned()));
    let report = state::read(stood.dir(), "cell-check.2").unwrap();
    let rows = stood.rows();
    let (exit, result) = checked_on(&stood, Some(B2), None);
    assert_eq!((exit, result), (2, None));
    assert_eq!(state::read(stood.dir(), "cell-check.2").unwrap(), report);
    assert_eq!(stood.rows(), rows);
}

#[test]
fn a_check_whose_reports_name_is_taken_behind_its_connection_exits_1_and_leaves_the_entry() {
    let stood = interrupted();
    stood.start(2, B2, &opened(Opened::Cold, LATER));
    let seen = Seen {
        boot: Some(B2.to_owned()),
        host_time: true,
    };
    let mut mem = Mem(HashMap::new());
    let mem = &mut mem;
    let taken = stood.dir().join("cell-check.2");
    let listening = |_: &Path| -> Result<bool, String> { Ok(true) };
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| {
        std::fs::write(&taken, "another entry\n").unwrap();
        Ok::<_, String>(mem)
    };
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let exit = holds::held_check(
        &words(&[("INSTANT", "data-sent")]),
        stood.exercise.clone(),
        (euid(), &seen),
        (listening, connect),
        &mut clock,
        &mut out,
        Instant::DataSent,
    );
    assert_eq!((exit, String::from_utf8(out).unwrap()), (1, String::new()));
    let entry = std::fs::read_to_string(&taken).unwrap();
    assert_eq!(entry, "another entry\n");
}

/// `Under` answers as its owner does, under another session.
struct Under<'m>(&'m mut Mem, u64);

impl Call for Under<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = (&mut *self.0).call(request)?;
        Ok(Reply {
            session: self.1,
            ..reply
        })
    }
}

/// Every row ahead of the check's refills carries the session of the interrupted start's open record. Here
/// start 1 wrote the rows under its session, and start 2, under a later session, holds the hold record and
/// is the interrupted one: the rows are of an activated session and of the pattern's acts, and the check
/// reads `check:held-ledger`.
#[test]
fn the_check_holds_each_row_ahead_of_its_refills_to_the_interrupted_opens_session() {
    let stood = interrupted();
    let (_, act) = holds::held_act(&pattern()).unwrap();
    stood.start(2, B1, &opened(Opened::Cold, LATER));
    let record = holds::Record {
        ordinal: 2,
        ..stood.record("data-sent", act)
    };
    std::fs::write(stood.dir().join("cell-hold.2"), record.line()).unwrap();
    stood.start(3, B2, &opened(Opened::Cold, LATER + 2));
    let mut mem = Mem(HashMap::new());
    let verdict = verdict_under(&stood, "data-sent", Under(&mut mem, LATER + 2));
    assert_eq!(verdict, (false, "check:held-ledger".to_owned()));
}

/// Runs the check command over a held cycle whose interrupted start names `interrupted_boot`, under `word`
/// where one is given. It returns the exit and what `RESULT` states.
fn check_command(interrupted_boot: &str, word: Option<&str>) -> (i32, Option<(bool, String)>) {
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
    let stood = interrupted();
    let base = stood.exercise.base.clone();
    let clocks = (1_000_000, None, None);
    let started = start_record(&base, 1, interrupted_boot, clocks, true);
    stood.put("start", 1, &started);
    stood.start(2, boot.trim(), &opened(Opened::Cold, LATER));
    let mut pairs = vec![
        ("RUN", base.run.clone()),
        ("CYCLE", base.cycle.to_string()),
        ("DEVICE", "/dev/nvme1n1".to_owned()),
        ("BYTES", base.bytes.to_string()),
        ("STATE", base.state.to_str().unwrap().to_owned()),
        ("LIMIT_S", "60".to_owned()),
        ("WC_MANIFEST", "/etc/kestrike/wc.json".to_owned()),
        (
            "WORKLOAD",
            stood.exercise.workload.to_str().unwrap().to_owned(),
        ),
        ("SEED", SEED.to_string()),
        ("KEYS", KEYS.to_string()),
    ];
    pairs.extend(word.map(|word| ("INSTANT", word.to_owned())));
    let pairs: Vec<(&str, &str)> = (pairs.iter())
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    let var = words(&pairs);
    let mut mem = Mem(HashMap::new());
    let mem = &mut mem;
    let listening = |_: &Path| -> Result<bool, String> { Ok(true) };
    let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(mem);
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let host = Host::system();
    let caller = (euid(), (0, &host));
    let seams = (listening, connect);
    let exit = super::commands::check_as(&var, caller, seams, &mut clock, &mut out);
    let out = String::from_utf8(out).unwrap();
    let result = out.lines().find_map(|line| line.strip_prefix("RESULT "));
    let result = result.map(|line| {
        let result: Value = serde_json::from_str(line).unwrap();
        let code = result["reason_code"].as_str().unwrap().to_owned();
        (result["ok"].as_bool().unwrap(), code)
    });
    (exit, result)
}

/// The check through its command: two starts on one boot read `check:same-boot`, the same cycle with the
/// interrupted start on another boot passes, and with no word the command exits 2 and prints no `RESULT`.
#[test]
fn the_check_command_judges_the_boots_under_a_word_and_refuses_a_held_cycle_with_none() {
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
    let same = check_command(boot.trim(), Some("data-sent"));
    assert_eq!(same, (0, Some((false, "check:same-boot".to_owned()))));
    let apart = check_command(B1, Some("data-sent"));
    assert_eq!(apart, (0, Some((true, "Open".to_owned()))));
    assert_eq!(check_command(B1, None), (2, None));
}

/// An operation table whose requests stay pending, or with `true` end at once acknowledged.
struct Table(bool);

impl Ops for Table {
    fn start(&mut self, _: u64, _: Request) -> Option<Outcome> {
        self.0.then_some(Outcome::Acked)
    }

    fn settle(&mut self, _: &mut Vec<(u64, Outcome)>) {}
}

/// The server's hang-up ends the arming. The held fill's asker leaves with the reply queued, the server's
/// write to it fails, and the whole reply the server writes to the next asker, a probe of another run that
/// starts no operation, stands no `acked`.
#[test]
fn a_server_whose_held_fills_asker_left_stands_no_acked_behind_the_next_reply() {
    let stood = Stood::new();
    let base = stood.exercise.base.clone();
    let parked = Rc::new(Cell::new(0));
    let counted = Rc::clone(&parked);
    let plan = script(3);
    let _installed = holds::installed(
        (Instant::Acked, plan[2]),
        (&base, 1),
        Box::new(|| None),
        Box::new(move |_| counted.set(counted.get() + 1)),
    );
    let mut server = Server::bind(stood.dir(), Desk::new(&base.run, base.cycle, OWN)).unwrap();
    let turns = |server: &mut Server, table: &mut Table| {
        for _ in 0..16 {
            server.turn(table).unwrap();
        }
    };
    let sent = |client: &mut UnixStream, id: u64, request: Request| {
        let line = request_line(id, &base.run, base.cycle, request);
        client.write_all(line.as_bytes()).unwrap();
    };
    let mut first = UnixStream::connect(stood.dir().join(SOCKET)).unwrap();
    sent(&mut first, 0, plan[1]);
    turns(&mut server, &mut Table(false));
    server.ended(Outcome::Acked, None, None);
    turns(&mut server, &mut Table(false));
    sent(&mut first, 1, plan[2]);
    turns(&mut server, &mut Table(false));
    drop(first);
    server.ended(Outcome::Acked, None, None);
    turns(&mut server, &mut Table(false));
    let mut second = UnixStream::connect(stood.dir().join(SOCKET)).unwrap();
    let probe = request_line(0, "another-run", base.cycle, plan[0]);
    second.write_all(probe.as_bytes()).unwrap();
    turns(&mut server, &mut Table(true));
    let mut reply = String::new();
    second.set_nonblocking(true).unwrap();
    let _ = second.read_to_string(&mut reply);
    assert!(
        reply.ends_with('\n'),
        "the next asker's reply is written whole: {reply:?}"
    );
    assert_eq!(parked.get(), 0);
    assert_eq!(holds::Record::read(stood.dir(), 1), Ok(None));
}

/// The fill gives its reader the state directory's own sync. At the held act the directory loses its read
/// permission and then takes the owner's record, so the directory's sync fails at its open: the fill prints
/// no line and exits 1.
#[test]
fn a_held_fill_whose_state_directory_does_not_sync_prints_no_instant() {
    struct Shut(Holder, String);
    impl Call for &mut Shut {
        fn call(&mut self, request: Request) -> Result<Reply, String> {
            if self.0.asked == self.0.at {
                let shut = Permissions::from_mode(0o300);
                std::fs::set_permissions(&self.0.dir, shut).unwrap();
                std::fs::write(self.0.dir.join("cell-hold.1"), &self.1).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            (&mut self.0).call(request)
        }
    }
    let stood = Stood::new();
    let (at, act) = holds::held_act(&pattern()).unwrap();
    let holder = Holder {
        dir: stood.dir().to_owned(),
        at,
        record: None,
        answer: Err(UNANSWERED.to_owned()),
        asked: 0,
    };
    let mut owner = Shut(holder, stood.record("data-sent", act).line());
    let (mut out, var) = (Out::default(), words(&[("INSTANT", "data-sent")]));
    let mut clock = out.clock();
    let shown = out.clone();
    let owner = &mut owner;
    let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(owner);
    let exit = holds::filled(
        &var,
        (&stood.exercise, euid()),
        connect,
        (&mut out, &mut clock),
    );
    let opens = std::fs::File::open(stood.dir()).is_ok();
    std::fs::set_permissions(stood.dir(), Permissions::from_mode(0o700)).unwrap();
    if opens {
        eprintln!("not run: this process opens a directory of mode 0o300");
        return;
    }
    assert_eq!((exit, shown.text().as_str()), (1, ""));
}
