//! The timing driver, its rig and its verdict over the simulated device.

use std::cell::Cell;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::super::cell::measure::UNSTOPPED;
use super::super::super::cell::sim::{Sim, SingleReach};
use super::super::super::cell::state;
use super::*;
use crate::bind::authority_tests::Setup;
use crate::storage::device::loss_pairing::{Subject, reports};
use crate::storage::device::sim::{
    Fault, QuiesceMode, SimConfig, SimControl, SimDisk, Unwind, sim,
};
use crate::storage::gate_fixture::{self, own};
use crate::storage::volume_fixture::{self, OneBlock, Unit, config_for};
use crate::storage::{RefusalReason, ServingAuthority};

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
}

const DRAIN: Patience = Patience::Polls(1 << 12);

fn simulated<T>(
    (kind, unit): (DeviceKind, u32),
    act: impl FnOnce(&mut TimingRig<Sim<'_>>, (&Path, &Shape)) -> T,
) -> T {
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
    let mut rig = TimingRig::new(sim, ticks, load_span(&shape, 1 << 20).unwrap());
    act(&mut rig, (&held, &shape))
}

fn counted(layout: (DeviceKind, u32), counts: [u64; 4]) {
    let (spans, verdict) = simulated(layout, |rig, (held, shape)| {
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
    counted((DeviceKind::Nvme, 4096), [8, 28, 66, 13]);
}

#[test]
fn the_opens_over_an_atomic_area_time_every_counted_command() {
    counted((DeviceKind::Hdd, 16_384), [5, 15, 28, 4]);
}

#[test]
fn the_opens_over_an_atomic_area_of_smaller_blocks_time_the_scan_s_reads_too() {
    counted((DeviceKind::Hdd, 4096), [11, 21, 34, 10]);
}

#[test]
fn the_opens_of_a_shared_volume_time_every_counted_command() {
    counted((DeviceKind::Ebs, 16_384), [5, 15, 28, 4]);
}

thread_local! {
    static BASE: Instant = Instant::now();
    static AT_MS: Cell<u64> = const { Cell::new(0) };
}

fn scripted() -> Instant {
    BASE.with(|base| *base) + Duration::from_millis(AT_MS.get())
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
    let span = Rc::clone(&timing.span);
    let mut budget = EngineBudget::new(usize::MAX);
    let mut table = CommandTable::new(timing, &arena, 2, &mut budget)
        .ok()
        .unwrap();
    let buffer = |kind| arena.acquire(kind).unwrap();
    let seen = || {
        let span = span.borrow();
        let ms = |time: Duration| time.as_millis();
        (
            span.commands,
            span.returned,
            ms(span.longest),
            ms(span.length),
        )
    };
    let mut out = Vec::with_capacity(2);
    control.refuse_next(REFUSED);
    assert!(
        table
            .submit_write(buffer(PoolKind::ReceiveWrite), block())
            .is_err()
    );
    assert_eq!(seen(), (0, 0, 0, 0));
    let late = table
        .submit_write(buffer(PoolKind::ReceiveWrite), block())
        .unwrap();
    control.hold(late);
    AT_MS.set(10);
    table
        .submit_read(buffer(PoolKind::ReadResponse), block())
        .unwrap();
    control.tick(64);
    assert_eq!(control.deliverable(), 1);
    AT_MS.set(60);
    table.poll(&mut out);
    assert_eq!(seen(), (2, 1, 50, 60));
    AT_MS.set(110);
    control.release(late);
    control.tick(64);
    assert_eq!(control.deliverable(), 1);
    AT_MS.set(160);
    out.clear();
    table.poll(&mut out);
    assert_eq!(seen(), (2, 2, 160, 160));
    out.clear();
    table
        .submit_read(buffer(PoolKind::ReadResponse), block())
        .unwrap();
    control.tick(64);
    AT_MS.set(165);
    table.poll(&mut out);
    assert_eq!(seen(), (3, 3, 160, 165));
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

fn sent(
    timing: &mut Timing<'_, SimDisk>,
    (token, op): (u64, Option<Operation>),
    buffer: &Buffer<'_>,
) -> Result<(), SubmitRefusal> {
    let (token, memory) = (
        CommandToken::from_raw(token),
        buffer.range(IO_UNIT as u32).unwrap(),
    );
    let report = ReservationCommand::Report { not_before: 0 };
    // SAFETY: the simulated device reaches `buffer` only on this thread inside driver and control calls, so an unwind from a failed assertion leaves no access in flight.
    unsafe {
        match op {
            Some(Operation::Read) => timing.submit_read(token, block(), memory),
            Some(_) => timing.submit_write(token, block(), memory),
            None => timing.submit_reservation(token, report, memory),
        }
    }
}

#[test]
fn a_caller_s_token_with_the_load_s_bit_never_reaches_the_driver() {
    let (arena, (disk, control)) = (volume_fixture::arena(), sim(config_for(7)));
    let mut timing = Timing::over(disk, None, DRAIN);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    for op in [Some(Operation::Read), Some(Operation::Write), None] {
        let command = (LOAD_TOKEN | 500, op);
        let refused = catch_unwind(AssertUnwindSafe(|| sent(&mut timing, command, &buffer)));
        assert!(refused.is_err(), "{op:?}: {refused:?}");
        assert_eq!(
            (control.outstanding(), timing.span.borrow().commands),
            (0, 0)
        );
    }
}

#[test]
fn a_refused_load_read_leaves_its_slot_free_for_the_next_refill() {
    let (arena, (disk, control)) = (volume_fixture::arena_with(4, LOAD as u32), wide(QUEUE));
    let mut timing = loaded(disk, &arena);
    control.refuse_next(REFUSED);
    timing.refill();
    assert_eq!(
        (timing.loads(), control.outstanding()),
        (LOAD - 1, LOAD - 1)
    );
    timing.refill();
    assert_eq!((timing.loads(), control.outstanding()), (LOAD, LOAD));
    drained(&mut timing, &control);
}

fn drained(timing: &mut Timing<'_, SimDisk>, control: &SimControl) {
    timing.span.borrow_mut().rested = true;
    while timing.waits() {
        control.tick(64);
        let mut out = Vec::with_capacity(8);
        timing.pick_completions(&mut CompletionSink::new(&mut out, 8));
    }
}

#[test]
fn an_unwinding_pick_hands_on_what_it_took_and_later_picks_the_rest() {
    let (arena, (disk, control)) = (volume_fixture::arena_with(4, LOAD as u32), wide(QUEUE));
    let mut timing = loaded(disk, &arena);
    let buffers = [0, 1].map(|_| arena.acquire(PoolKind::ReadResponse).unwrap());
    for (token, buffer) in (0..).zip(&buffers) {
        sent(&mut timing, (token, Some(Operation::Read)), buffer).unwrap();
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
    drained(&mut timing, &control);
    let span = timing.span.borrow();
    assert_eq!((span.failed_loads, span.commands, span.returned), (1, 0, 0));
}

#[test]
fn a_lost_or_stalled_device_reaches_the_driver_s_stop_and_keeps_its_buffers_until_then() {
    let arena = volume_fixture::arena_with(4, 4 + LOAD as u32);
    let mut rig = TimingRig::new(Sim::new(&arena, 1 << 20), || 0, 0..1 << 20);
    rig.rig.grant = Some(u32::from(QUEUE));
    let free = || arena.report(PoolKind::ReceiveWrite).free;
    let authority = ServingAuthority::fixture();
    let started = |rig: &mut TimingRig<Sim<'_>>| {
        let load = Load::new(&arena, &(0..1 << 20), u32::from(QUEUE)).unwrap();
        let mut disk = Timing::over(rig.rig.started(&authority).unwrap(), Some(load), DRAIN);
        disk.load.as_mut().unwrap().admitted = true;
        disk.refill();
        assert_eq!((disk.loads(), free()), (LOAD, 4));
        let bootstrap = (CommandToken::from_raw(1), Operation::Read, IO_UNIT as u32);
        disk.started(bootstrap, Instant::now());
        (disk, rig.rig.control().unwrap().clone())
    };
    for lost in [true, false] {
        let (mut disk, control) = started(&mut rig);
        assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
        control.set_quiesce(QuiesceMode::Reset);
        match lost {
            true => control.set_gone(),
            false => control.set_halted(true),
        }
        let asked = (1..=1 << 13)
            .find(|_| disk.quiesce() == QuiesceStatus::Stopped)
            .unwrap();
        assert_eq!(asked == 1, lost, "asked {asked} times");
        assert_eq!((disk.loads(), disk.timed.len()), (0, 0));
        assert_eq!(disk.span.borrow().failed_loads, LOAD as u64);
        assert_eq!((rig.stop_driver(disk), free()), (Ok(()), 4 + LOAD as u32));
    }
    for (refuses, kept) in [(false, 4 + LOAD as u32), (true, 4)] {
        let (disk, control) = started(&mut rig);
        control.set_gone();
        rig.rig.stop_refuses = refuses;
        let cut = rig.stop_driver(disk).unwrap_err();
        assert!(cut.what.contains("121 commands never returned"), "{cut:?}");
        assert_eq!(free(), kept, "the inner stop refuses: {refuses}");
    }
    assert_eq!((rig.rig.stops, rig.rig.contained), (4, 0));
}

#[test]
fn the_load_follows_a_short_queue_grant_and_one_under_64_is_refused() {
    let loads = [63, 64, 96, 127, 128, 256].map(load_under);
    assert_eq!(loads, [55, 56, 88, 119, 120, 120]);
    simulated((DeviceKind::Nvme, 4096), |rig, (held, shape)| {
        let before = rig.rig.media.borrow().clone();
        rig.rig.grant = Some(63);
        let cut = prepared(rig, held, shape).unwrap_err();
        assert!(cut.what.contains("queue 63 under 64"), "{cut:?}");
        assert!(*rig.rig.media.borrow() == before);
        rig.rig.grant = Some(96);
        prepared(rig, held, shape).unwrap();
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
        assert_eq!(counts, [8, 28, 66, 13]);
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
        assert_eq!((commands, rig.rig.contained), (vec![5, 15], 0));
    });
}

#[test]
fn a_raw_write_fits_the_device_s_transfer_and_its_range() {
    let platform = TestPlatform::heap(4096);
    let arena = volume_fixture::pools_with(platform, (4, 16_384), (8, 65_536), 4096, 0);
    let mut rig = TimingRig::new(Sim::new(&arena, 1 << 20), || 0, 0..1 << 20);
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
        let mut rig = TimingRig::new(Sim::new(&arena, 1 << 20), || 0, 0..1 << 20);
        rig.rig.grant = Some(u32::from(QUEUE));
        (rig.rig.halted, rig.rig.quiesce) = (true, Some(quiesce));
        let cut = write(&mut rig, [(0, vec![1; IO_UNIT])]).unwrap_err();
        assert_eq!(
            (cut.unproven, rig.rig.contained),
            (contained == 1, contained),
            "{cut:?}"
        );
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
    assert_eq!((ran, marked()), ((true, Ok(())), false));
    let unproven = Stopped::Unproven("why".to_owned());
    let (_, torn) = tenured(of, || ((), unproven)).unwrap();
    assert!(torn.is_err_and(|torn| torn.contains("why")) && marked());
    let refused = tenured(of, || unreachable!("a marked directory starts no driver"));
    assert!(
        refused
            .map(|((), torn)| torn)
            .is_err_and(|refused| refused.is_marked())
    );
}

fn passing() -> [Span; 4] {
    [8, 28, 66, 13].map(|commands| Span {
        commands,
        returned: commands,
        submitted: commands,
        queue: 128,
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
    let faults: [(&str, &[usize], Fault); 15] = [
        ("another count", ends, counted),
        ("another count", each, none),
        ("differs", each, |span| span.submitted += 1),
        ("differs", each, |span| span.returned -= 1),
        ("failed a timed command", each, |span| span.failed = 1),
        ("fewer load reads", each, |span| {
            span.least_load = Some(LOAD - 1)
        }),
        ("fewer load reads", each, |span| span.least_load = None),
        ("fewer load reads", each, |span| {
            (span.queue, span.least_load) = (96, Some(87))
        }),
        ("a load read failed", each, |span| span.failed_loads = 1),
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
    assert_eq!(judged(kind, &passing()), Ok(()));
    assert_eq!(judged(kind, &passing()[1..]), Err("3 attaches".to_owned()));
    for (why, refused_at, fault) in faults {
        for (at, name) in SPANS.into_iter().enumerate() {
            let mut spans = passing();
            fault(&mut spans[at]);
            let verdict = judged(kind, &spans);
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
        (nvme, commit, None, Some("95"), None),
        (ebs, commit, None, None, Some((32_768, None))),
        (ebs, commit, None, Some("95"), None),
        (hdd, commit, None, Some("90"), Some((32_768, Some(90.0)))),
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
            assert_eq!(dry_checked(&shape, Arena::Cell), Ok(()), "{case:?}");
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
    let spans = [1, 2, 3, 4].map(|at| Span {
        commands: at,
        returned: 100 + at,
        longest: Duration::from_nanos(10 + at),
        length: Duration::from_nanos(20 + at),
        throttled: 30 + at,
        queue: 40 + at as u32,
        least_load: Some(50 + at as usize),
        loads: 60 + at,
        failed_loads: 70 + at,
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
        "share_bytes": 67_108_864,
        "share_interval_us": 1_000_000,
        "bound_ns": 30_000_000_000_u64,
        "margin": 4,
        "spans": stated,
        "refused": null,
    });
    assert_eq!(recorded(&spans, Ok(())), whole);
    let part = recorded(&spans[..2], Err("why".to_owned()));
    assert_eq!(
        part["spans"],
        serde_json::json!([span(1, None), span(2, None)])
    );
    assert_eq!(part["refused"], "why");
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
    assert_eq!(stated, "bytes:64<<20,interval:1_000_000,owners:1,");
    assert_eq!(
        (SHARE.bytes, SHARE.interval, SHARE.owners),
        (64 << 20, 1_000_000, 1)
    );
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
