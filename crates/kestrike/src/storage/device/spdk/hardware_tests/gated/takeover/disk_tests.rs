use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::{Exercise, record_name};
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::super::cell::state;
use super::super::commands_tests::based;
use super::super::crash::Timing;
use super::super::crash_tests::{Cycle, Device, fill, tagged, tenure_over, untouched};
use super::super::hold::Arming;
use super::super::instants::{DEFAULT_PACE_MS, DEFAULT_ROUNDS, Given, line};
use super::super::owner_tests::{Doubled, Run, rig, shape};
use super::super::reading_tests::By;
use super::block::{Block, Tag};
use super::commands::pending;
use super::disk::{Armed, Kept, Recorder};
use super::form::{EXTENTS, Form, UNIT};
use super::records::{ASK, Act, Ask, Of};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::storage::gate_fixture;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    BufferArena, CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange,
    DeviceStatus, Disk, DmaRange, Fenced, PoolKind, QuiesceStatus, RefusalReason,
    ReservationCommand, SubmitRefusal,
};

/// The first named extent under the fixture's 64 MiB, by hand: 67,108,864 less four units.
pub(super) const FIRST: u64 = 67_092_480;
pub(super) const SESSION: u64 = (1 << 32) | 2;
pub(super) const CONFLICT: DeviceStatus = DeviceStatus::Nvme(0x83 << 1);
pub(super) const LANDED: DeviceStatus = DeviceStatus::Nvme(0);

/// A driver that notes each command it takes and hands out the completions a case puts in `ready`. A write stands on
/// `medium` from its submit, and a read takes what stands there.
#[derive(Default)]
pub(super) struct Bare {
    pub(super) taken: Vec<(CommandToken, &'static str, u64, u32, usize)>,
    ready: VecDeque<Completion>,
    /// The content of each write it took, by its token.
    bytes: Vec<(CommandToken, Vec<u8>)>,
    pub(super) medium: BTreeMap<u64, Vec<u8>>,
    takes: Option<usize>,
    unwinds: bool,
    stops: bool,
}

#[derive(Clone, Default)]
pub(super) struct Handle(pub(super) Rc<RefCell<Bare>>);

impl Handle {
    fn take(
        &self,
        token: CommandToken,
        kind: &'static str,
        (start, memory): (u64, DmaRange),
    ) -> Result<(), SubmitRefusal> {
        let mut bare = self.0.borrow_mut();
        if bare.takes == Some(0) {
            let (reason, code) = (RefusalReason::QueueFull, None);
            return Err(SubmitRefusal { reason, code });
        }
        bare.takes = bare.takes.map(|left| left - 1);
        let command = (token, kind, start, memory.byte_len(), memory.offset());
        bare.taken.push(command);
        let unwinds = std::mem::take(&mut bare.unwinds);
        drop(bare);
        assert!(!unwinds, "the submit unwinds behind the device's take");
        Ok(())
    }

    pub(super) fn ends(&self, token: CommandToken, status: DeviceStatus) {
        self.0
            .borrow_mut()
            .ready
            .push_back(Completion { token, status });
    }

    /// The commands of the disk's own among those taken since `from`.
    pub(super) fn own(&self, from: usize) -> Vec<CommandToken> {
        let bare = self.0.borrow();
        let own = bare.taken[from..].iter().filter(|(token, ..)| own(*token));
        own.map(|(token, ..)| *token).collect()
    }
}

/// A command table issues tokens whose low 16 bits name a slot below its depth, 8 here.
pub(super) fn own(token: CommandToken) -> bool {
    token.raw() & 0xffff >= 8
}

// SAFETY: The driver accesses no memory but in `submit_read` and `submit_write`, inside the call, where the caller's
// contract keeps the range mapped, free of a writer and, for a read, of any other access; it reports each token
// once, as a case ends it.
unsafe impl Disk for Handle {
    fn geometry(&self) -> DeviceGeometry {
        DeviceGeometry {
            capacity: shape().bytes,
            max_transfer: 1 << 20,
            block_size: 4096,
            queue_depth: 12,
        }
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.take(token, "read", (device.start(), memory))?;
        let bare = self.0.borrow();
        if let Some(unit) = bare.medium.get(&device.start()) {
            let len = unit.len().min(memory.byte_len() as usize);
            // SAFETY: The caller keeps the mapped bytes free of every other access from this submit to its terminal,
            // and `len` is within both ranges.
            unsafe { std::ptr::copy_nonoverlapping(unit.as_ptr(), memory.addr().as_ptr(), len) };
        }
        Ok(())
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.take(token, "write", (device.start(), memory))?;
        let len = memory.byte_len() as usize;
        // SAFETY: The caller keeps the `len` mapped bytes free of a writer and of a live reference during the call.
        let bytes = unsafe { std::slice::from_raw_parts(memory.addr().as_ptr(), len) };
        let mut bare = self.0.borrow_mut();
        bare.medium.insert(device.start(), bytes.to_vec());
        bare.bytes.push((token, bytes.to_vec()));
        Ok(())
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        let kind = if command == (ReservationCommand::Report { not_before: 3 }) {
            "report"
        } else {
            "reservation"
        };
        self.take(token, kind, (0, memory))
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        let mut bare = self.0.borrow_mut();
        while let Some(completion) = bare.ready.front().copied() {
            if sink.push(completion).is_err() {
                return;
            }
            bare.ready.pop_front();
        }
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        match self.0.borrow().stops {
            true => QuiesceStatus::Stopped,
            false => QuiesceStatus::Pending,
        }
    }
}

thread_local! {
    pub(super) static STEPPED_US: Cell<u64> = const { Cell::new(0) };
}

/// A clock that each reading moves by the disk's period, so each pick looks for an ask and no case waits.
pub(super) fn stepped() -> Option<u64> {
    STEPPED_US.set(STEPPED_US.get() + 10_000);
    Some(STEPPED_US.get())
}

pub(super) fn armed(setup: &Setup, patience_us: u64) -> Armed {
    Armed {
        dir: setup.state.clone(),
        base: based(&setup.state),
        ordinal: 1,
        bound: shape().bytes,
        clock: stepped,
        patience_us,
    }
}

pub(super) fn asks(state: &Path, number: u64, act: Act) {
    let of = Of {
        form: FORM,
        run: RUN.to_owned(),
        cycle: CYCLE,
        ordinal: 1,
        session: SESSION,
        ask: number,
    };
    let ask = Ask { of, act };
    state::publish(state, &record_name(ASK, 1), line(&ask).as_bytes()).unwrap();
}

pub(super) fn picked(disk: &mut impl Disk, room: usize) -> Vec<Completion> {
    let mut out = Vec::with_capacity(room);
    disk.pick_completions(&mut CompletionSink::new(&mut out, room));
    out
}

pub(super) fn passed(disk: &mut impl Disk) {
    disk.admit_medium(&Fenced::assumed_for(gate_fixture::own()));
}

fn standing(setup: &Setup) -> Option<Value> {
    let text = state::read(&setup.state, &record_name("pending", 1)).unwrap();
    text.map(|text| serde_json::from_str(&text).unwrap())
}

fn block(extent: usize, sequence: u64) -> Vec<u8> {
    let block = Block {
        tag: Tag::Pending,
        session: SESSION,
        extent: extent as u64,
        sequence,
    };
    block.bytes()
}

#[test]
fn each_command_and_terminal_of_the_cache_passes_as_through_the_bare_driver_beside_the_disk_s_stream()
 {
    let statuses = [
        LANDED,
        CONFLICT,
        DeviceStatus::Kernel(4096),
        DeviceStatus::Kernel(-5),
        DeviceStatus::Nvme(0x281 << 1),
    ];
    for room in 1..=6 {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (bare, inner) = (Handle::default(), Handle::default());
        let mut disk = Recorder::new(
            inner.clone(),
            gate_fixture::own(),
            armed(&setup, 0),
            &arena,
            Kept::default(),
        );
        asks(&setup.state, 1, Act::Pending);
        passed(&mut disk);
        assert_eq!(picked(&mut disk, room), []);
        assert_eq!(inner.own(0).len(), EXTENTS);
        let buffer = arena.acquire(PoolKind::Maintenance).unwrap();
        let memory = buffer.range(4096).unwrap();
        let issued = |disk: &mut dyn Disk, at: u64| {
            let (token, range) = (
                CommandToken::from_raw((at << 16) | (at % 8)),
                DeviceRange::new(at * 4096, 4096).unwrap(),
            );
            let new = gate_fixture::own().key;
            let command = [
                ReservationCommand::Report { not_before: 3 },
                ReservationCommand::Register { new },
            ];
            // SAFETY: `buffer` outlives every command here, and the driver touches `memory` inside each call alone.
            let submitted = unsafe {
                match at % 4 {
                    0 => disk.submit_read(token, range, memory),
                    1 => disk.submit_write(token, range, memory),
                    kind => disk.submit_reservation(token, command[kind as usize - 2], memory),
                }
            };
            submitted.unwrap();
            token
        };
        let (mut through, mut plain) = (bare.clone(), disk);
        let mut from = 0;
        for round in 0..4_u64 {
            for at in round * 8..round * 8 + 8 {
                let status = statuses[at as usize % statuses.len()];
                bare.ends(issued(&mut through, at), status);
                let token = issued(&mut plain, at);
                for own in inner.own(from) {
                    inner.ends(own, LANDED);
                }
                from = inner.0.borrow().taken.len();
                inner.ends(token, status);
            }
            loop {
                let expected = picked(&mut through, room);
                assert_eq!(picked(&mut plain, room), expected, "a sink of {room}");
                if expected.is_empty() {
                    break;
                }
            }
        }
        let cache = |handle: &Handle| -> Vec<_> {
            let bare = handle.0.borrow();
            bare.taken
                .iter()
                .copied()
                .filter(|(token, ..)| !own(*token))
                .collect()
        };
        assert_eq!(cache(&inner), cache(&bare));
        assert_eq!(cache(&bare).len(), 32);
        assert!(inner.own(0).len() > 2 * EXTENTS, "the stream ran");
        inner.0.borrow_mut().stops = true;
        assert_eq!(plain.quiesce(), QuiesceStatus::Stopped);
        drop(plain.returned());
    }
}

#[test]
fn the_stream_keeps_one_write_out_for_each_named_extent_until_a_terminal_deposes() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let inner = Handle::default();
    let mut disk = Recorder::new(
        inner.clone(),
        gate_fixture::own(),
        armed(&setup, 0),
        &arena,
        Kept::default(),
    );
    asks(&setup.state, 1, Act::Pending);
    picked(&mut disk, 8);
    assert_eq!(inner.own(0), [], "no write ahead of the gate pass");
    passed(&mut disk);
    for (takes, out) in [(0, 0), (3, 3)] {
        inner.0.borrow_mut().takes = Some(takes);
        picked(&mut disk, 8);
        assert_eq!(
            (inner.own(0).len(), standing(&setup)),
            (out, None),
            "an extent with no write yet"
        );
    }
    inner.0.borrow_mut().takes = None;
    picked(&mut disk, 8);
    let tokens = inner.own(0);
    let placed: Vec<(u64, u32)> = (inner.0.borrow().taken.iter())
        .map(|(_, _, start, len, _)| (*start, *len))
        .collect();
    let units = [FIRST, FIRST + 4096, FIRST + 8192, FIRST + 12_288];
    assert_eq!(placed, units.map(|start| (start, 4096)));
    let written = |from: usize| -> Vec<Vec<u8>> {
        let bare = inner.0.borrow();
        bare.bytes[from..]
            .iter()
            .map(|(_, bytes)| bytes.clone())
            .collect()
    };
    let blocks = [(0, 1), (1, 2), (2, 3), (3, 4)].map(|(extent, at)| block(extent, at));
    assert_eq!(written(0), blocks);
    let ranges = units.map(|start| json!([start, start + 4096]));
    let of =
        json!({"form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "session": SESSION, "ask": 1});
    let mut record = of.clone();
    record["extents"] = json!(ranges);
    (record["first"], record["ended"]) = (json!(1), Value::Null);
    assert_eq!(standing(&setup), Some(record.clone()));
    let failed = DeviceStatus::Nvme(0x80 << 1);
    inner.ends(tokens[2], LANDED);
    inner.ends(tokens[1], failed);
    picked(&mut disk, 8);
    assert_eq!(
        inner.own(EXTENTS),
        [tokens[1], tokens[2]],
        "each ended extent's next write"
    );
    assert_eq!(written(EXTENTS), [block(1, 5), block(2, 6)]);
    inner.ends(tokens[0], CONFLICT);
    picked(&mut disk, 8);
    assert_eq!(
        inner.own(EXTENTS + 2),
        [],
        "no write behind a deposing status"
    );
    assert_eq!(
        standing(&setup),
        Some(record.clone()),
        "three writes are still out"
    );
    for token in &tokens[1..] {
        inner.ends(*token, CONFLICT);
    }
    picked(&mut disk, 8);
    record["ended"] = json!({
        "submitted": 6,
        "terminals": [
            {"status": {"nvme": 0}, "count": 1},
            {"status": {"nvme": 256}, "count": 1},
            {"status": {"nvme": 262}, "count": 4},
        ],
        "outstanding": 0,
    });
    assert_eq!(standing(&setup), Some(record));
    assert_eq!(inner.own(EXTENTS + 2), []);
}

/// A submit that unwinds can leave its write with the device. The extent then takes no further command, and its
/// buffer stays out of the pool, until that write's terminal, also behind a further ask. A disk that gave its
/// buffers up with the stream would submit a second write under the same token.
#[test]
fn an_extent_whose_submit_unwound_takes_no_command_until_its_write_ends() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let whole = free(&arena);
    let inner = Handle::default();
    let mut disk = Recorder::new(
        inner.clone(),
        gate_fixture::own(),
        armed(&setup, 0),
        &arena,
        Kept::default(),
    );
    asks(&setup.state, 1, Act::Pending);
    passed(&mut disk);
    inner.0.borrow_mut().unwinds = true;
    let unwound = std::panic::catch_unwind(AssertUnwindSafe(|| picked(&mut disk, 8)));
    assert!(unwound.is_err());
    let first = inner.own(0);
    picked(&mut disk, 8);
    asks(&setup.state, 2, Act::Pending);
    picked(&mut disk, 8);
    let out = inner.own(0);
    assert_eq!(
        (first.len(), out.len()),
        (1, EXTENTS),
        "one write an extent"
    );
    assert_eq!(out.iter().filter(|token| **token == first[0]).count(), 1);
    assert_eq!(free(&arena), whole - 4);
    inner.ends(first[0], LANDED);
    picked(&mut disk, 8);
    assert_eq!(
        inner.own(EXTENTS),
        first,
        "the extent's next write behind the terminal"
    );
}

fn free(arena: &BufferArena<TestPlatform>) -> u32 {
    arena.report(PoolKind::ReceiveWrite).free
}

#[test]
fn a_hand_back_counts_the_terminals_it_waits_for_and_keeps_the_buffer_of_each_write_without_one() {
    let ended = |setup: &Setup| standing(setup).unwrap()["ended"].clone();
    let landed = |count: u64| match count {
        0 => json!([]),
        count => json!([{"status": {"nvme": 0}, "count": count}]),
    };
    for (stops, comes, kept) in [(false, 0, 4), (false, 3, 1), (false, 4, 0), (true, 0, 0)] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let whole = free(&arena);
        let (inner, held) = (Handle::default(), Kept::default());
        let mut disk = Recorder::new(
            inner.clone(),
            gate_fixture::own(),
            armed(&setup, 20_000),
            &arena,
            Rc::clone(&held),
        );
        asks(&setup.state, 1, Act::Pending);
        passed(&mut disk);
        picked(&mut disk, 8);
        assert_eq!(free(&arena), whole - 4, "one buffer an extent");
        for token in &inner.own(0)[..comes] {
            inner.ends(*token, LANDED);
        }
        if stops {
            inner.0.borrow_mut().stops = true;
            assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
        }
        drop(disk.returned());
        let row = format!("a stop {stops}, {comes} terminals");
        assert_eq!(
            inner.own(EXTENTS),
            [],
            "{row}: no write behind the hand-back"
        );
        let expected = json!({
            "submitted": 4, "terminals": landed(comes as u64), "outstanding": 4 - comes,
        });
        assert_eq!(ended(&setup), expected, "{row}");
        assert_eq!(held.borrow().len(), kept, "{row}");
        assert_eq!(free(&arena), whole - kept as u32, "{row}");
    }
}

pub(super) const OWN: Given = Given {
    instant: None,
    rounds: DEFAULT_ROUNDS,
    pace_ms: DEFAULT_PACE_MS,
    endings: false,
    takeover: Some(Form::Own),
};

pub(super) fn roomy(arena: &BufferArena<TestPlatform>) -> Sim<'_> {
    let (mut rig, _) = rig(arena);
    rig.grant = Some(12);
    rig
}

pub(super) fn unit(rig: &Sim<'_>, extent: usize) -> Vec<u8> {
    let start = FIRST as usize + extent * UNIT;
    rig.media.borrow()[start..start + UNIT].to_vec()
}

fn ran(exercise: &Exercise) -> (i32, String) {
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
    let exit = pending(exercise, (own_euid(), Form::Own), timing, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

#[test]
fn pending_s_line_is_the_record_of_a_stream_that_keeps_four_writes_out_to_the_tenure_s_end() {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let whole = free(&arena);
    let (watched, looks, short) = (
        &*Box::leak(Box::new(AtomicBool::new(false))),
        &*Box::leak(Box::new(AtomicU64::new(0))),
        &*Box::leak(Box::new(AtomicU64::new(0))),
    );
    let device: Device = Box::new(move |control| {
        if watched.load(Ordering::Acquire) {
            let out = control.held().iter().filter(|held| own(held.token)).count();
            looks.fetch_add(1, Ordering::AcqRel);
            short.fetch_add(u64::from(out != EXTENTS), Ordering::AcqRel);
        }
    });
    let commands = |_: &AtomicBool| {
        assert_eq!(fill(&cycle.exercise, &OWN), (0, String::new()));
        let printed = ran(&cycle.exercise);
        watched.store(true, Ordering::Release);
        let begun = std::time::Instant::now();
        while looks.load(Ordering::Acquire) <= 100 && begun.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(1));
        }
        watched.store(false, Ordering::Release);
        printed
    };
    let rigs = (&mut rig, &mut doubled);
    let (tenured, (exit, out), _) = tenure_over(&cycle, rigs, (1, &OWN), device, commands);
    assert_eq!(
        (tenured.open, &tenured.stopped, tenured.ended.as_deref()),
        (Opened::Cold, &Stopped::Clean, None),
        "{tenured:?}"
    );
    assert_eq!(exit, 0, "{out}");
    let session = cycle.ledger().lines[0].session;
    let ranges = [0, 1, 2, 3].map(|at| [FIRST + at * 4096, FIRST + (at + 1) * 4096]);
    let expected = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "session": session, "ask": 1,
        "extents": ranges, "first": 1, "ended": null,
    });
    assert_eq!(tagged(&out, "PENDING"), Some(expected));
    let (looks, short) = (looks.load(Ordering::Acquire), short.load(Ordering::Acquire));
    assert!(looks > 100, "{looks} looks at the device");
    assert_eq!(
        short, 0,
        "looks that found another count than four writes out"
    );
    let ended = standing(&cycle.setup).unwrap()["ended"].clone();
    let submitted = ended["submitted"].as_u64().unwrap();
    let landed = submitted - ended["outstanding"].as_u64().unwrap();
    assert_eq!(
        ended["terminals"],
        json!([{"status": {"kernel": 4096}, "count": landed}]),
        "{ended}"
    );
    for extent in 0..EXTENTS {
        let word = &unit(&rig, extent)[..32];
        assert_eq!(&word[..8], b"pending\0", "extent {extent}");
        let sequence = u64::from_le_bytes(word[24..].try_into().unwrap());
        assert!((1..=submitted).contains(&sequence), "{extent}: {sequence}");
    }
    assert_eq!(free(&arena), whole, "behind the driver's stop");
}

#[test]
fn a_tenure_with_no_form_answers_no_ask_and_no_tenure_writes_a_named_extent_unasked() {
    for (given, asked) in [(Given::default(), true), (OWN, false)] {
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
        let dir = cycle.dir();
        let commands = |_: &AtomicBool| {
            if asked {
                asks(dir, 1, Act::Pending);
            }
            let filled = fill(&cycle.exercise, &given);
            std::thread::sleep(Duration::from_millis(50));
            filled
        };
        let rigs = (&mut rig, &mut doubled);
        let start = (1, &given);
        let (tenured, filled, _) = tenure_over(&cycle, rigs, start, untouched(), commands);
        assert_eq!(filled, (0, String::new()), "{tenured:?}");
        assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
        assert_eq!(standing(&cycle.setup), None);
        for extent in 0..EXTENTS {
            assert_eq!(unit(&rig, extent), vec![0; UNIT], "extent {extent}");
        }
    }
}

#[test]
fn an_armed_start_is_refused_over_a_queue_with_no_room_for_the_disk_s_writes() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, doubled) = (roomy(&arena), Doubled::new());
    rig.grant = Some(11);
    let registry = Rc::clone(&doubled.registry);
    let (by, armed) = (By(&setup, Run::of(1)), Some(armed(&setup, 0)));
    let tenured = super::tenured(&mut rig, doubled, Arming::Plain, by, armed).0;
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "takeover-depth", &Stopped::Clean),
        "{tenured:?}"
    );
    assert_eq!(rig.stops, 1);
    assert!(registry.borrow().log.is_empty(), "no fence command");
}
