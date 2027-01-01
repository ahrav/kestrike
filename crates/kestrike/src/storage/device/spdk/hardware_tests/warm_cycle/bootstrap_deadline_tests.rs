//! The timing driver, its rig and its verdict over the simulated device.
//!
//! [`simulated`] holds [`ONE_VOLUME`] from its first statement to its
//! return, its callback included, and a case that goes through it holds
//! the lock for that call alone: a call builds a simulated volume of its
//! own, and the lock bounds how many of those volumes stand at once in the
//! test process, whose peak resident memory the workspace lane holds to
//! `LIBRARY_PEAK_MIB` of `scripts/rust-lane.sh`, to one. A new fixture that
//! builds such a volume takes the lock.

use std::cell::Cell;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};

use super::super::super::cell::measure::UNSTOPPED;
use super::super::super::cell::sim::{Sim, SingleReach};
use super::super::super::cell::state;
use super::*;
use crate::bind::authority_tests::Setup;
use crate::storage::device::identify_fixture::{EBS, Fields, facts_sized};
use crate::storage::device::loss_pairing::{Subject, reports};
use crate::storage::device::sim::{
    Fault, Injection, Origin, QuiesceMode, SimConfig, SimControl, SimDisk, Unwind, sim,
};
use crate::storage::gate_fixture::{self, own};
use crate::storage::volume_fixture::{self, OneBlock, Unit, config_for};

impl<'a> Start<'a> for Sim<'a> {
    const WAIT: Patience = Self::PATIENCE;
    const DRAIN: Patience = DRAIN;

    fn started(&mut self, _: &ServingAuthority) -> Result<Self::Disk, Refused> {
        let disk = self.driver()?;
        if let (Some(reach), Some(control)) = (&self.reach, self.control()) {
            control.state_single_reach(reach.pair, reach.reach);
        }
        Ok(disk)
    }

    fn halted(&mut self, mut disk: Self::Disk) -> Result<(), Cut> {
        let left = self.control().map_or(0, SimControl::outstanding);
        if left == 0 || disk.quiesce() == QuiesceStatus::Stopped {
            return self.stop_driver(disk);
        }
        // A stop with no proof leaves the commands with the device.
        self.dropped(disk);
        Err(Cut::unproven(format!("{left} commands stay in flight")))
    }
}

const DRAIN: Patience = Patience::Polls(1 << 12);

/// Held by [`simulated`] from its first statement to its end. libtest runs
/// the cases on threads of one process, so without the lock the simulated
/// volume of every case in flight stands in that process at once. A call
/// of `simulated` makes no second call inside its own, which would wait on
/// the first. A panic that unwinds through `simulated`, from its own
/// statements or from its callback, poisons the lock, and the next call
/// takes it all the same.
static ONE_VOLUME: Mutex<()> = Mutex::new(());

fn simulated<T>(
    (kind, unit): (DeviceKind, u32),
    act: impl FnOnce(&mut TimingRig<Sim<'_>>, (&Path, &Shape)) -> T,
) -> T {
    let _one = ONE_VOLUME.lock().unwrap_or_else(PoisonError::into_inner);
    let single = match kind {
        DeviceKind::Nvme => Some(((0x1d0f, 0xcd01), binding::Reach::Instance)),
        DeviceKind::Hdd => Some(((0x1d0f, 0x8061), binding::Reach::Attached)),
        DeviceKind::Ebs => None,
    };
    let _sealed = (kind == DeviceKind::Nvme).then(|| OneBlock::hold(BlockWrite::Sealed));
    let _atomic = (kind != DeviceKind::Nvme).then(|| Unit::hold(unit));
    let _label = assume_label(kind);
    let _gated = single.map(|_| crate::storage::gated());
    let mut setup = Setup::new();
    let held = setup.lock.directory().anchored();
    let shape = shape(kind, (256 << 20, KEYS), None);
    let arena = arena(&shape, TestPlatform::heap(4096)).unwrap();
    let mut sim = Sim::new(&arena, shape.bytes);
    sim.grant = Some(u32::from(QUEUE));
    if let Some((pci, reach)) = single {
        let mut mappings = setup.lock.mappings().unwrap();
        let nvme = mappings.nvme.as_mut().unwrap();
        (nvme.kind, nvme.pci) = (kind, pci);
        if kind == DeviceKind::Nvme {
            nvme.serial = "AWS1F2E3D4C5B6A7980".into();
        }
        mappings.write(&held.join("mappings")).unwrap();
        let (lock, pair) = (&mut setup.lock, own());
        sim.reach = Some(SingleReach {
            draw: Box::new(move || crate::soak::tenancy(lock, pair)),
            pair,
            reach,
            records: None,
            failed: None,
            closed: 0,
            turn: None,
        });
    }
    let mut now = 0;
    let ticks = move || {
        now += 100;
        now
    };
    let mut rig = TimingRig::new((sim, kind), ticks, load_span(&shape, 1 << 20).unwrap());
    STEP.set(Duration::from_micros(1));
    rig.now = stepped;
    act(&mut rig, (&held, &shape))
}

fn bare(arena: &BufferArena<TestPlatform>) -> TimingRig<Sim<'_>> {
    let sim = (Sim::new(arena, 1 << 20), DeviceKind::Hdd);
    let mut rig = TimingRig::new(sim, || 0, 0..1 << 20);
    rig.rig.grant = Some(u32::from(QUEUE));
    rig
}

type Facts = fn(u64) -> Option<AttachFacts>;

fn counted(layout: (DeviceKind, u32), facts: Option<Facts>, counts: [u64; 4]) {
    let (spans, verdict) = simulated(layout, |rig, (held, shape)| {
        rig.rig.facts = facts;
        prepared(rig, held, shape).unwrap();
        run(rig, layout.0, (held, shape))
    });
    assert_eq!(verdict, Ok(()));
    let submitted: Vec<u64> = spans.iter().map(|span| span.commands).collect();
    assert_eq!(submitted, counts);
    let confirmed: Vec<bool> = spans.iter().map(|span| span.cold_root).collect();
    let refused = layout.0 == DeviceKind::Nvme;
    assert!(!refused || confirmed == [false, false, true, false]);
}

#[test]
fn the_opens_over_a_sealed_area_time_every_counted_command() {
    counted((DeviceKind::Nvme, 4096), None, [17, 28, 69, 20]);
}

#[test]
fn the_opens_over_an_atomic_area_time_every_counted_command() {
    counted((DeviceKind::Hdd, 16_384), None, [9, 15, 28, 6]);
}

#[test]
fn the_opens_over_an_atomic_area_of_smaller_blocks_time_the_scan_s_reads_too() {
    counted((DeviceKind::Hdd, 4096), None, [21, 27, 40, 18]);
}

#[test]
fn an_atomic_unit_of_four_4096_byte_sectors_counts_as_one_of_16384_bytes() {
    let facts = |capacity: u64| {
        let fields = Fields {
            lbads: 12,
            awupf: 3,
            nsfeat: 0,
            nawupf: 0,
            nabspf: 0,
            vendor: None,
            ..EBS
        };
        Some(facts_sized(fields, capacity / 512))
    };
    counted((DeviceKind::Hdd, 4096), Some(facts), [9, 15, 28, 6]);
}

#[test]
fn the_opens_of_a_shared_volume_time_every_counted_command() {
    for unit in [4096, 16_384] {
        counted((DeviceKind::Ebs, unit), None, [9, 15, 28, 6]);
    }
}

thread_local! {
    static BASE: Instant = Instant::now();
    static AT: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static STEP: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static DEVICE: RefCell<Option<SimControl>> = const { RefCell::new(None) };
}

fn stepped() -> Instant {
    AT.set(AT.get() + STEP.get());
    BASE.with(|base| *base) + AT.get()
}

fn scripted() -> Instant {
    let calls = DEVICE.with_borrow(|device| device.as_ref().map_or(0, SimControl::driver_calls));
    BASE.with(|base| *base) + AT.get() + Duration::from_nanos(calls as u64)
}

const REFUSED: SubmitRefusal = SubmitRefusal {
    reason: RefusalReason::QueueFull,
    code: None,
};

fn block() -> DeviceRange {
    DeviceRange::new(0, IO_UNIT as u32).unwrap()
}

fn wide(queue_depth: u16) -> (SimDisk, SimControl) {
    sim(SimConfig {
        queue_depth: u32::from(queue_depth),
        ..config_for(7)
    })
}

fn loaded<'a>(disk: SimDisk, arena: &'a BufferArena<TestPlatform>) -> Timing<'a, SimDisk> {
    let load = Load::new(arena, &(0..1 << 20), u32::from(QUEUE)).unwrap();
    let mut timing = Timing::over(disk, Some(load), DRAIN);
    timing.load.as_mut().unwrap().admitted = true;
    timing
}

#[test]
fn the_figure_is_the_longest_wait_from_an_accepted_submit_to_its_pick() {
    let (arena, (disk, control)) = (volume_fixture::arena(), sim(config_for(7)));
    let mut timing = Timing::over(disk, None, DRAIN);
    timing.now = scripted;
    DEVICE.set(Some(control.clone()));
    let span = Rc::clone(&timing.span);
    let mut budget = EngineBudget::new(usize::MAX);
    let table = CommandTable::new(timing, &arena, 2, &mut budget);
    let table = RefCell::new(table.ok().unwrap());
    let at = |ms, calls| {
        AT.set(Duration::from_millis(ms));
        assert_eq!(control.driver_calls(), calls);
    };
    let sent = |op| {
        let mut table = table.borrow_mut();
        match op {
            Operation::Write => {
                table.submit_write(arena.acquire(PoolKind::ReceiveWrite).unwrap(), block())
            }
            _ => table.submit_read(arena.acquire(PoolKind::ReadResponse).unwrap(), block()),
        }
    };
    let returned = |tokens: &[CommandToken]| {
        tokens.iter().for_each(|token| control.release(*token));
        control.tick(64);
        assert_eq!(control.deliverable(), 1);
        table.borrow_mut().poll(&mut Vec::with_capacity(2));
        let span = span.borrow();
        let (longest, length) = (span.longest.as_nanos(), span.length.as_nanos());
        (span.commands, span.returned, longest, length)
    };
    at(0, 0);
    control.refuse_next(REFUSED);
    assert!(sent(Operation::Write).is_err());
    assert_eq!((span.borrow().commands, span.borrow().began), (0, None));
    let first = sent(Operation::Write).unwrap();
    control.hold(first);
    at(10, 2);
    sent(Operation::Read).unwrap();
    at(60, 3);
    assert_eq!(returned(&[]), (2, 1, 50_000_002, 60_000_003));
    at(160, 4);
    assert_eq!(returned(&[first]), (2, 2, 160_000_004, 160_000_004));
    let older = sent(Operation::Read).unwrap();
    control.hold(older);
    at(190, 6);
    let younger = sent(Operation::Read).unwrap();
    control.hold(younger);
    at(360, 7);
    assert_eq!(returned(&[older]), (4, 3, 200_000_003, 360_000_007));
    at(365, 8);
    assert_eq!(returned(&[younger]), (4, 4, 200_000_003, 365_000_008));
}

#[test]
fn a_driven_run_s_slow_wait_and_stray_completion_reach_its_verdict() {
    type Fault = fn(&mut TimingRig<Sim<'_>>);
    let slow: Fault = |_| STEP.set(Duration::from_secs(8));
    let stray: Fault = |rig| {
        rig.rig.watch = Some(Box::new(|control| {
            if let Some(control) = control {
                let completion = Completion {
                    token: CommandToken::from_raw(1 << 40),
                    status: DeviceStatus::Nvme(0),
                };
                control.inject(completion, Injection::Foreign);
            }
        }));
    };
    let faults = [
        (slow, "cold: the longest wait passes"),
        (stray, "cold: a completion of no command"),
    ];
    for (fault, why) in faults {
        simulated((DeviceKind::Hdd, 16_384), |rig, (held, shape)| {
            prepared(rig, held, shape).unwrap();
            fault(rig);
            let (spans, verdict) = run(rig, DeviceKind::Hdd, (held, shape));
            let refused = |verdict: &String| verdict.starts_with(why);
            assert!(verdict.as_ref().is_err_and(refused), "{why}: {verdict:?}");
            assert_eq!(spans.len(), 4);
        });
    }
}

#[test]
fn a_reset_write_the_device_failed_keeps_its_status_and_the_planned_failure() {
    let raw = DeviceStatus::Nvme(0x0281 << 1);
    let (arena, (disk, control)) = (volume_fixture::arena(), sim(config_for(7)));
    let mut timing = Timing::over(disk, None, DRAIN);
    timing.fails_write = true;
    let span = Rc::clone(&timing.span);
    let mut budget = EngineBudget::new(usize::MAX);
    let mut table = CommandTable::new(timing, &arena, 1, &mut budget)
        .ok()
        .unwrap();
    let mut written = |fault: Option<Fault>| {
        let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let token = table.submit_write(buffer, block()).unwrap();
        if let Some(fault) = fault {
            control.fault(token, fault);
        }
        control.tick(64);
        let mut out = Vec::with_capacity(1);
        table.poll(&mut out);
        match out.pop() {
            Some(Terminal::Failed { status, .. }) => Some(status),
            Some(Terminal::Written { .. }) => None,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(written(Some(Fault::Status(raw))), Some(raw));
    assert_eq!(written(None), Some(FAILED));
    assert_eq!(written(None), None);
    assert_eq!((span.borrow().returned, span.borrow().failed), (3, 1));
}

/// # Safety
///
/// Until the command's completion is picked, the device stops, or the submit is refused:
///
/// - `buffer` stays acquired and nothing reads or writes its bytes.
/// - `token` differs from every other outstanding token.
unsafe fn sent<D: Disk>(
    timing: &mut Timing<'_, D>,
    (token, op): (u64, Option<Operation>),
    buffer: &Buffer<'_>,
) -> Result<(), SubmitRefusal> {
    let (token, memory) = (
        CommandToken::from_raw(token),
        buffer.range(IO_UNIT as u32).unwrap(),
    );
    let report = ReservationCommand::Report { not_before: 0 };
    // SAFETY: The caller upholds `sent`'s buffer-access and token-uniqueness requirements.
    unsafe {
        match op {
            Some(Operation::Read) => timing.submit_read(token, block(), memory),
            Some(_) => timing.submit_write(token, block(), memory),
            None => timing.submit_reservation(token, report, memory),
        }
    }
}

#[test]
fn a_caller_s_token_with_the_load_s_bit_panics_ahead_of_a_stop_and_is_refused_behind_it() {
    let arena = volume_fixture::arena();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let (disk, control) = sim(config_for(7));
    let (disk, registry) = gate_fixture::reserving(disk);
    let mut timing = Timing::over(disk, None, DRAIN);
    let submit = |timing: &mut Timing<'_, _>, token, op| {
        // SAFETY: `buffer` outlives `timing`, and the test leaves its bytes untouched.
        catch_unwind(AssertUnwindSafe(|| unsafe {
            sent(timing, (token, op), &buffer)
        }))
    };
    let ops = [Some(Operation::Read), Some(Operation::Write), None];
    for op in ops {
        let refused = submit(&mut timing, LOAD_TOKEN | 500, op);
        assert!(refused.is_err(), "{op:?}: {refused:?}");
        assert_eq!(control.driver_calls(), 0, "{op:?}");
        assert!(registry.borrow().log.is_empty(), "{op:?}");
    }
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(timing.quiesce(), QuiesceStatus::Stopped);
    for (token, op) in [500, LOAD_TOKEN | 500]
        .into_iter()
        .flat_map(|token| ops.map(|op| (token, op)))
    {
        let refusal = submit(&mut timing, token, op).unwrap().unwrap_err();
        assert_eq!(refusal.reason, RefusalReason::DeviceGone, "{token} {op:?}");
    }
}

#[test]
fn a_load_read_waits_for_the_gate_and_one_the_driver_refuses_is_counted_and_sent_again() {
    let (arena, (disk, control)) = (volume_fixture::arena_with(4, LOAD as u32), wide(QUEUE));
    let mut timing = loaded(disk, &arena);
    timing.load.as_mut().unwrap().admitted = false;
    timing.refill();
    assert_eq!(timing.loads(), 0, "a load read ahead of the gate");
    control.refuse_next(REFUSED);
    timing.admit_medium(&Fenced::assumed());
    let state = |timing: &Timing<'_, SimDisk>| {
        let span = timing.span.borrow();
        (timing.loads(), span.refused_loads, span.least_load)
    };
    assert_eq!(state(&timing), (LOAD - 1, 1, None));
    timing.refill();
    let buffers = [0; 4].map(|_| arena.acquire(PoolKind::ReadResponse).unwrap());
    let submit = |timing: &mut Timing<'_, SimDisk>, at: usize| {
        let command = (at as u64, Some(Operation::Read));
        // SAFETY: `buffers` outlives `timing`'s commands, and the test leaves its bytes untouched.
        unsafe { sent(timing, command, &buffers[at]) }.unwrap();
        control.hold(CommandToken::from_raw(at as u64));
    };
    submit(&mut timing, 0);
    assert_eq!(state(&timing), (LOAD, 1, Some(LOAD)));
    let pick = |timing: &mut Timing<'_, SimDisk>| {
        control.tick(1);
        control.refuse_next(REFUSED);
        timing.pick_completions(&mut CompletionSink::new(&mut Vec::with_capacity(1), 1));
    };
    pick(&mut timing);
    assert_eq!(state(&timing), (LOAD - 1, 2, Some(LOAD)));
    timing.refill();
    submit(&mut timing, 1);
    assert_eq!(state(&timing), (LOAD, 2, Some(LOAD)));
    pick(&mut timing);
    submit(&mut timing, 2);
    timing.refill();
    submit(&mut timing, 3);
    assert_eq!(state(&timing), (LOAD, 3, Some(LOAD - 1)));
    assert_eq!(timing.span.borrow().loads, 2);
    (0..4).for_each(|at| control.release(CommandToken::from_raw(at)));
    let mut handed = drained(&mut timing, &control);
    handed.sort_unstable();
    assert_eq!(handed, [0, 1, 2, 3]);
    assert_eq!(timing.span.borrow().refused_loads, 3);
}

fn drained(timing: &mut Timing<'_, SimDisk>, control: &SimControl) -> Vec<u64> {
    timing.span.borrow_mut().rested = true;
    let mut handed = Vec::new();
    while timing.waits() {
        control.tick(64);
        let mut out = Vec::with_capacity(8);
        timing.pick_completions(&mut CompletionSink::new(&mut out, 8));
        handed.extend(out.iter().map(|ended| ended.token.raw()));
    }
    handed
}

#[test]
fn a_load_over_a_device_of_wider_blocks_is_refused_ahead_of_its_first_read() {
    for (block, fits) in [(512, true), (4096, true), (8192, false)] {
        let (arena, (disk, control)) = (volume_fixture::arena_with(4, LOAD as u32), wide(QUEUE));
        control.set_block_size(block);
        let made = catch_unwind(AssertUnwindSafe(|| loaded(disk, &arena)));
        assert_eq!((made.is_ok(), control.driver_calls()), (fits, 0), "{block}");
    }
    let (disk, control) = wide(QUEUE);
    control.set_block_size(8192);
    assert_eq!(Timing::over(disk, None, DRAIN).loads(), 0);
}

#[test]
fn an_unproven_stop_and_an_unwinding_submit_leave_the_load_s_buffers_in_custody() {
    let (arena, (disk, control)) = (volume_fixture::arena_with(4, LOAD as u32), wide(QUEUE));
    let mut timing = loaded(disk, &arena);
    timing.drain = Patience::Polls(0);
    timing.refill();
    let read = (CommandToken::from_raw(1), Operation::Read, IO_UNIT as u32);
    timing.started(read, Instant::now());
    for mode in [QuiesceMode::Failed(Some(5)), QuiesceMode::Unproven] {
        control.set_quiesce(mode);
        assert_ne!(timing.quiesce(), QuiesceStatus::Stopped);
        let failed = timing.span.borrow().failed_loads;
        assert_eq!((timing.loads(), timing.timed.len(), failed), (LOAD, 1, 0));
    }
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(timing.quiesce(), QuiesceStatus::Stopped);
    drop(timing);
    let free = || arena.report(PoolKind::ReceiveWrite).free;
    assert_eq!(free(), LOAD as u32);
    let (disk, control) = wide(QUEUE);
    let mut timing = loaded(disk, &arena);
    control.unwind_next(Some(Unwind::Submit));
    assert!(catch_unwind(AssertUnwindSafe(|| timing.refill())).is_err());
    assert_eq!(timing.loads(), 1);
    drop(timing);
    assert_eq!(
        free(),
        0,
        "a read of unknown outcome keeps the load's buffers"
    );
}

#[test]
fn an_unwinding_pick_hands_on_what_it_took_and_later_picks_the_rest() {
    let (arena, (disk, control)) = (volume_fixture::arena_with(4, LOAD as u32), wide(QUEUE));
    let mut timing = loaded(disk, &arena);
    let buffers = [0, 1].map(|_| arena.acquire(PoolKind::ReadResponse).unwrap());
    for (token, buffer) in (0..).zip(&buffers) {
        // SAFETY: `buffers` outlives `timing`'s commands, and the test leaves its bytes untouched.
        unsafe { sent(&mut timing, (token, Some(Operation::Read)), buffer) }.unwrap();
    }
    timing.refill();
    let held = (1..LOAD as u64).map(|at| CommandToken::from_raw(LOAD_TOKEN | at));
    held.clone().for_each(|token| control.hold(token));
    control.tick(64);
    control.tick(64);
    assert_eq!(control.deliverable(), 3);
    let mut returned = Vec::new();
    let mut pick = |timing: &mut Timing<'_, SimDisk>, room| {
        let mut out = Vec::with_capacity(4);
        let mut sink = CompletionSink::new(&mut out, room);
        let ended = catch_unwind(AssertUnwindSafe(|| timing.pick_completions(&mut sink)));
        returned.extend(out.iter().map(|ended| ended.token.raw()));
        (ended.is_err(), returned.len() + LOAD - timing.loads())
    };
    control.unwind_next(Some(Unwind::Pushed));
    assert_eq!(pick(&mut timing, 1), (true, 1));
    control.unwind_next(Some(Unwind::Pushed));
    assert_eq!(pick(&mut timing, 4), (true, 3));
    assert_eq!(
        timing.loads(),
        LOAD - 1,
        "an unwinding pick sends no load read"
    );
    assert_eq!(pick(&mut timing, 4), (false, 2));
    returned.sort_unstable();
    assert_eq!(returned, [0, 1]);
    held.for_each(|token| control.release(token));
    drained(&mut timing, &control);
}

#[test]
fn a_failed_load_read_is_counted_and_kept_from_the_caller() {
    let (arena, (disk, control)) = (volume_fixture::arena_with(4, LOAD as u32), wide(QUEUE));
    let mut timing = loaded(disk, &arena);
    timing.refill();
    control.fault(
        CommandToken::from_raw(LOAD_TOKEN | 7),
        Fault::Status(FAILED),
    );
    assert!(drained(&mut timing, &control).is_empty());
    let span = timing.span.borrow();
    assert_eq!((span.failed_loads, span.commands, span.returned), (1, 0, 0));
}

#[test]
fn a_quiesce_of_a_lost_or_stalled_device_keeps_the_load_s_buffers_until_the_driver_stops() {
    let arena = volume_fixture::arena_with(4, 4 + LOAD as u32);
    let mut rig = bare(&arena);
    let free = || arena.report(PoolKind::ReceiveWrite).free;
    let bootstrap = arena.acquire(PoolKind::ReadResponse).unwrap();
    for lost in [true, false] {
        // SAFETY: `bootstrap` outlives the driver, and the test leaves its bytes untouched.
        let (mut disk, control) = unsafe { in_flight(&mut rig, &bootstrap) };
        assert_eq!((control.outstanding(), free()), (LOAD + 1, 4));
        assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
        control.set_quiesce(QuiesceMode::Reset);
        match lost {
            true => control.set_gone(),
            false => control.set_halted(true),
        }
        let asked = (1..=1 << 13)
            .find(|_| {
                let stopped = disk.quiesce() == QuiesceStatus::Stopped;
                assert!(stopped || free() == 4, "a buffer left ahead of the stop");
                stopped
            })
            .unwrap();
        assert_eq!(asked == 1, lost, "asked {asked} times");
        assert_eq!((disk.loads(), disk.timed.len()), (0, 0));
        assert_eq!(disk.span.borrow().failed_loads, LOAD as u64);
        assert_eq!((rig.stop_driver(disk), free()), (Ok(()), 4 + LOAD as u32));
    }
}

/// # Safety
///
/// The caller must keep `bootstrap` acquired and reserve its bytes for the driver's exclusive access until the returned driver stops or its control drops the pending commands.
unsafe fn in_flight<'a>(
    rig: &mut TimingRig<Sim<'a>>,
    bootstrap: &Buffer<'_>,
) -> (Timing<'a, <Sim<'a> as Rig<'a>>::Disk>, SimControl) {
    let load = Load::new(rig.arena(), &(0..1 << 20), u32::from(QUEUE)).unwrap();
    let disk = rig.rig.started(&ServingAuthority::fixture()).unwrap();
    let mut disk = Timing::over(disk, Some(load), DRAIN);
    disk.load.as_mut().unwrap().admitted = true;
    disk.refill();
    // SAFETY: The caller upholds `in_flight`'s buffer-access requirement.
    unsafe { sent(&mut disk, (1, Some(Operation::Read)), bootstrap) }.unwrap();
    let control = rig.rig.control().unwrap().clone();
    (disk, control)
}

#[test]
fn a_stop_with_commands_in_flight_frees_the_load_s_buffers_behind_a_proven_end_alone() {
    let reset = Some(QuiesceMode::Reset);
    let rows = [
        (true, reset, false, true),
        (false, reset, false, true),
        (true, reset, true, false),
        (true, None, false, false),
        (false, Some(QuiesceMode::Unproven), false, false),
    ];
    for (gone, quiesce, refuses, freed) in rows {
        let row = (gone, quiesce, refuses);
        let arena = volume_fixture::arena_with(4, 4 + LOAD as u32);
        let bootstrap = arena.acquire(PoolKind::ReadResponse).unwrap();
        let mut rig = bare(&arena);
        (rig.rig.quiesce, rig.rig.stop_refuses) = (quiesce, refuses);
        // SAFETY: `bootstrap` outlives the driver, and the test leaves its bytes untouched.
        let (disk, control) = unsafe { in_flight(&mut rig, &bootstrap) };
        match gone {
            true => control.set_gone(),
            false => control.set_halted(true),
        }
        let calls = control.driver_calls();
        let cut = rig.stop_driver(disk).unwrap_err();
        let missing = "121 commands never returned";
        assert!(cut.what.contains(missing), "{row:?}: {cut:?}");
        assert_eq!(cut.unproven, quiesce != reset, "{row:?}: {cut:?}");
        let polls = control.driver_calls() - calls;
        assert_eq!(polls > 1 << 12, !gone, "{row:?}: {polls} calls");
        assert_eq!(control.outstanding() == 0, quiesce == reset, "{row:?}");
        let free = arena.report(PoolKind::ReceiveWrite).free;
        assert_eq!(free, if freed { 4 + LOAD as u32 } else { 4 }, "{row:?}");
        assert_eq!((rig.rig.stops, rig.rig.contained), (1, 0), "{row:?}");
        control.drop_pending();
    }
}

#[test]
fn a_short_queue_and_an_atomic_nvme_area_are_refused_ahead_of_the_first_write() {
    let loads = [63, 64, 96, 127, 128, 256].map(load_under);
    assert_eq!(loads, [55, 56, 88, 119, 120, 120]);
    let atomic = |capacity: u64| {
        Some(AttachFacts {
            block_write: BlockWrite::Atomic,
            ..volume_fixture::facts_for(capacity, 131_072)
        })
    };
    simulated((DeviceKind::Nvme, 4096), |rig, (held, shape)| {
        let first = |rig: &TimingRig<Sim<'_>>| rig.rig.media.borrow()[..IO_UNIT].to_vec();
        rig.rig.media.borrow_mut()[..IO_UNIT].fill(7);
        for (grant, facts, why) in [
            (63, None, "queue 63 under 64"),
            (64, Some(atomic as Facts), "nvme: an atomic area"),
        ] {
            (rig.rig.grant, rig.rig.facts) = (Some(grant), facts);
            let stops = rig.rig.stops;
            let cut = prepared(rig, held, shape).unwrap_err();
            assert!(cut.what.contains(why), "{cut:?}");
            assert_eq!((first(rig), rig.rig.stops), (vec![7; IO_UNIT], stops + 1));
        }
        rig.rig.facts = None;
        prepared(rig, held, shape).unwrap();
        assert_eq!(first(rig), [0; IO_UNIT]);
        rig.rig.grant = Some(63);
        let stops = rig.rig.stops;
        let (spans, verdict) = run(rig, DeviceKind::Nvme, (held, shape));
        let short = |why: &String| why.contains("queue 63 under 64");
        assert!(verdict.as_ref().is_err_and(short), "{verdict:?}");
        assert_eq!((spans.len(), rig.rig.stops), (0, stops + 1));
        rig.rig.grant = Some(96);
        let (spans, verdict) = run(rig, DeviceKind::Nvme, (held, shape));
        assert_eq!(verdict, Ok(()));
        let loads: Vec<_> = spans
            .iter()
            .map(|span| (span.queue, span.least_load))
            .collect();
        assert_eq!(loads, [(96, Some(88)); 4]);
        let counts: Vec<u64> = spans.iter().map(|span| span.commands).collect();
        assert_eq!(counts, [17, 28, 69, 20]);
    });
}

#[test]
fn a_run_that_fails_part_way_keeps_the_spans_it_timed() {
    simulated((DeviceKind::Hdd, 16_384), |rig, (held, shape)| {
        prepared(rig, held, shape).unwrap();
        rig.rig.stop_refused_at = Some(rig.rig.stops + 2);
        let (spans, verdict) = run(rig, DeviceKind::Hdd, (held, shape));
        assert_eq!(verdict, Err("stop-driver".to_owned()));
        let commands: Vec<u64> = spans.iter().map(|span| span.commands).collect();
        assert_eq!((commands, rig.rig.contained), (vec![9, 15], 0));
    });
}

#[test]
fn a_raw_write_fits_the_device_s_transfer_and_its_range() {
    let platform = TestPlatform::heap(4096);
    let arena = volume_fixture::pools_with(platform, (4, 16_384), (8, 65_536), 4096, 0);
    let mut rig = TimingRig::new(
        (Sim::new(&arena, 1 << 20), DeviceKind::Hdd),
        || 0,
        0..1 << 20,
    );
    rig.rig.grant = Some(u32::from(QUEUE));
    let bytes: Vec<u8> = (0..53_248_u32).map(|at| (at / 7) as u8 | 1).collect();
    write(&mut rig, [(8192, bytes.clone())]).unwrap();
    let media = rig.rig.media.borrow();
    assert!(media[8192..61_440] == bytes[..]);
    assert!(
        media[..8192]
            .iter()
            .chain(&media[61_440..])
            .all(|&byte| byte == 0)
    );
}

#[test]
fn a_raw_write_that_never_returns_asks_for_a_stop_ahead_of_containment() {
    let arena = volume_fixture::arena_with(4, 4);
    for (quiesce, contained) in [(QuiesceMode::Reset, 0), (QuiesceMode::Unproven, 1)] {
        let mut rig = bare(&arena);
        (rig.rig.halted, rig.rig.quiesce) = (true, Some(quiesce));
        let cut = write(&mut rig, [(0, vec![1; IO_UNIT])]).unwrap_err();
        assert_eq!(
            (cut.unproven, rig.rig.contained),
            (contained == 1, contained),
            "{cut:?}"
        );
    }
}

#[test]
fn an_attach_with_no_room_for_the_load_and_an_open_of_another_end_stop_their_driver() {
    simulated((DeviceKind::Hdd, 16_384), |rig, (held, shape)| {
        prepared(rig, held, shape).unwrap();
        let stops = rig.rig.stops;
        let storage = shape.storage(false).unwrap();
        let authority = rig.authority().unwrap();
        let arena = rig.arena();
        let taken: Vec<_> =
            std::iter::from_fn(|| arena.acquire(PoolKind::ReceiveWrite).ok()).collect();
        let refused = rig.try_attach(&storage, authority).err().unwrap();
        assert_eq!((refused.code.as_str(), rig.spans.len()), ("load", 0));
        assert_eq!((rig.rig.stops, rig.rig.attached()), (stops + 1, false));
        drop(taken);
        let storages = Storages::default();
        let ended = opened(rig, (held, shape, &storages), |_| false).err();
        let ended = ended.expect("the open's end is refused");
        assert!(ended.what.starts_with("the open ended"), "{ended:?}");
        assert_eq!((rig.rig.stops, rig.rig.attached()), (stops + 2, false));
    });
}

#[test]
fn a_checkpoint_read_the_driver_refuses_for_good_refuses_the_run() {
    const SLOT_READ: u32 = 262_144;
    simulated((DeviceKind::Hdd, 16_384), |rig, (held, shape)| {
        prepared(rig, held, shape).unwrap();
        let devices = Rc::new(RefCell::new(Vec::new()));
        let started = Rc::clone(&devices);
        rig.rig.watch = Some(Box::new(move |control| {
            started.borrow_mut().extend(control.cloned());
        }));
        let (mut now, mut halted_for) = (0, 0);
        rig.now_us = Box::new(move || {
            now += 100;
            if let Some(control) = devices.borrow().get(3) {
                let reading = control.held().iter().any(|held| held.len == SLOT_READ);
                halted_for += u32::from(halted_for > 0 || reading);
                if halted_for == 2 {
                    control.refuse_next(SubmitRefusal {
                        reason: RefusalReason::InvalidRange,
                        code: None,
                    });
                }
                control.set_halted(halted_for > 0 && control.refused(Origin::Script) == 0);
            }
            now
        });
        let (spans, verdict) = run(rig, DeviceKind::Hdd, (held, shape));
        let refused = |why: &String| why.starts_with("refused: a timed command failed");
        assert!(verdict.as_ref().is_err_and(refused), "{verdict:?}");
        let counts = |span: &Span| (span.submitted, span.returned, span.refused_loads);
        assert_eq!(counts(&spans[2]), (spans[2].commands, spans[2].commands, 0));
        assert_eq!((spans.len(), spans[2].failed), (4, 1));
    });
}

#[test]
fn the_device_rig_refuses_an_authority_of_another_pair_ahead_of_its_driver() {
    let (setup, env) = (Setup::new(), Environment::detached());
    let state = setup.state.join("timed");
    private(&state);
    let lock = OwnerLock(crate::bind::OwnerLock::acquire(&state).unwrap());
    let arena = volume_fixture::arena();
    let nvme = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    let time = (Instant::now(), 0..1 << 20);
    let mut rig = cell((&env, &arena, &nvme), &lock, VecDeque::new(), time);
    let under = |pair| {
        let session = crate::storage::recovery::session_at(3, 0);
        ServingAuthority::fixture_pair_under(gate_fixture::limits(), session, pair)
    };
    for (authority, code) in [
        (under(gate_fixture::foreign()), "pair"),
        (ServingAuthority::fixture_standby(), "pair"),
        (under(own()), "registration"),
    ] {
        let refused = rig.rig.started(&authority).err().unwrap();
        assert_eq!((refused.code.as_str(), rig.rig.idle()), (code, true));
    }
}

fn private(dir: &Path) {
    std::fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
}

fn planted(dir: &Path) -> [std::path::PathBuf; 2] {
    let store = dir.join(crate::soak::STORE_DIR);
    private(&store);
    let files = [dir.join(state::OWNER), store.join("watermark")];
    for file in &files {
        let mut options = std::fs::OpenOptions::new();
        let mut file = options
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(file)
            .unwrap();
        std::io::Write::write_all(&mut file, b"kept").unwrap();
    }
    files
}

#[test]
fn a_run_changes_the_locked_directory_and_not_one_that_took_its_name() {
    simulated((DeviceKind::Hdd, 16_384), |rig, (held, shape)| {
        let named = std::fs::read_link(held).unwrap();
        let aside = named.with_extension("aside");
        let own = planted(&named);
        std::fs::rename(&named, &aside).unwrap();
        private(&named);
        let others = planted(&named);
        prepared(rig, held, shape).unwrap();
        let kept = others.map(|file| std::fs::read(file).unwrap());
        assert_eq!(kept, [b"kept"; 2]);
        let gone = own.map(|file| aside.join(file.strip_prefix(&named).unwrap()).exists());
        assert_eq!(gone, [false; 2]);
        std::fs::remove_dir_all(&named).unwrap();
        std::fs::rename(&aside, &named).unwrap();
    });
}

#[test]
fn an_unproven_stop_leaves_the_mark_that_refuses_the_next_run() {
    let setup = Setup::new();
    let held = setup.lock.directory().anchored();
    let of = (held.as_path(), "6f2a9a1c-0000-4000-8000-000000000002");
    let marked = || held.join(UNSTOPPED).exists();
    let ran = tenured(of, || (marked(), Stopped::Clean)).unwrap();
    assert_eq!((ran, marked()), ((true, Stopped::Clean), false));
    let unproven = Stopped::Unproven("why".to_owned());
    let (_, stopped) = tenured(of, || ((), unproven.clone())).unwrap();
    assert_eq!((stopped, marked()), (unproven, true));
    let refused = tenured(of, || unreachable!("a marked directory starts no driver"));
    assert!(
        refused
            .map(|((), stopped)| stopped)
            .is_err_and(|refused| refused.is_marked())
    );
}

#[test]
fn a_run_is_refused_on_its_mark_and_its_values_ahead_of_the_environment() {
    let setup = Setup::new();
    let held = setup.lock.directory().anchored();
    let [boot, other] = [2, 3].map(|last| format!("6f2a9a1c-0000-4000-8000-00000000000{last}"));
    let mut nvme = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    (nvme.kind, nvme.pci) = (DeviceKind::Nvme, (0x1d0f, 0xcd01));
    let run = |boot: &str, device, commit: Option<&str>| {
        let nvme = NvmeBinding {
            pci: (0x1d0f, device),
            ..nvme.clone()
        };
        let var = |name: &str| {
            commit
                .filter(|_| name.ends_with("COMMIT"))
                .map(str::to_owned)
        };
        let started = Cell::new(false);
        let start = |shape: Shape| {
            started.set(true);
            shape.keys
        };
        let admitted = admitted((&held, boot), (var, &nvme), start);
        (admitted.map(|(_, keys)| keys), started.get())
    };
    let commit = "c".repeat(40);
    let whole = Some(commit.as_str());
    assert_eq!(run(&boot, 0xcd01, whole), (Ok(KEYS), true));
    let refused = [(0xcd01, None), (0xcd02, whole)].map(|(device, commit)| {
        let (admitted, started) = run(&boot, device, commit);
        (admitted.is_err(), started)
    });
    assert_eq!(refused, [(true, false); 2]);
    custody_begun(&held, &boot, true).unwrap();
    let (admitted, started) = run(&boot, 0xcd01, whole);
    assert!(admitted.is_err_and(|why| why.contains("unproven in this boot")) && !started);
    assert!(held.join(UNSTOPPED).exists());
    assert_eq!(run(&other, 0xcd01, whole), (Ok(KEYS), true));
}

#[test]
fn a_run_s_end_joins_its_reasons_prints_its_record_and_parks_behind_an_unproven_stop_alone() {
    let nvme = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    let given = Given {
        commit: "c".repeat(40),
        keys: KEYS,
        burst: None,
    };
    let shape = shape(nvme.kind, (BYTES, KEYS), None);
    let slow = || Err("slow".to_owned());
    let torn = |of: fn(String) -> Stopped| of("torn".to_owned());
    let rows = [
        (Ok(()), Stopped::Clean, None, false),
        (slow(), Stopped::Clean, Some("slow"), false),
        (
            Ok(()),
            torn(Stopped::Unfinished),
            Some("Unfinished(\"torn\")"),
            false,
        ),
        (
            slow(),
            torn(Stopped::Unfinished),
            Some("slow; Unfinished(\"torn\")"),
            false,
        ),
        (
            Ok(()),
            torn(Stopped::Unproven),
            Some("Unproven(\"torn\")"),
            true,
        ),
        (
            slow(),
            torn(Stopped::Unproven),
            Some("slow; Unproven(\"torn\")"),
            true,
        ),
    ];
    for (verdict, stopped, why, parks) in rows {
        let said = Rc::new(RefCell::new(Vec::new()));
        let (printed, parked) = (Rc::clone(&said), Rc::clone(&said));
        connect::HELD.set(Some(Box::new(move |why| {
            parked.borrow_mut().push(why.to_owned());
            std::panic::panic_any("parked");
        })));
        let ended = catch_unwind(AssertUnwindSafe(|| {
            let ran = (Vec::new(), verdict);
            let print = |line| printed.borrow_mut().push(line);
            reported((&given, &nvme, &shape), ran, stopped, print)
        }));
        connect::HELD.set(None);
        assert_eq!(ended.is_err(), parks, "{why:?}");
        if let Ok(ended) = ended {
            assert_eq!(ended.err().as_deref(), why);
        }
        let said = said.borrow();
        let record = said[0].strip_prefix("\nobserve: ").unwrap();
        let record: serde_json::Value = serde_json::from_str(record).unwrap();
        assert_eq!(record["refused"].as_str(), why);
        let park = "the timed run's driver stop is unproven";
        assert_eq!(said[1..], [park][..usize::from(parks)]);
    }
}

#[test]
fn an_unwind_of_the_timed_run_parks_in_place_of_ending_the_process() {
    let (parks, parked) = std::sync::mpsc::channel();
    let ran = std::thread::spawn(move || {
        connect::HELD.set(Some(Box::new(move |why| {
            parks.send(why.to_owned()).unwrap();
        })));
        drop(HoldOnUnwind);
        let _guard = HoldOnUnwind;
        panic!("a check of the run fails");
    });
    let why = parked.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(why, "the timed run unwound with its driver's stop unproven");
    assert!(!ran.is_finished());
}

const CLEAR: (u64, u32) = (3 << 17, 1 << 18);

fn passing() -> [Span; 4] {
    [17, 28, 69, 20].map(|commands| Span {
        commands,
        returned: commands,
        submitted: commands,
        queue: 128,
        transfer: 1 << 20,
        least_load: Some(LOAD),
        area: Some((BlockWrite::Sealed, 512)),
        throttled: 1,
        cold_root: true,
        longest: Duration::from_millis(7500),
        ..Span::default()
    })
}

#[test]
fn the_verdict_refuses_each_run_outside_the_gate() {
    type Fault = fn(&mut Span);
    let counted: Fault = |span| {
        (span.commands, span.submitted) = (span.commands + 1, span.submitted + 1);
        span.returned += 1;
    };
    let none: Fault = |span| (span.commands, span.submitted, span.returned) = (0, 0, 0);
    let (each, ends) = ([0, 1, 2, 3].as_slice(), [0, 3].as_slice());
    let faults: [(&str, &[usize], Fault); 17] = [
        ("another count", ends, counted),
        ("another count", ends, |span| span.transfer = 1 << 17),
        ("another count", each, none),
        ("differs", each, |span| span.submitted += 1),
        ("differs", each, |span| span.returned -= 1),
        ("a timed command failed", each, |span| span.failed = 1),
        ("fewer load reads", each, |span| {
            span.least_load = Some(LOAD - 1)
        }),
        ("fewer load reads", each, |span| span.least_load = None),
        ("fewer load reads", each, |span| {
            (span.queue, span.least_load) = (96, Some(87))
        }),
        ("a load read failed", each, |span| span.failed_loads = 1),
        ("refused a load read", each, |span| span.refused_loads = 1),
        ("no command", each, |span| span.stale = 1),
        ("throttled", &[1, 2], |span| span.throttled = 0),
        ("cold root", &[2], |span| span.cold_root = false),
        ("margin", each, |span| {
            span.longest += Duration::from_nanos(1)
        }),
        ("no attach facts", each, |span| span.area = None),
        ("an atomic area", each, |span| {
            span.area = Some((BlockWrite::Atomic, 4096))
        }),
    ];
    let kind = DeviceKind::Nvme;
    assert_eq!(judged(kind, CLEAR, &passing()), Ok(()));
    assert_eq!(
        judged(kind, CLEAR, &passing()[1..]),
        Err("3 attaches".to_owned())
    );
    for at in 0..4 {
        let mut spans = passing();
        (spans[at].queue, spans[at].least_load) = (96, Some(88));
        assert_eq!(
            judged(kind, CLEAR, &spans),
            Ok(()),
            "a grant of 96 at attach {at}"
        );
    }
    for (why, refused_at, fault) in faults {
        for (at, attach) in Attach::ALL.into_iter().enumerate() {
            let name = attach.name();
            let mut spans = passing();
            fault(&mut spans[at]);
            let verdict = judged(kind, CLEAR, &spans);
            let refused = (verdict.as_ref())
                .is_err_and(|verdict| verdict.starts_with(name) && verdict.contains(why));
            assert_eq!(
                refused,
                refused_at.contains(&at),
                "{why} at {name}: {verdict:?}"
            );
            assert_eq!(verdict.is_err(), refused, "{why} at {name}: {verdict:?}");
        }
    }
}

#[test]
fn a_run_starts_with_its_commit_a_bounded_key_count_and_the_burst_balance_of_an_st1_volume() {
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let upper = "0123456789ABCDEF0123456789abcdef01234567";
    let letter = "g123456789abcdef0123456789abcdef01234567";
    let (nvme, hdd) = ((DeviceKind::Nvme, 0xcd01), (DeviceKind::Hdd, 0x8061));
    let ebs = (DeviceKind::Ebs, 0x8061);
    let cases = [
        (nvme, commit, None, None, Some((32_768, None))),
        (nvme, commit, Some("32768"), None, Some((32_768, None))),
        (nvme, commit, Some("131072"), None, Some((131_072, None))),
        (nvme, commit, Some("131073"), None, None),
        (nvme, commit, Some("32767"), None, None),
        (nvme, commit, Some("\u{fffd}"), None, None),
        (nvme, &commit[1..], None, None, None),
        (nvme, upper, None, None, None),
        (nvme, letter, None, None, None),
        (nvme, commit, None, Some("95"), None),
        (ebs, commit, None, None, Some((32_768, None))),
        (ebs, commit, None, Some("95"), None),
        (hdd, commit, None, Some("90"), Some((32_768, Some(90.0)))),
        (hdd, commit, None, Some("100"), Some((32_768, Some(100.0)))),
        (
            hdd,
            commit,
            Some("131072"),
            Some("99.5"),
            Some((131_072, Some(99.5))),
        ),
        (hdd, commit, None, Some("89.9"), None),
        (hdd, commit, None, Some("100.1"), None),
        (hdd, commit, None, Some("+95"), None),
        (hdd, commit, None, Some("9.5e1"), None),
        (hdd, commit, None, None, None),
        ((DeviceKind::Hdd, 0xcd02), commit, None, Some("95"), None),
    ];
    for ((kind, device), commit, keys, burst, admitted) in cases {
        let mut nvme = crate::bind::mappings_tests::sample(None).nvme.unwrap();
        (nvme.kind, nvme.pci) = (kind, (0x1d0f, device));
        let var = |name: &str| match name {
            "KESTRIKE_DEADLINE_COMMIT" => Some(commit.to_owned()),
            "KESTRIKE_DEADLINE_KEYS" => keys.map(str::to_owned),
            "KESTRIKE_DEADLINE_BURST" => burst.map(str::to_owned),
            _ => None,
        };
        let case = (kind, device, commit, keys, burst);
        let given = Given::read(var, &nvme);
        let stated = given.as_ref().map(|given| (given.keys, given.burst));
        assert_eq!(stated.ok(), admitted, "{case:?}");
        if let Ok(given) = given {
            assert_eq!(given.commit, commit);
            let shape = shape(kind, (BYTES, given.keys), None);
            let checked = dry_checked(&shape, owner::ENGINE_BUDGET, Arena::Cell);
            assert_eq!(checked, Ok(()), "{case:?}");
        }
    }
}

#[test]
fn a_run_s_record_states_the_run_and_each_attach_s_own_figure() {
    let mut nvme = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    (nvme.kind, nvme.pci, nvme.capacity) = (DeviceKind::Hdd, (0x1d0f, 0x8061), 7 << 30);
    let given = Given {
        commit: "c".repeat(40),
        keys: 40_000,
        burst: Some(95.5),
    };
    let spans = [1, 2, 3, 4, 5].map(|at| Span {
        commands: at,
        returned: 100 + at,
        longest: Duration::from_nanos(10 + at),
        length: Duration::from_nanos(20 + at),
        throttled: 30 + at,
        queue: 40 + at as u32,
        least_load: Some(50 + at as usize),
        loads: 60 + at,
        failed_loads: 70 + at,
        refused_loads: 80 + at,
        ..Span::default()
    });
    let span = |at: u64, name: Option<&str>| {
        serde_json::json!({
            "span": name,
            "attach": at,
            "commands": at,
            "returned": 100 + at,
            "longest_wait_ns": 10 + at,
            "length_ns": 20 + at,
            "throttled_windows": 30 + at,
            "queue_granted": 40 + at,
            "load": 32 + at,
            "least_load": 50 + at,
            "load_reads": 60 + at,
            "failed_loads": 70 + at,
            "refused_loads": 80 + at,
        })
    };
    let shape = shape(DeviceKind::Hdd, (BYTES, 40_000), None);
    let recorded = |spans: &[Span], verdict| given.record(&nvme, (&shape, spans), &verdict);
    let named = ["cold", "warm", "refused", "fallback"].map(Some);
    let stated: Vec<_> = (1..).zip(named).map(|(at, name)| span(at, name)).collect();
    let whole = serde_json::json!({
        "commit": "cccccccccccccccccccccccccccccccccccccccc",
        "kind": "hdd",
        "pci": "1d0f:8061",
        "capacity": 7_516_192_768_u64,
        "bytes": 4_294_967_296_u64,
        "keys": 40_000,
        "buffer_bytes": 262_144,
        "burst_percent": 95.5,
        "queue_asked": 128,
        "load_asked": 120,
        "share_bytes": 134_217_728,
        "share_owners": 2,
        "share_interval_us": 1_000_000,
        "bound_ns": 30_000_000_000_u64,
        "margin": 4,
        "spans": stated,
        "refused": null,
    });
    assert_eq!(recorded(&spans[..4], Ok(())), whole);
    let part = recorded(&spans[..2], Err("why".to_owned()));
    assert_eq!(
        part["spans"],
        serde_json::json!([span(1, None), span(2, None)])
    );
    assert_eq!(part["refused"], "why");
    let over = recorded(&spans, Err("5 attaches".to_owned()));
    assert_eq!(over["spans"][4], span(5, None));
    let none = recorded(&[Span::default()], Err("why".to_owned()));
    assert!(none["spans"][0]["longest_wait_ns"].is_null());
}

#[test]
fn the_share_is_the_one_the_host_s_plan_states() {
    let sources = crate::oracle::guard_tests::workspace();
    let plan = sources
        .iter()
        .find(|(path, _)| path.ends_with("kestrike/src/host/plan.rs"));
    let stated = plan.unwrap().1.split("io: HostShare {").nth(1).unwrap();
    let stated: String = stated
        .split('}')
        .next()
        .unwrap()
        .split_whitespace()
        .collect();
    let of_owners = "bytes:share.saturating_mul(u64::from(owners)),interval:1_000_000,owners:u32::from(owners),";
    assert_eq!(stated, of_owners);
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd] {
        let (paced, _) = crate::storage::AttachShape::pass_share(kind);
        assert_eq!(paced, SHARE.bytes, "{kind}");
    }
    assert_eq!(crate::storage::AttachShape::SHARED_PASS.0, SHARE.bytes);
    assert_eq!(
        (SHARE.bytes, SHARE.interval, SHARE.owners),
        (64 << 20, 1_000_000, 1)
    );
    assert_eq!(
        (PACED.bytes, PACED.interval, PACED.owners),
        (128 << 20, 1_000_000, 2)
    );
    assert_eq!(window(131_072, 262_144), 131_072);
    assert_eq!(window(262_144, 196_608), 131_072);
}

#[test]
fn an_attach_and_a_record_read_that_fail_stop_the_loaded_driver() {
    simulated((DeviceKind::Hdd, 16_384), |rig, (held, shape)| {
        prepared(rig, held, shape).unwrap();
        let (budget, stops) = (std::mem::replace(&mut rig.rig.budget, 1), rig.rig.stops);
        let (spans, verdict) = run(rig, DeviceKind::Hdd, (held, shape));
        assert!(
            verdict.as_ref().is_err_and(|why| why.contains("Envelope")),
            "{verdict:?}"
        );
        assert_eq!(
            (spans.len(), rig.rig.stops, rig.rig.contained),
            (1, stops + 1, 0)
        );
        rig.rig.budget = budget;
        let reach = rig.rig.reach.as_mut().unwrap();
        let mut draw = std::mem::replace(&mut reach.draw, Box::new(|| unreachable!()));
        reach.draw = Box::new(move || {
            let drawn = draw();
            drop(draw());
            drawn
        });
        let (spans, verdict) = run(rig, DeviceKind::Hdd, (held, shape));
        let failed = rig
            .failed
            .clone()
            .expect("the superseded record's read fails");
        assert!(
            verdict
                .as_ref()
                .is_err_and(|why| why.contains(&format!("{failed:?}"))),
            "{verdict:?}"
        );
        assert_eq!(
            (spans.len(), rig.rig.stops, rig.rig.contained),
            (2, stops + 2, 0)
        );
    });
}

#[test]
fn the_timing_driver_meets_the_disk_contract_and_forwards_the_reservation_methods() {
    let (disk, control) = volume_fixture::attached(config_for(7));
    let mut timing = Timing::over(disk, None, Patience::Polls(0));
    let arena = volume_fixture::arena_with(timing.geometry().queue_depth, 4);
    control.set_quiesce(QuiesceMode::Reset);
    // SAFETY: the simulated device reaches the buffers only on this thread inside driver and control calls, so an unwind leaves no access in flight.
    unsafe {
        crate::storage::device::disk_contract::meets_the_disk_contract(
            &mut timing,
            &arena,
            Duration::ZERO,
            || control.tick(u32::MAX),
        );
    }
    let (disk, _) = volume_fixture::attached(config_for(7));
    let (disk, registry) = gate_fixture::reserving(disk);
    let mut timing = Timing::over(disk, None, DRAIN);
    assert_eq!(timing.reservation_limits(), Some(gate_fixture::limits()));
    registry.borrow_mut().report_check = Some(ReportError::DuplicateKey);
    let checked = timing.check_reservation_report(&[]);
    assert_eq!(checked, Err(ReportError::DuplicateKey));
    registry.borrow_mut().report_check = None;
    timing.service();
    timing.admit_medium(&Fenced::assumed());
    let seen = (
        registry.borrow().services,
        registry.borrow().admissions.len(),
    );
    assert_eq!(seen, (1, 1));
    let arena = gate_fixture::arena();
    let span = Rc::clone(&timing.span);
    let mut budget = EngineBudget::new(usize::MAX);
    let mut table = CommandTable::new(timing, &arena, 4, &mut budget)
        .ok()
        .unwrap();
    let report = ReservationCommand::Report { not_before: 0 };
    let token = table.submit_reservation(report, 0).unwrap();
    assert_eq!(registry.borrow().log, [report]);
    let mut out = Vec::with_capacity(4);
    table.poll(&mut out);
    assert!(matches!(out[..], [Terminal::Reservation { token: ended, .. }] if ended == token));
    let span = span.borrow();
    assert_eq!((span.commands, span.returned), (0, 0));
}

#[test]
fn the_timing_driver_passes_its_driver_s_reach_drained_word_and_loss_through() {
    reports::<Timing<'_, SimDisk>>(|| {
        let (disk, control) = sim(config_for(7));
        Subject::simulated(Timing::over(disk, None, DRAIN), control)
    });
    let (disk, control) = sim(config_for(7));
    let timing = Timing::over(disk, None, DRAIN);
    assert!(timing.single_reach().is_none());
    control.state_single_reach(own(), binding::Reach::Attached);
    let stated = timing.single_reach();
    let stated = stated.map(|stated| (stated.own(), stated.reach()));
    assert_eq!(stated, Some((own(), binding::Reach::Attached)));
    {
        let (arena, (disk, control)) = (volume_fixture::arena(), sim(config_for(7)));
        let timing = Timing::over(disk, None, DRAIN);
        let mut budget = EngineBudget::new(usize::MAX);
        let mut table = CommandTable::new(timing, &arena, 2, &mut budget)
            .ok()
            .unwrap();
        for _ in 0..2 {
            let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
            table.submit_read(buffer, block()).unwrap();
        }
        control.tick(64);
        let mut polled = || table.poll(&mut Vec::with_capacity(1));
        let (first, second) = (polled(), polled());
        assert_eq!((first.delivered, first.drained), (1, false));
        assert_eq!((second.delivered, second.drained), (1, true));
    }
    let (arena, (disk, control)) = (volume_fixture::arena_with(4, LOAD as u32), wide(QUEUE));
    let load = Load::new(&arena, &(0..1 << 20), u32::from(QUEUE)).unwrap();
    let timing = Timing::over(disk, Some(load), DRAIN);
    let mut budget = EngineBudget::new(usize::MAX);
    let mut table = CommandTable::new(timing, &arena, 2, &mut budget)
        .ok()
        .unwrap();
    for _ in 0..2 {
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        table.submit_read(buffer, block()).unwrap();
    }
    control.tick(64);
    let mut polled = || table.poll(&mut Vec::with_capacity(1));
    let (first, second) = (polled(), polled());
    assert_eq!((first.delivered, first.drained), (1, false));
    assert_eq!((second.delivered, second.drained), (1, true));
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    table.submit_read(buffer, block()).unwrap();
    control.tick(64);
    // After the second poll reports `drained = true`, the scripted refusal leaves one load read unsent.
    // `poll_arrived` leaves the load read pending for the next ordinary poll and reports `drained = false` over
    // the third read's ready completion.
    control.refuse_next(REFUSED);
    table.admit_medium(&Fenced::assumed());
    let reads = || control.accepted(Operation::Read);
    assert_eq!(
        (control.deliverable(), reads()),
        (1, 3 + LOAD - 1),
        "premise: the third read's completion is ready and one load read is unsent"
    );
    let mut out = Vec::with_capacity(1);
    let (reaped, taken) = table.poll_arrived(&mut out);
    assert_eq!(
        (taken, reaped.delivered, out.len(), reads()),
        (0, 0, 0, 3 + LOAD - 1),
        "the reaping pick takes no entry, hands nothing over and sends no load read"
    );
    assert!(
        !reaped.drained,
        "the reaping pick polled no device, so the drained word of the ordinary pick ahead of it is stale"
    );
    let third = table.poll(&mut out);
    assert_eq!(
        (third.delivered, third.drained, reads()),
        (1, true, 3 + LOAD),
        "the next ordinary pick hands over the third read, reads its driver's word and sends the unsent load read"
    );
    drop(out);
    table.close();
    let timing = table
        .disk_mut()
        .expect("the closed table has no command out and lends its driver");
    drained(timing, &control);
    drop(table);
    assert!(
        arena.release().is_ok(),
        "the load's reads ended at the driver, so every buffer came back"
    );
}

#[test]
fn the_timing_driver_times_a_write_list_as_one_write_and_counts_no_failure_for_a_driver_that_takes_none()
 {
    use crate::storage::device::sim::Mode;
    use crate::storage::{Refusal, RefusalReason};
    let arena = volume_fixture::arena();
    let modeled = Mode::Modeled {
        backing_len: arena.backing().extent(),
    };
    let listed = |mode: Mode| {
        let (disk, control) = sim(SimConfig {
            mode,
            ..config_for(7)
        });
        let timing = Timing::over(disk, None, DRAIN);
        let span = Rc::clone(&timing.span);
        let mut budget = EngineBudget::new(usize::MAX);
        let mut table = CommandTable::new(timing, &arena, 2, &mut budget)
            .ok()
            .unwrap();
        let packet = arena.acquire(PoolKind::ReadResponse).unwrap();
        let piece = packet.source(IO_UNIT..2 * IO_UNIT).unwrap();
        let mut holds = crate::storage::device::ListRun::with_capacity(1);
        assert!(table.list(&mut holds, piece.hold().unwrap()).is_ok());
        let lead = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let two = DeviceRange::new(0, 2 * IO_UNIT as u32).unwrap();
        let sent = table
            .submit_write_list(lead, IO_UNIT as u32, &mut holds, 0..0, two)
            .map(|_| ())
            .map_err(|rejected| rejected.refusal);
        control.tick(64);
        table.poll(&mut Vec::with_capacity(2));
        let span = span.borrow();
        (sent, span.commands, span.returned, span.failed)
    };
    assert_eq!(listed(Mode::Direct), (Ok(()), 1, 1, 0));
    let unsupported = Refusal::Device(SubmitRefusal {
        reason: RefusalReason::Unsupported,
        code: None,
    });
    assert_eq!(
        listed(modeled),
        (Err(unsupported), 0, 0, 0),
        "the caller sends the list's bytes as one write, which is the timed command"
    );
}

#[test]
fn the_timing_driver_defines_each_method_of_the_disk_trait() {
    let methods = |file: &str, head: &str| -> std::collections::BTreeSet<String> {
        let sources = crate::oracle::guard_tests::workspace();
        let (_, text) = sources
            .iter()
            .find(|(path, _)| path.ends_with(file))
            .unwrap();
        let body = text
            .split(head)
            .nth(1)
            .unwrap()
            .split("\n}\n")
            .next()
            .unwrap();
        let heads = body
            .lines()
            .map(|line| line.trim_start().trim_start_matches("unsafe "));
        let names = heads.filter_map(|line| line.strip_prefix("fn ")?.split('(').next());
        names.map(str::to_owned).collect()
    };
    let stated = methods("storage/device/disk.rs", "pub unsafe trait Disk {");
    let own = "unsafe impl<D: Disk> Disk for Timing<'_, D> {";
    let mut defined = methods("warm_cycle/bootstrap_deadline.rs", own);
    let shared = "macro_rules! forward_single_reach {";
    defined.append(&mut methods("cell/binding.rs", shared));
    assert!(
        stated.len() > 10 && defined == stated,
        "{stated:?} {defined:?}"
    );
}
