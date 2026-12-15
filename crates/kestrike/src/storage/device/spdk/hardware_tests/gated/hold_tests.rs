//! The wrapper in pass-through: the driver contract it meets, the lines it syncs ahead of what it passes on and hands
//! over, its latch, and the record a cut tenure leaves.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Value, json};

use super::super::cell::cap::Capped;
use super::super::cell::owner::Opened;
use super::super::cell::tools::sha256_of;
use super::commands_tests::killed;
use super::hold::{Header, HoldAt, PIECE, Recording, SYNCED, UNSYNCED, WRITES, Writes};
use super::instant::Instant;
use super::owner::Inside;
use super::owner_tests::{Doubled, Run, rig, shape, tenured_by};
use crate::bind::authority_tests::owner_setup;
use crate::storage::device::disk_contract::meets_the_disk_contract;
use crate::storage::device::sim::{Captured, Fault, QuiesceMode, SimControl, SimDisk};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::volume_fixture::{arena, arena_with, attached, config_for};
use crate::storage::{
    CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange, DeviceStatus, Disk,
    IO_UNIT, Operation, PoolKind, RefusalReason, SubmitRefusal,
};

const UNIT: u64 = IO_UNIT as u64;

/// A directory of the test's own under the temporary directory, removed with its entries at the drop.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Self {
        Self(crate::scratch::own_dir(
            &std::env::temp_dir(),
            "gated-hold",
            0o700,
        ))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn header() -> Header {
    Header {
        run: "made-run-1".to_owned(),
        cycle: 4,
        ordinal: 1,
        instant: Instant::SegmentWrite,
    }
}

/// The record's lines behind its header. Each is whole: it ends with its line feed and parses.
fn lines(dir: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(dir.join(WRITES)).unwrap();
    let mut lines = text.split_inclusive('\n');
    assert!(Header::parse(WRITES, lines.next().unwrap()).is_some());
    lines
        .map(|line| serde_json::from_str(line.strip_suffix('\n').expect("a whole line")).unwrap())
        .collect()
}

fn stated<'l>(lines: &'l [Value], member: &str) -> Vec<&'l Value> {
    (lines.iter()).filter_map(|line| line.get(member)).collect()
}

struct Wrapped {
    held: HoldAt<SimDisk>,
    control: SimControl,
    scratch: Scratch,
    writes: Rc<RefCell<Writes>>,
}

fn wrapped(seed: u64) -> Wrapped {
    let (disk, control) = attached(config_for(seed));
    let scratch = Scratch::new();
    let writes = Writes::begin(scratch.path(), &header()).unwrap();
    let writes = Rc::new(RefCell::new(writes));
    Wrapped {
        held: HoldAt::new(disk, Rc::clone(&writes)),
        control,
        scratch,
        writes,
    }
}

fn token(raw: u64) -> CommandToken {
    CommandToken::from_raw(raw)
}

fn unit(at: u64) -> DeviceRange {
    DeviceRange::new(at * UNIT, UNIT as u32).unwrap()
}

/// P2: with no hold the wrapper meets the driver contract, bare and inside a cap below the device, and each of the
/// contract's writes stands in the record.
#[test]
fn the_wrapper_with_no_hold_meets_the_disk_contract() {
    for capped in [false, true] {
        let Wrapped {
            held,
            control,
            scratch,
            ..
        } = wrapped(7);
        let geometry = held.geometry();
        let arena = arena_with(geometry.queue_depth, 4);
        control.set_quiesce(QuiesceMode::Reset);
        let progress = || control.tick(u32::MAX);
        // SAFETY: the simulated device reaches the buffers only on this thread inside driver and control calls, so an unwind leaves no access in flight.
        unsafe {
            if capped {
                let cap = geometry.capacity - UNIT;
                let mut disk = Capped::new(held, cap).unwrap_or_else(|_| panic!("a cap"));
                meets_the_disk_contract(&mut disk, &arena, Duration::ZERO, progress);
            } else {
                let mut disk = held;
                meets_the_disk_contract(&mut disk, &arena, Duration::ZERO, progress);
            }
        }
        assert!(arena.release().is_ok());
        let lines = lines(scratch.path());
        let writes = control.accepted(Operation::Write);
        assert!(writes >= 4, "the contract writes");
        let passed = stated(&lines, "write").len() - stated(&lines, "refused").len();
        assert_eq!(passed, writes, "{lines:?}");
    }
}

type Answers = (
    DeviceGeometry,
    Vec<Result<(), SubmitRefusal>>,
    Vec<Completion>,
);

/// One script over `disk`: three writes of which the second fails on the device, a write the device refuses, a
/// pick with room for two, a read of a root unit and one behind the root area, and a pick with room for all.
fn scripted<D: Disk>(disk: &mut D, control: &SimControl) -> Answers {
    let arena = arena();
    let mut answers = Vec::new();
    let mut picked = Vec::with_capacity(16);
    let mut writes: Vec<_> = (0..4)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    for (at, buffer) in (0_u64..).zip(writes.iter_mut()) {
        buffer.bytes_mut().fill(at as u8 + 1);
        if at == 3 {
            control.refuse_next(SubmitRefusal {
                reason: RefusalReason::QueueFull,
                code: Some(7),
            });
        }
        let memory = buffer.range(UNIT as u32).unwrap();
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer outlives the script's last pick.
        answers.push(unsafe { disk.submit_write(token(at + 1), unit(9 + at), memory) });
    }
    control.fault(token(2), Fault::Status(DeviceStatus::Kernel(-5)));
    control.tick(64);
    disk.pick_completions(&mut CompletionSink::new(&mut picked, 2));
    let reads: Vec<_> = (0..2)
        .map(|_| arena.acquire(PoolKind::ReadResponse).unwrap())
        .collect();
    for (at, buffer) in (0_u64..).zip(&reads) {
        let memory = buffer.range(UNIT as u32).unwrap();
        // SAFETY: as for the writes.
        answers.push(unsafe { disk.submit_read(token(10 + at), unit(9 * at), memory) });
    }
    control.tick(64);
    disk.pick_completions(&mut CompletionSink::new(&mut picked, 16));
    (disk.geometry(), answers, picked)
}

fn completed(completion: &Completion) -> Value {
    let DeviceStatus::Kernel(result) = completion.status else {
        panic!("the fixture device answers in the kernel's form");
    };
    let number = completion.token.raw() - 1;
    json!({ "completed": number, "status": { "kernel": result }, "ok": result == UNIT as i32 })
}

/// P2: one script over a bare device and over a wrapped device of the same seed gives the same geometry, the same
/// answer to each submit and the same completions in the same order. The record states the script in order.
#[test]
fn the_wrapper_changes_no_geometry_refusal_status_or_order() {
    let (mut bare, control) = attached(config_for(11));
    let plain = scripted(&mut bare, &control);
    let Wrapped {
        mut held,
        control,
        scratch,
        ..
    } = wrapped(11);
    assert_eq!(scripted(&mut held, &control), plain);
    let (_, answers, picked) = plain;
    let refused = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: Some(7),
    };
    assert_eq!(answers[3], Err(refused));
    assert_eq!(answers.iter().filter(|answer| answer.is_ok()).count(), 5);
    let of_writes: Vec<_> = (picked.iter())
        .filter(|completion| completion.token.raw() < 10)
        .collect();
    assert_eq!((picked.len(), of_writes.len()), (5, 3), "{picked:?}");
    let failed = (of_writes.iter()).find(|completion| completion.token == token(2));
    assert_eq!(failed.unwrap().status, DeviceStatus::Kernel(-5));
    let write = |number: u64| {
        let digest = sha256_of(&[number as u8 + 1; PIECE]);
        json!({ "write": number, "start": (9 + number) * UNIT, "len": UNIT, "sha256": [digest] })
    };
    let expected = vec![
        write(0),
        write(1),
        write(2),
        write(3),
        json!({ "refused": 3, "reason": "QueueFull" }),
        completed(of_writes[0]),
        completed(of_writes[1]),
        json!({ "read": { "start": 0, "len": UNIT } }),
        completed(of_writes[2]),
    ];
    assert_eq!(lines(scratch.path()), expected);
}

struct Hooked;

impl Hooked {
    fn with(hook: impl FnMut(&str) + 'static) -> Self {
        SYNCED.with(|synced| *synced.borrow_mut() = Some(Box::new(hook)));
        Self
    }
}

impl Drop for Hooked {
    fn drop(&mut self) {
        SYNCED.with(|synced| synced.borrow_mut().take());
        UNSYNCED.set(false);
    }
}

/// P1 at the wrapper: a write's line is whole in the record's file while the device has not yet accepted the write,
/// and a sink with room for one completion takes one, behind its line, and leaves the rest with the device.
#[test]
fn a_write_s_line_stands_ahead_of_the_device_and_a_completion_s_ahead_of_the_sink() {
    let Wrapped {
        mut held,
        control,
        scratch,
        ..
    } = wrapped(13);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (log, device, dir) = (Rc::clone(&seen), control.clone(), scratch.path().to_owned());
    let hooked = Hooked::with(move |line| {
        let text = std::fs::read_to_string(dir.join(WRITES)).unwrap();
        assert!(text.ends_with(line), "the line is whole at its sync");
        let value: Value = serde_json::from_str(line.trim_end()).unwrap();
        let accepted = device.accepted(Operation::Write);
        log.borrow_mut().push((value, accepted));
    });
    let arena = arena();
    let buffers: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    for (at, buffer) in (0_u64..).zip(&buffers) {
        let memory = buffer.range(UNIT as u32).unwrap();
        // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffers outlive the last pick.
        unsafe { held.submit_write(token(at + 1), unit(9 + at), memory) }.unwrap();
    }
    control.tick(64);
    let mut out = Vec::with_capacity(8);
    held.pick_completions(&mut CompletionSink::new(&mut out, 1));
    let first = lines(scratch.path());
    assert_eq!((out.len(), stated(&first, "completed").len()), (1, 1));
    held.pick_completions(&mut CompletionSink::new(&mut out, 0));
    assert_eq!(out.len(), 1, "a sink with no room takes nothing");
    held.pick_completions(&mut CompletionSink::new(&mut out, 8));
    drop(hooked);
    let all = lines(scratch.path());
    let numbers: Vec<u64> = (stated(&all, "completed").iter())
        .map(|number| number.as_u64().unwrap())
        .collect();
    let handed: Vec<u64> = out
        .iter()
        .map(|completion| completion.token.raw() - 1)
        .collect();
    assert_eq!(numbers, handed, "each completion once, in the order handed");
    assert_eq!(handed.len(), 3);
    for (value, accepted) in seen.borrow().iter() {
        if let Some(number) = value.get("write") {
            assert_eq!(number.as_u64(), Some(*accepted as u64), "{value}");
        }
    }
    assert_eq!(seen.borrow().len(), all.len(), "the hook saw each line");
}

/// A line that does not sync latches the record. A completion whose line failed stays with the wrapper, every later
/// write is refused ahead of the device, and a read still passes and completes.
#[test]
fn a_line_that_does_not_sync_latches_the_wrapper_ahead_of_the_device_and_of_the_cache() {
    let Wrapped {
        mut held,
        control,
        scratch,
        writes,
    } = wrapped(17);
    let _restored = Hooked::with(|_| {});
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer outlives the last pick.
    unsafe { held.submit_write(token(1), unit(9), memory) }.unwrap();
    control.tick(64);
    UNSYNCED.set(true);
    let mut out = Vec::with_capacity(8);
    held.pick_completions(&mut CompletionSink::new(&mut out, 8));
    assert!(out.is_empty(), "no completion without its line");
    assert!(writes.borrow().latched());
    UNSYNCED.set(false);
    let gone = SubmitRefusal {
        reason: RefusalReason::DeviceGone,
        code: None,
    };
    let other = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = other.range(UNIT as u32).unwrap();
    // SAFETY: a refusal ends the obligation at once.
    let refused = unsafe { held.submit_write(token(2), unit(10), memory) };
    assert_eq!(refused, Err(gone), "the latch outlives the failure");
    assert_eq!(control.accepted(Operation::Write), 1, "ahead of the device");
    let read = arena.acquire(PoolKind::ReadResponse).unwrap();
    let memory = read.range(UNIT as u32).unwrap();
    // SAFETY: as for the first write.
    unsafe { held.submit_read(token(3), unit(9), memory) }.unwrap();
    control.tick(64);
    held.pick_completions(&mut CompletionSink::new(&mut out, 8));
    let tokens: Vec<_> = out.iter().map(|completion| completion.token).collect();
    assert_eq!(tokens, [token(3)], "the write's completion stays withheld");
    let lines = lines(scratch.path());
    assert_eq!(
        lines.len(),
        1,
        "the record ends at the last synced line: {lines:?}"
    );
    assert_eq!(lines[0]["write"], 0);
}

/// A write line that does not sync refuses the write ahead of the device.
#[test]
fn a_write_whose_line_does_not_sync_never_reaches_the_device() {
    let Wrapped {
        mut held, control, ..
    } = wrapped(19);
    let _restored = Hooked::with(|_| {});
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    UNSYNCED.set(true);
    let memory = buffer.range(UNIT as u32).unwrap();
    // SAFETY: a refusal ends the obligation at once.
    let refused = unsafe { held.submit_write(token(1), unit(9), memory) };
    assert_eq!(
        refused.map_err(|refusal| refusal.reason),
        Err(RefusalReason::DeviceGone)
    );
    assert_eq!(control.accepted(Operation::Write), 0);
}

type Simulated<'a> = super::super::cell::sim::Sim<'a>;

/// The adapter puts the wrapper inside the cap: the driver it hands out reports the cap, refuses a range past it
/// ahead of the record, and comes back as the rig's own capped driver.
#[test]
fn the_adapter_wraps_inside_the_cap_and_gives_the_rig_its_capped_driver_back() {
    let (disk, control) = attached(config_for(23));
    let cap = disk.geometry().capacity - UNIT;
    let capped = Capped::new(disk, cap).unwrap_or_else(|_| panic!("a cap"));
    let scratch = Scratch::new();
    let writes = Writes::begin(scratch.path(), &header()).unwrap();
    let mut recording = Recording::new(Doubled::new(), writes);
    let pair = Run::of(1).pair;
    let mut handed =
        <Recording<Doubled> as Inside<'_, Simulated<'_>>>::wrap(&mut recording, capped, pair);
    assert_eq!(handed.geometry().capacity, cap);
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    let past = DeviceRange::new(cap, UNIT as u32).unwrap();
    // SAFETY: a refusal ends the obligation at once.
    let refused = unsafe { handed.submit_write(token(1), past, memory) };
    assert_eq!(
        refused.map_err(|refusal| refusal.reason),
        Err(RefusalReason::InvalidRange)
    );
    assert!(
        lines(scratch.path()).is_empty(),
        "the cap refuses ahead of the record"
    );
    assert_eq!(control.accepted(Operation::Write), 0);
    let back = <Recording<Doubled> as Inside<'_, Simulated<'_>>>::unwrap(&mut recording, handed);
    assert_eq!(back.geometry().capacity, cap);
    assert!(!recording.latched());
}

/// The `(start, length)` of each write the devices accepted, in their order.
fn taken(devices: &[SimControl]) -> Vec<(u64, u64)> {
    let mut taken = Vec::new();
    for device in devices {
        let capture = device.capture();
        assert!(!capture.overflow, "the capture holds each command");
        taken.extend(capture.events.iter().filter_map(|event| match event {
            Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } => Some((device.start(), u64::from(device.byte_len()))),
            _ => None,
        }));
    }
    taken
}

/// The `(start, length)` of each write line the device did not refuse, in the record's order.
fn passed(lines: &[Value]) -> Vec<(u64, u64)> {
    let refused = stated(lines, "refused");
    (lines.iter())
        .filter(|line| {
            line.get("write")
                .is_some_and(|number| !refused.contains(&number))
        })
        .map(|line| {
            (
                line["start"].as_u64().unwrap(),
                line["len"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn recording(dir: &Path) -> Recording<Doubled> {
    let header = Header {
        run: super::super::cell::sim::RUN.to_owned(),
        cycle: super::super::cell::sim::CYCLE,
        ordinal: 1,
        instant: Instant::SegmentWrite,
    };
    Recording::new(Doubled::new(), Writes::begin(dir, &header).unwrap())
}

/// P1: a gated tenure through the recording adapter fills and is cut by a kill. Behind each line's sync, which is
/// each point a cut can fall behind, every write the medium took stands in the record, in the medium's order.
#[test]
fn a_tenure_cut_behind_a_line_s_sync_leaves_a_record_that_lacks_no_write_the_medium_took() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let devices = Rc::new(RefCell::new(Vec::new()));
    let attached = Rc::clone(&devices);
    rig.watch = Some(Box::new(move |control| {
        attached.borrow_mut().extend(control.cloned());
    }));
    let mut recording = recording(&setup.state);
    let cuts = Rc::new(Cell::new(0_usize));
    let (counted, dir, taking) = (Rc::clone(&cuts), setup.state.clone(), Rc::clone(&devices));
    let hooked = Hooked::with(move |line| {
        let (taken, stated) = (taken(&taking.borrow()), passed(&lines(&dir)));
        assert!(
            taken.len() <= stated.len() && taken[..] == stated[..taken.len()],
            "behind {line} the medium took {taken:?} and the record states {stated:?}"
        );
        counted.set(counted.get() + 1);
    });
    let first = killed(&setup, &mut rig, &mut recording, false);
    drop(hooked);
    assert_eq!(first.tenured.open, Opened::Cold, "{:?}", first.tenured);
    assert!(first.filled.is_err(), "the kill cut the fill");
    assert!(!recording.latched());
    let lines = lines(&setup.state);
    assert_eq!(cuts.get(), lines.len(), "each line was a cut point");
    assert_eq!(taken(&devices.borrow()), passed(&lines), "the whole record");
    let writes = stated(&lines, "write");
    let completed = stated(&lines, "completed");
    assert!(writes.len() > 100, "the fill's segments: {}", writes.len());
    assert!(
        completed.len() < writes.len(),
        "the kill left writes in flight"
    );
    let mut seen = Vec::new();
    for line in &lines {
        if let Some(number) = line.get("write") {
            let pieces = line["len"].as_u64().unwrap().div_ceil(PIECE as u64);
            assert_eq!(
                line["sha256"].as_array().unwrap().len() as u64,
                pieces,
                "{line}"
            );
            seen.push(number);
        }
        if let Some(number) = line.get("completed") {
            assert!(
                seen.contains(&number),
                "a completion behind its write: {line}"
            );
        }
    }
}

/// A tenure through the recording adapter opens and stops as the base's does: the rig gets its driver back and
/// stops it, and the record holds the fresh sequence's activation write and root-slot commands.
#[test]
fn a_recorded_tenure_opens_and_stops_clean_and_states_the_fresh_sequence() {
    use super::super::cell::measure::Stopped;
    use crate::failover::records::{ACTIVATION_UNIT, ROOT_UNITS};
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let mut recording = recording(&setup.state);
    let tenured = tenured_by(&mut rig, &mut recording, &setup, Run::of(1));
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Cold, &Stopped::Clean),
        "{tenured:?}"
    );
    assert_eq!(
        rig.stops,
        drivers.get(),
        "each driver came back to the rig's stop"
    );
    assert!(!recording.latched());
    let lines = lines(&setup.state);
    let starts: Vec<u64> = (lines.iter())
        .filter(|line| line.get("write").is_some())
        .map(|line| line["start"].as_u64().unwrap())
        .collect();
    assert!(starts.contains(&(ACTIVATION_UNIT * UNIT)), "{starts:?}");
    assert!(
        starts.iter().any(|start| *start < ROOT_UNITS * UNIT),
        "{starts:?}"
    );
    assert!(!stated(&lines, "read").is_empty(), "a root slot's read");
    assert_eq!(
        stated(&lines, "write").len(),
        stated(&lines, "completed").len(),
        "a clean stop leaves no write in flight"
    );
}
