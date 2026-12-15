use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant as Reading};

use super::super::cell::channel::{Call, Replied};
use super::super::cell::commands::{self, last_open};
use super::super::cell::device::{limits, requested};
use super::super::cell::exercise::{Exercise, record_name, start_record};
use super::super::cell::ledger::Book;
use super::super::cell::measure::clock_us;
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::{CellRig, Opened};
use super::super::cell::pattern::Pattern as Acts;
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::commands::counted;
use super::commands_tests::{Raised, SPAN, unhooked};
use super::crash::filled;
use super::crash_tests::{Cycle, WORKLOAD, fill};
use super::instants::{self, Armed, Given, Instant, Record, Turn, Watch, refilled, watching};
use super::late::{Counts, Keeping, Kept, Late, Micros, Rig, TIMEOUT, Timed, timeout};
use super::ops::{Acts as Counted, BACKSTOP_US, PLANT};
use super::owner::{BOUNDS, Inside, SERVICING, Tenured};
use super::owner_tests::{Doubled, PATTERN, Run, copied, device, rig, shape, tenured_by};
use super::sizing;
use crate::bind::authority_tests::owner_setup;
use crate::storage::device::sim::{SimControl, Stage};
use crate::storage::gate_fixture::{self, Reserving};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    CommandTable, CommandToken, Completion, CompletionSink, DeviceRange, Disk, EngineBudget,
    IO_UNIT, PoolKind, SpdkAttachError, VolumeReport,
};

/// The I/O timeout the late-completion exercise states, in microseconds, and the latency of its delay.
const TIMEOUT_US: u64 = 200_000;
const LATENCY: Duration = Duration::from_millis(300);

/// The delay of a simulated volume. While `on` is raised, each command the device accepts stays out of the
/// device's ticks until `latency_us` microseconds have passed behind the owner's turn that first sees it, so its
/// terminal comes that much later. The delay reaches reads and writes; the reservation double answers its own
/// commands.
#[derive(Clone)]
struct Delay {
    on: Arc<AtomicBool>,
    latency_us: u64,
}

impl Delay {
    fn of(latency: Duration) -> Self {
        Self {
            on: Arc::new(AtomicBool::new(false)),
            latency_us: latency.as_micros() as u64,
        }
    }

    fn raise(&self, on: bool) {
        self.on.store(on, Ordering::Release);
    }
}

/// `hooked` puts `delay` and a kill on the drivers `rig` hands out. Each service of the owner moves the device's
/// clock to the wall time behind the hook's start and delays each command that is ready and carries no delay.
/// Once `kill` is raised no device command executes from the owner's next service on, and `stop` is raised.
fn hooked(rig: &mut Sim<'_>, delay: &Delay, kill: Arc<AtomicBool>, stop: Arc<AtomicBool>) {
    let attached = Rc::new(RefCell::new(None::<SimControl>));
    let watched = Rc::clone(&attached);
    rig.watch = Some(Box::new(move |control| {
        *watched.borrow_mut() = control.cloned();
    }));
    let begun = Reading::now();
    let (on, latency_us) = (Arc::clone(&delay.on), delay.latency_us);
    let servicing = move || {
        let attached = attached.borrow();
        let Some(control) = attached.as_ref() else {
            return;
        };
        if kill.load(Ordering::Acquire) {
            for token in control.ready(Stage::Execute) {
                control.hold(token);
            }
            stop.store(true, Ordering::Release);
            return;
        }
        let now = (begun.elapsed().as_micros() as u64).max(control.now());
        control.advance_to(now);
        if on.load(Ordering::Acquire) {
            for token in control.ready(Stage::Execute) {
                // A command that already carries its delay refuses a second one and keeps the first.
                let _ = control.try_delay(token, now + latency_us);
            }
        }
    };
    SERVICING.with(|hook| *hook.borrow_mut() = Some(Box::new(servicing)));
}

/// What one tenure of these cases starts with: its ordinal, what its start was given, the boot of its start
/// record where that is another than the cycle's first, and the counts its owner keeps.
struct Started<'s> {
    ordinal: u64,
    given: &'s Given,
    boot: Option<&'s str>,
    counts: Option<Rc<Counts>>,
}

/// `tenure` runs the tenure of `start` on the calling thread, under the watch of its instant and over `delay`,
/// while `commands` runs on a thread of its own once the open record stands. A raised `kill` ends the tenure as
/// a kill does; the end of `commands` asks for its stop.
fn tenure<'a, W, T>(
    cycle: &Cycle,
    (rig, inside): (&mut Sim<'a>, &mut W),
    start: Started<'_>,
    delay: &Delay,
    commands: impl FnOnce(&AtomicBool) -> T + Send,
) -> (Tenured, T)
where
    W: Inside<'a, Sim<'a>>,
    T: Send,
{
    let (ordinal, given, keys) = (start.ordinal, start.given, cycle.exercise.keys);
    cycle.started(ordinal, given);
    if let Some(boot) = start.boot {
        let record = start_record(cycle.base(), ordinal, boot, (1_000_000, None, None), true);
        state::publish(
            cycle.dir(),
            &record_name("start", ordinal),
            record.as_bytes(),
        )
        .unwrap();
    }
    let (kill, stop) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    hooked(rig, delay, Arc::clone(&kill), Arc::clone(&stop));
    let park = Box::new(|| panic!("late holds the owner at no instant"));
    let watch = Watch::of(
        cycle.dir(),
        cycle.base(),
        (ordinal, keys),
        given.instant,
        park,
    );
    let watch = match start.counts {
        Some(counts) => watch.unwrap().keeping(Keeping::of(counts)),
        None => watch.unwrap(),
    };
    let watching = watching(watch);
    let refills = given.refills(&cycle.acts).unwrap();
    let requested = AtomicBool::new(false);
    let open = cycle.dir().join(record_name("open", ordinal));
    let (tenured, done) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            let begun = Reading::now();
            while !open.exists() && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            commands(&kill)
        });
        let run = Run {
            pattern: counted(&cycle.acts).refilling(refills).unwrap(),
            keys,
            stop: Some(&stop),
            requested: Some(&requested),
            stops_at_open: false,
            patience_us: if ordinal == 1 { 200_000 } else { 10_000_000 },
            ..Run::of(ordinal)
        };
        let tenured = tenured_by(rig, inside, &cycle.setup, run);
        (tenured, client.join().unwrap())
    });
    drop(watching);
    unhooked();
    (tenured, done)
}

/// The adapter of a simulated tenure that keeps the counts into `counts`: the reservation double inside a
/// [`Timed`] on the boot clock. The simulated driver reports no timeout of its own, so its reader reads 0.
fn keeping(counts: &Rc<Counts>) -> Kept<Doubled, Reserving> {
    let clock = super::late::boot_micros();
    Kept::over(Doubled::new(), clock, |_| 0, Rc::clone(counts))
}

/// What a start of these cases is given: `late`, and the timeout its owner counts against.
fn late(timeout_us: u64) -> Given {
    Given {
        instant: Some(Instant::Late),
        timeout_us: Some(timeout_us),
        ..Given::default()
    }
}

#[test]
fn the_late_rig_changes_the_i_o_timeout_alone_at_a_depth_above_ten_and_at_ten_or_below() {
    let setup = owner_setup();
    let lock = copied(&setup);
    let arena = shape().arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = gate_fixture::own();
    for depth in [8u16, 10, 11, 64] {
        let standing = requested(depth);
        assert_eq!(
            (
                standing.queue_depth,
                standing.timeout_io_us,
                standing.timeout_admin_us
            ),
            (u32::from(depth).max(10), 30_000_000, 30_000_000),
            "premise: the cell's rig takes two timeouts of 30 s and the larger of 10 and its depth"
        );
        let mut spdk = device(&lock, &env, &arena, own);
        spdk.depth = depth;
        let mut rig = Rig::over(spdk, TIMEOUT_US);
        let timed = crate::storage::SpdkConfig {
            timeout_io_us: TIMEOUT_US,
            ..standing
        };
        assert_eq!(rig.config(), timed, "depth {depth}");
        assert_eq!(
            (rig.config().queue_depth, rig.config().timeout_admin_us),
            (standing.queue_depth, standing.timeout_admin_us),
            "depth {depth}: the queue depth and the admin timeout are the standing rig's"
        );
        let (registers, handed) = (Cell::new(0), Cell::new(None));
        let refused = rig.started(
            |env, arena, _| {
                registers.set(registers.get() + 1);
                Ok(crate::native::registration_tests::registered(env, arena))
            },
            |_, _, _, config, pair, reserved| {
                handed.set(Some((config, pair, reserved)));
                Err(SpdkAttachError::Config)
            },
        );
        assert_eq!(
            (registers.get(), handed.get()),
            (1, Some((timed, own, limits().unwrap()))),
            "depth {depth}: the bind step takes the timed configuration, the rig's pair and the device limits"
        );
        assert_eq!(
            refused.err().map(|refused| refused.code).as_deref(),
            Some("Config")
        );
        let left = &rig.spdk;
        assert!(left.registration.is_none() && left.started.is_empty() && !left.unstopped);
        let mut spdk = device(&lock, &env, &arena, own);
        spdk.depth = depth;
        assert_eq!(
            Rig::over(spdk, standing.timeout_io_us).config(),
            standing,
            "depth {depth}: with the standing timeout the rig asks for the standing configuration"
        );
    }
    let released = arena.release().map_err(|blocked| blocked.registrations);
    assert!(released.is_ok(), "{released:?}");
}

#[test]
fn the_late_rig_s_start_is_the_standing_start_call_for_call_and_an_untimed_owner_runs_the_standing_rig()
 {
    fn body(source: &str, named: &str) -> String {
        let text = &source[source.find(named).unwrap()..];
        let opened = ") -> Result<Capped<SpdkDisk<'l>>, Refused> {";
        let text = &text[text.find(opened).unwrap() + opened.len() - 1..];
        // A call that the formatter keeps on one line holds no comma behind its last word.
        let tokens = crate::oracle::guard_tests::tokens(&text[..text.find("\n    }\n").unwrap()]);
        tokens.concat().replace(",)", ")")
    }
    let standing = body(
        include_str!("../cell/device.rs"),
        "\n    pub(super) fn start_by(",
    );
    let late = body(include_str!("late/rig.rs"), "\n    pub(crate) fn started(");
    // The standing start as the late rig spells it: the cell's rig is `rig`, the configuration is the late
    // rig's own, the medium is the canary's, and a driver that cannot be handed out goes to `halted`.
    let spelled = standing
        .replace("self.", "rig.")
        .replace("requested(rig.depth)", "config")
        .replace("ifmedium==Medium::Gate{returnOk(());}", "")
        .replace("let_=rig.halt(disk);", "self.halted(disk);");
    for call in [
        "register(rig.env,rig.arena,policy)",
        "bind(&rig.host,rig.lock,&mutregistration,config,pair,limits)",
        "registration.unregister(&watchdog)",
        "registration.map()",
        "registration.verify()",
        "disk.enable_reservations(&registration)",
        "rig.arena.acquire(PoolKind::ReadResponse)",
        "disk.canary(&registration,canary,Duration::from_secs(5))",
        "Capped::new(disk,rig.bytes)",
        "self.halted(disk);",
    ] {
        assert_eq!(spelled.matches(call).count(), 1, "{call}: {spelled}");
    }
    let own = "{let(config,pair)=(self.config(),self.spdk.pair);letrig=&mutself.spdk;";
    assert_eq!(
        late,
        format!("{own}{}", &spelled[1..]),
        "the late rig's start differs from the standing one in its configuration and its stop alone"
    );
    let driven = include_str!("late/rig.rs");
    assert_eq!(
        driven
            .matches("self.started(ArenaRegistration::register, attach)")
            .count(),
        1,
        "the rig's driver takes the standing registration and bind"
    );
    let cell = include_str!("../cell/device.rs");
    for standing in [
        "self.start_by((pair, Medium::Canary), ArenaRegistration::register, attach)",
        "        self.start(self.pair)\n",
    ] {
        assert_eq!(
            cell.matches(standing).count(),
            1,
            "the cell's rig starts the gated tenure's driver with the canary's medium: {standing}"
        );
    }
    // The token comparison reads each string as an empty one, so the two bodies' words are held equal apart:
    // the steps' names and the refusals' codes, in their order.
    let words = |source: &str, named: &str| {
        let text = &source[source.find(named).unwrap()..];
        let text = &text[..text.find("\n    }\n").unwrap()];
        let quoted = text.split('"').skip(1).step_by(2);
        quoted.map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(
        words(driven, "\n    pub(crate) fn started("),
        words(cell, "\n    pub(super) fn start_by("),
        "the late rig's start names each step and each refusal as the standing one does"
    );
    let command = crate::oracle::guard_tests::tokens(include_str!("commands.rs")).concat();
    for wired in [
        "letSome(timeout)=timeoutelse{\
         return(super::owner::tenure(&mutrig,&mutdirect,gated),rig);};",
        "fntenured<'a,'l>(mutrig:Spdk<'a,'l>,mutdirect:Direct,",
        "letrig=Spdk{",
        "letmutrig=late::Rig::over(rig,timeout.micros());",
        "Timeout::Plain(_)=>super::owner::tenure(&mutrig,&mutdirect,gated),",
        "Timeout::Counted(counts)=>{letmutkept=late::kept(direct,counts);\
         super::owner::tenure(&mutrig,&mutkept,gated)}",
        "lettimeout=(crash.timeout_us).map(|micros|matchcrash.instant{\
         Some(Instant::Late)=>Timeout::Counted(Rc::new(Counts::against(micros))),\
         _=>Timeout::Plain(micros),});",
        "(Ok(watch),Some(Timeout::Counted(counts)))=>{\
         watch.keeping(Keeping::of(Rc::clone(counts)))}",
    ] {
        assert_eq!(command.matches(wired).count(), 1, "{wired}");
    }
    // The stop of a driver that cannot be handed out needs a device, so its two arms are held by their text,
    // and so is the watchdog of the refused bind, which states the cell's own by value.
    for stopped in [
        "Ok(capped) => drop(self.spdk.stop_driver(capped)),",
        "self.spdk.unstopped = true;",
        "const TEARDOWN: Duration = Duration::from_secs(30);",
    ] {
        assert_eq!(driven.matches(stopped).count(), 1, "{stopped}");
    }
    let cells = "const TEARDOWN: Duration = Duration::from_secs(30);";
    assert_eq!(cell.matches(cells).count(), 1, "{cells}");
    // The device rig's adapter runs on a device alone: its reader of the driver's count and its clock are
    // held by its text, and so is the hand-off of the timeout to the tenure. The clock it names reads the boot
    // clock in microseconds.
    let adapter = "Kept::over(direct, boot_micros(), |disk| disk.timeouts().0, counts)";
    assert_eq!(driven.matches(adapter).count(), 1, "{adapter}");
    assert_eq!(command.matches("(records,timeout),").count(), 1);
    let (before, read, behind) = (
        super::owner::boot_ticks().unwrap() / 1_000,
        super::late::boot_micros()().unwrap(),
        super::owner::boot_ticks().unwrap() / 1_000,
    );
    assert!(
        before <= read && read <= behind,
        "the adapter's clock reads {read} between {before} and {behind} microseconds of the boot clock"
    );
}

#[test]
fn the_late_rig_answers_through_the_cell_s_rig_and_refuses_an_attach_of_the_cell_s_own_owner() {
    use super::owner::Direct;
    let setup = owner_setup();
    let lock = copied(&setup);
    let arena = shape().arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = gate_fixture::own();
    let mut rig = Rig::over(device(&lock, &env, &arena, own), TIMEOUT_US);
    assert_eq!(
        (rig.cap(), rig.scope(), rig.planner().table_depth),
        (rig.spdk.bytes, ("device", 1), rig.spdk.depth)
    );
    let direct = Direct::new(super::owner::limits().unwrap());
    let local = crate::bind::FreshRecords {
        lock: &lock.0,
        ..crate::bind::authority_tests::owner_records(&setup)
    };
    assert_eq!(Inside::<Rig<'_, '_>>::issued(&direct, &rig, own), own);
    assert_eq!(Inside::<Rig<'_, '_>>::binds(&direct, &rig, &local), Ok(()));
    assert_eq!(
        Inside::<Rig<'_, '_>>::limits(&direct),
        super::owner::limits().unwrap()
    );
    assert!(!Inside::<Rig<'_, '_>>::unproven(&direct, &rig));
    let sized = sizing::sized(&shape(), PATTERN, &BOUNDS).unwrap();
    let storage = sizing::storage(&shape(), PATTERN, &sized.layout).unwrap();
    let authority = crate::storage::ServingAuthority::fixture();
    let refused = rig.try_attach(&storage, authority).map(drop);
    assert_eq!(
        refused.map_err(|refused| refused.code),
        Err("late-rig".to_owned())
    );
    assert!(rig.spdk.registration.is_none() && rig.spdk.started.is_empty());
    rig.spdk.unstopped = true;
    assert!(Inside::<Rig<'_, '_>>::unproven(&direct, &rig));
}

/// A driver that accepts or refuses each submit as the case says, posts an accepted command's completion at
/// once and hands the posted completions out in their order; where the case says so, a pick unwinds behind the
/// completions it pushed. It counts how often its count was read. The case holds the script beside the wrapper
/// that holds the driver.
#[derive(Default)]
struct Script {
    refusing: bool,
    unwinding: bool,
    posted: VecDeque<Completion>,
    read: u64,
}

struct Scripted(Rc<RefCell<Script>>);

impl Scripted {
    fn submitted(&mut self, token: CommandToken) -> Result<(), crate::storage::SubmitRefusal> {
        let mut script = self.0.borrow_mut();
        if script.refusing {
            return Err(crate::storage::SubmitRefusal {
                reason: crate::storage::RefusalReason::DeviceGone,
                code: None,
            });
        }
        script.posted.push_back(Completion {
            token,
            status: crate::storage::DeviceStatus::Nvme(0),
        });
        Ok(())
    }
}

// SAFETY: `Scripted` keeps a command's token alone and reads and writes no memory of a command. `Bench::post`
// has it report a token of no command on purpose, and no command table runs over this driver; no case stops it.
unsafe impl Disk for Scripted {
    fn geometry(&self) -> crate::storage::DeviceGeometry {
        unreachable!("no case reads the scripted driver's geometry")
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        _: DeviceRange,
        _: crate::storage::DmaRange,
    ) -> Result<(), crate::storage::SubmitRefusal> {
        self.submitted(token)
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        _: DeviceRange,
        _: crate::storage::DmaRange,
    ) -> Result<(), crate::storage::SubmitRefusal> {
        self.submitted(token)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        _: crate::storage::ReservationCommand,
        _: crate::storage::DmaRange,
    ) -> Result<(), crate::storage::SubmitRefusal> {
        self.submitted(token)
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        let mut script = self.0.borrow_mut();
        while let Some(next) = script.posted.front().copied() {
            if sink.push(next).is_err() {
                break;
            }
            script.posted.pop_front();
        }
        if script.unwinding {
            drop(script);
            std::panic::panic_any("the scripted pick unwinds behind its pushes");
        }
    }

    fn quiesce(&mut self) -> crate::storage::QuiesceStatus {
        unreachable!("no case stops the scripted driver")
    }
}

/// A [`Timed`] over a scripted driver, with the clock the case moves and the counts the wrapper raises. The
/// wrapper's reader of the driver's count returns how often it was read.
struct Bench {
    timed: Timed<Scripted>,
    script: Rc<RefCell<Script>>,
    now: Rc<Cell<Option<u64>>>,
    /// Has the clock unwind at each reading while it is set.
    broken: Rc<Cell<bool>>,
    counts: Rc<Counts>,
}

impl Bench {
    fn new() -> Self {
        let (now, counts) = (
            Rc::new(Cell::new(Some(1_000))),
            Rc::new(Counts::against(TIMEOUT_US)),
        );
        let broken = Rc::new(Cell::new(false));
        let (read, breaks) = (Rc::clone(&now), Rc::clone(&broken));
        let clock: Micros = Rc::new(move || {
            assert!(!breaks.get(), "the clock of this case unwinds");
            read.get()
        });
        let reports = |disk: &mut Scripted| {
            let mut script = disk.0.borrow_mut();
            script.read += 1;
            script.read
        };
        let script = Rc::new(RefCell::new(Script::default()));
        let driver = Scripted(Rc::clone(&script));
        let timed = Timed::over(driver, clock, reports, Rc::clone(&counts));
        Self {
            timed,
            script,
            now,
            broken,
            counts,
        }
    }

    fn stated(&self) -> Late {
        Keeping::of(Rc::clone(&self.counts)).stated()
    }

    /// The late writes, reads and commands of other kinds.
    fn late(&self) -> (u64, u64, u64) {
        let stated = self.stated();
        (stated.writes, stated.reads, stated.others)
    }

    fn submit(&mut self, kind: Op, raw: u64) -> bool {
        let token = CommandToken::from_raw(raw);
        let device = DeviceRange::new(0, IO_UNIT as u32).unwrap();
        let memory =
            crate::storage::DmaRange::new(std::ptr::NonNull::dangling(), 0, IO_UNIT as u32);
        let report = crate::storage::ReservationCommand::Report { not_before: 0 };
        // SAFETY: `Timed` passes the token and the ranges on unchanged, and the scripted driver keeps the token
        // alone: no layer reads or writes the memory the dangling range names.
        let submitted = unsafe {
            match kind {
                Op::Get => self.timed.submit_read(token, device, memory),
                Op::Fill => self.timed.submit_write(token, device, memory),
                Op::Invalidate => self.timed.submit_reservation(token, report, memory),
            }
        };
        submitted.is_ok()
    }

    /// One pick into a sink of `room` completions: the tokens the sink took, in its order.
    fn pick(&mut self, room: usize) -> Vec<u64> {
        let mut out = Vec::with_capacity(room);
        self.timed
            .pick_completions(&mut CompletionSink::new(&mut out, room));
        out.iter()
            .map(|completion| completion.token.raw())
            .collect()
    }

    fn later(&self, us: u64) {
        self.now.set(self.now.get().map(|now| now + us));
    }

    /// Whether the scripted driver refuses the submits from here on.
    fn refusing(&self, refusing: bool) {
        self.script.borrow_mut().refusing = refusing;
    }

    /// Posts a completion of `raw` that answers no command the wrapper saw accepted.
    fn post(&self, raw: u64) {
        self.script.borrow_mut().posted.push_back(Completion {
            token: CommandToken::from_raw(raw),
            status: crate::storage::DeviceStatus::Nvme(0),
        });
    }
}

#[test]
fn the_wrapper_counts_each_kind_at_a_terminal_later_than_the_timeout_and_none_at_or_inside_it() {
    let mut bench = Bench::new();
    let kinds = [Op::Fill, Op::Get, Op::Invalidate];
    let ended_behind = |bench: &mut Bench, elapsed_us: u64| {
        for (raw, kind) in (1..).zip(kinds) {
            assert!(bench.submit(kind, raw));
        }
        bench.later(elapsed_us);
        assert_eq!(bench.pick(8), [1, 2, 3]);
        bench.late()
    };
    assert_eq!(ended_behind(&mut bench, 0), (0, 0, 0));
    assert_eq!(
        ended_behind(&mut bench, TIMEOUT_US - 1),
        (0, 0, 0),
        "inside it"
    );
    assert_eq!(
        ended_behind(&mut bench, TIMEOUT_US),
        (0, 0, 0),
        "at the timeout to the microsecond"
    );
    assert_eq!(
        ended_behind(&mut bench, TIMEOUT_US + 1),
        (1, 1, 1),
        "one microsecond later than the timeout"
    );
    assert_eq!(ended_behind(&mut bench, 30 * TIMEOUT_US), (2, 2, 2));
    assert!(bench.submit(Op::Fill, 9));
    bench.later(TIMEOUT_US + 1);
    assert_eq!(
        bench.late(),
        (2, 2, 2),
        "a command past its timeout counts at no turn ahead of its terminal"
    );
    assert_eq!((bench.pick(1), bench.late()), (vec![9], (3, 2, 2)));
    assert_eq!(bench.stated().timeout_us, TIMEOUT_US);
    assert!(bench.submit(Op::Fill, 10));
    bench.later(TIMEOUT_US);
    assert!(bench.submit(Op::Fill, 11));
    bench.later(1);
    bench.script.borrow_mut().posted.swap(0, 1);
    assert_eq!(
        (bench.pick(1), bench.late()),
        (vec![11], (3, 2, 2)),
        "of two writes outstanding together the later one, which ends first, is not late"
    );
    assert_eq!(
        (bench.pick(1), bench.late()),
        (vec![10], (4, 2, 2)),
        "the earlier one is late: each is timed from its own submit, in whatever order they end"
    );
}

#[test]
fn the_wrapper_hands_the_sink_what_a_pick_that_unwinds_pushed_and_counts_it_once() {
    let mut bench = Bench::new();
    for raw in 1..=2 {
        assert!(bench.submit(Op::Fill, raw));
    }
    bench.later(TIMEOUT_US + 1);
    bench.script.borrow_mut().unwinding = true;
    let mut out = Vec::with_capacity(4);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bench
            .timed
            .pick_completions(&mut CompletionSink::new(&mut out, 4));
    }));
    assert!(
        unwound.is_err(),
        "the driver's unwind goes on past the wrapper"
    );
    let taken: Vec<u64> = out.iter().map(|done| done.token.raw()).collect();
    assert_eq!(
        (taken, bench.late()),
        (vec![1, 2], (2, 0, 0)),
        "the sink holds each completion the driver pushed ahead of its unwind, and each is counted"
    );
    bench.script.borrow_mut().unwinding = false;
    assert_eq!(
        (bench.pick(4), bench.late()),
        (vec![], (2, 0, 0)),
        "no completion is handed out twice"
    );
}

#[test]
fn the_wrapper_hands_the_sink_each_completion_ahead_of_a_reading_of_the_clock_that_unwinds() {
    let mut bench = Bench::new();
    for raw in 1..=2 {
        assert!(bench.submit(Op::Fill, raw));
    }
    bench.later(TIMEOUT_US + 1);
    bench.broken.set(true);
    let mut out = Vec::with_capacity(4);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bench
            .timed
            .pick_completions(&mut CompletionSink::new(&mut out, 4));
    }));
    assert!(
        unwound.is_err(),
        "the clock's unwind goes on past the wrapper"
    );
    let taken: Vec<u64> = out.iter().map(|done| done.token.raw()).collect();
    assert_eq!(
        taken,
        vec![1, 2],
        "the sink holds each completion ahead of the pick's reading of the clock"
    );
    bench.broken.set(false);
    assert_eq!(
        bench.pick(4),
        Vec::<u64>::new(),
        "no completion is handed out twice behind the clock's unwind"
    );
}

#[test]
fn the_wrapper_hands_the_sink_each_completion_in_order_and_counts_what_it_handed_out_alone() {
    let mut bench = Bench::new();
    for raw in 1..=3 {
        assert!(bench.submit(Op::Fill, raw));
    }
    bench.later(TIMEOUT_US + 1);
    assert_eq!(bench.pick(0), [0u64; 0], "a sink with no room takes none");
    assert_eq!(
        (bench.pick(2), bench.late()),
        (vec![1, 2], (2, 0, 0)),
        "the sink's room bounds the pick, and the third command is not at its terminal"
    );
    assert_eq!((bench.pick(4), bench.late()), (vec![3], (3, 0, 0)));
    assert_eq!(
        bench.stated().reports,
        3,
        "the driver's own count is read behind each pick"
    );

    bench.refusing(true);
    assert!(
        !bench.submit(Op::Fill, 4),
        "the driver's refusal passes through"
    );
    bench.refusing(false);
    bench.post(4);
    bench.post(5);
    bench.later(TIMEOUT_US + 1);
    assert_eq!(
        (bench.pick(4), bench.late()),
        (vec![4, 5], (3, 0, 0)),
        "a completion of no accepted command passes through and counts in none"
    );

    assert!(bench.submit(Op::Get, 6));
    bench.later(TIMEOUT_US + 1);
    assert_eq!(bench.pick(1), [6]);
    assert!(bench.submit(Op::Get, 6), "the token names a new command");
    bench.later(TIMEOUT_US);
    assert_eq!(
        (bench.pick(1), bench.late()),
        (vec![6], (3, 1, 0)),
        "a token taken again is timed from its own submit"
    );

    let readable = bench.now.replace(None);
    assert!(
        bench.submit(Op::Fill, 7),
        "submitted under an unreadable clock"
    );
    bench.now.set(readable);
    assert!(bench.submit(Op::Fill, 8));
    bench.later(TIMEOUT_US + 1);
    assert_eq!(bench.pick(1), [7]);
    let readable = bench.now.replace(None);
    assert_eq!(bench.pick(1), [8], "picked under an unreadable clock");
    bench.now.set(readable);
    assert_eq!(
        bench.late(),
        (3, 1, 0),
        "a command whose submit or terminal finds the clock unreadable counts in none"
    );
}

#[test]
fn on_the_simulated_rig_a_write_and_a_read_later_than_the_timeout_raise_their_counts_by_one_each() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let driver = rig.driver().unwrap();
    let control = rig.control().expect("the rig's driver").clone();
    let (now, counts) = (
        Rc::new(Cell::new(1_000)),
        Rc::new(Counts::against(TIMEOUT_US)),
    );
    let read = Rc::clone(&now);
    let clock: Micros = Rc::new(move || Some(read.get()));
    let timed = Timed::over(driver, clock, |_| 0, Rc::clone(&counts));
    let pools = gate_fixture::arena();
    let budget = &mut EngineBudget::new(usize::MAX);
    let mut table = CommandTable::new(timed, &pools, 4, budget)
        .map_err(|(error, _)| error)
        .unwrap();
    let unit = IO_UNIT as u32;
    let mut ended_behind = |elapsed_us: u64| {
        let write = pools.acquire(PoolKind::ReceiveWrite).unwrap();
        let wrote = table.submit_write(write, DeviceRange::new(0, unit).unwrap());
        let read = pools.acquire(PoolKind::ReadResponse).unwrap();
        let read = table.submit_read(read, DeviceRange::new(u64::from(unit), unit).unwrap());
        assert!(wrote.is_ok() && read.is_ok(), "both commands are accepted");
        now.set(now.get() + elapsed_us);
        let mut out = Vec::with_capacity(4);
        for _ in 0..1024 {
            control.tick(64);
            table.poll(&mut out);
            if out.len() == 2 {
                break;
            }
        }
        assert_eq!(out.len(), 2, "the write's terminal and the read's");
        let stated = Keeping::of(Rc::clone(&counts)).stated();
        (stated.writes, stated.reads)
    };
    assert_eq!(ended_behind(TIMEOUT_US - 1), (0, 0), "inside the timeout");
    assert_eq!(
        ended_behind(TIMEOUT_US),
        (0, 0),
        "at the timeout to the microsecond"
    );
    assert_eq!(
        ended_behind(TIMEOUT_US + 1),
        (1, 1),
        "later than the timeout by one microsecond"
    );
    let timed = table.release_idle().map_err(|_| "an idle table").unwrap();
    assert_eq!(rig.stop_driver(timed.into_inner()), Ok(()));
}

fn var_of<'v>(vars: &'v [(&'v str, &'v str)]) -> impl Fn(&str) -> Option<std::ffi::OsString> + 'v {
    move |name| {
        let held = vars.iter().find(|(held, _)| *held == name);
        held.map(|(_, value)| std::ffi::OsString::from(value))
    }
}

#[test]
fn the_timeout_follows_the_fault_cases_variable_and_a_value_below_their_floor_is_refused() {
    assert_eq!(TIMEOUT, "KESTRIKE_FIS_TIMEOUT_US");
    let floor = super::super::MIN_FIS_TIMEOUT_US;
    assert_eq!(
        floor, TIMEOUT_US,
        "the exercise's timeout is the floor itself"
    );
    let read = |value: &str| timeout(&var_of(&[(TIMEOUT, value)]));
    assert_eq!(timeout(&var_of(&[])), Ok(None));
    assert_eq!(read(""), Ok(None), "an empty variable is no timeout");
    assert_eq!(read("200000"), Ok(Some(floor)));
    assert_eq!(read("30000000"), Ok(Some(30_000_000)));
    for refused in [
        "199999",
        "0",
        "200000us",
        " 200000",
        "-200000",
        "2e5",
        "+200000",
        "18446744073709551616",
    ] {
        let why = read(refused).unwrap_err();
        assert!(
            why.starts_with("KESTRIKE_FIS_TIMEOUT_US: "),
            "{refused}: {why}"
        );
    }
    let instant = "KESTRIKE_CELL_INSTANT";
    let given = Given::read(&var_of(&[(instant, "late"), (TIMEOUT, "200000")])).unwrap();
    assert_eq!(given, late(TIMEOUT_US));
    assert_eq!(given.launched(), Ok(given));
    let passed = [
        (instant.to_owned(), "late".to_owned()),
        (TIMEOUT.to_owned(), "200000".to_owned()),
    ];
    assert_eq!(
        given.passed(),
        passed,
        "the unit holds the word and the timeout"
    );
    assert!(passed.iter().all(|(name, _)| Given::names().contains(name)));
    let below = Given::read(&var_of(&[(instant, "late"), (TIMEOUT, "199999")]));
    assert!(below.is_err_and(|why| why.starts_with(TIMEOUT)));
    let untimed = Given::read(&var_of(&[(instant, "late")])).unwrap();
    assert_eq!(
        (untimed.instant, untimed.timeout_us),
        (Some(Instant::Late), None)
    );
    let refused = untimed.launched().unwrap_err();
    assert!(
        refused.starts_with(TIMEOUT),
        "late counts against a timeout: {refused}"
    );
    let timed = Given::read(&var_of(&[(TIMEOUT, "250000")])).unwrap();
    assert_eq!((timed.instant, timed.launched()), (None, Ok(timed)));
    assert_eq!(timed.passed(), [(TIMEOUT.to_owned(), "250000".to_owned())]);
    assert!(Given::default().passed().is_empty());
}

#[test]
fn late_is_an_instant_that_holds_nothing_and_sizes_one_round_of_reuse_behind_the_pattern() {
    assert_eq!(Instant::parse("late"), Some(Instant::Late));
    assert_eq!(
        (Instant::Late.word(), Instant::Late.held()),
        ("late", false)
    );
    let cycle = Cycle::new();
    let (given, acts) = (late(TIMEOUT_US), &cycle.acts);
    let round = refilled(acts);
    assert!(round > 0, "premise: the pattern leaves a filled key");
    assert_eq!(given.refills(acts), Some(round));
    let digest = super::super::cell::tools::sha256_of(WORKLOAD);
    let carried = |given: &Given| super::commands::carried(&cycle.exercise, &digest, given);
    let (plain, sized) = (
        carried(&Given::default()).unwrap(),
        carried(&given).unwrap(),
    );
    assert_eq!(
        (sized.fills, sized.invalidations),
        (plain.fills + round, plain.invalidations),
        "the tenure holds the pattern's acts and one refill of each key whose last row is a fill"
    );
    let past = (9..=128).find_map(|keys| {
        let exercise = Exercise {
            keys,
            ..cycle.exercise.clone()
        };
        let carried = |given: &Given| super::commands::carried(&exercise, &digest, given);
        let fits = carried(&Given::default()).is_ok();
        fits.then(|| carried(&given).err()).flatten()
    });
    let past = past.expect("a key count whose pattern the pool holds and whose round passes it");
    assert!(
        past.starts_with("the sizing: ") && past.contains("pass the slot pool's"),
        "the told sum with the round passes the pool's bound: {past}"
    );
    let source = include_str!("commands.rs");
    let start = &source[source.find("\npub(crate) fn start_under<").unwrap()..];
    let start = &start[..start.find("\n}\n").unwrap()];
    let sized_first = "if let Err(why) = carried(exercise, workload_sha256, &crash) {\n                \
                       return usage(&why);\n            }\n            \
                       let exit = launch(";
    assert_eq!(
        start.matches(sized_first).count(),
        1,
        "a sum the sizing refuses exits 2 ahead of the launch"
    );
    cycle.started(1, &given);
    let armed = Armed::read(cycle.dir(), cycle.base(), 1).unwrap().unwrap();
    assert_eq!(
        (armed.instant, armed.rounds, armed.pace_ms),
        (Instant::Late, None, None),
        "the armed record states the word"
    );
    assert!(armed.holds(&given) && armed.holds(&late(2 * TIMEOUT_US)));
    assert!(!armed.holds(&Given::default()));
}

const SESSION: u64 = (1 << 32) | 2;

/// `quiesced` asks the owner of start 1 until its record names no command outstanding, and returns that record.
fn quiesced(dir: &Path, base: &super::super::cell::inputs::Base) -> Record {
    let begun = Reading::now();
    loop {
        let limit_us = clock_us().unwrap() + 20_000_000;
        let record = super::crash::answer((dir, base, 1), (&mut clock_us, limit_us)).unwrap();
        if record.outstanding.total() == 0 {
            return record;
        }
        assert!(
            begun.elapsed() < SPAN,
            "the owner's commands end: {record:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The filled key of the pattern's largest class with the version of its last row, from the cycle's ledger.
fn largest_filled(exercise: &Exercise, acts: &Acts) -> (u64, u64) {
    let held = Book::open(&exercise.base.state, &exercise.header()).unwrap();
    let keys = filled(&held.expect("the cycle's ledger").0);
    let bytes = |key: u64| acts.classes()[acts.class(key)].body;
    keys.into_iter().max_by_key(|(key, _)| bytes(*key)).unwrap()
}

#[test]
fn under_a_terminal_delayed_by_300_ms_a_get_and_a_fill_are_answered_inside_the_wire_s_bounds() {
    // The wire's own wait of 5 s holds both acts; a wait of 1 s ends each as the wire ends an act past its wait.
    for wait_us in [None, Some(1_000_000)] {
        let given = late(TIMEOUT_US);
        let cycle = Cycle::new();
        let (exercise, acts) = (&cycle.exercise, &cycle.acts);
        let (dir, base) = (cycle.dir(), cycle.base());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let counts = Rc::new(Counts::against(TIMEOUT_US));
        let mut kept = keeping(&counts);
        let delay = Delay::of(LATENCY);
        PLANT.with(|plant| plant.borrow_mut().wait_us = wait_us);
        let start = Started {
            ordinal: 1,
            given: &given,
            boot: None,
            counts: Some(Rc::clone(&counts)),
        };
        let (first, (sent, filled_key, answers, record)) =
            tenure(&cycle, (&mut rig, &mut kept), start, &delay, |kill| {
                let sent = fill(exercise, &given);
                let (key, version) = largest_filled(exercise, acts);
                let (_, opening) = last_open(exercise, WORKLOAD).unwrap();
                let mut call = commands::remote(exercise, acts, &opening).unwrap();
                delay.raise(true);
                let answers = [(Op::Get, 0), (Op::Fill, version)].map(|(op, version)| {
                    let begun = Reading::now();
                    let class = acts.class(key);
                    let reply = call.call(Request {
                        op,
                        key,
                        version,
                        class,
                    });
                    (reply.map(|reply| reply.replied), begun.elapsed())
                });
                delay.raise(false);
                let record = quiesced(dir, base);
                kill.store(true, Ordering::Release);
                (sent, (key, version), answers, record)
            });
        assert_eq!(first.open, Opened::Cold, "{first:?}");
        assert_eq!(
            sent,
            (0, String::new()),
            "the fill behind late ends as one with no instant"
        );
        let [(got, get_span), (put, fill_span)] = answers;
        let rows = cycle.ledger().lines.len() as u64;
        assert_eq!(
            rows,
            acts.steps().count() as u64,
            "premise: a row for each act of the pattern"
        );
        let kept = record.late.expect("the owner keeps the counts");
        let wait = Duration::from_micros(wait_us.unwrap_or(5_000_000) + BACKSTOP_US);
        match wait_us {
            None => {
                let exact = match &got {
                    Ok(Replied::Hit {
                        bytes,
                        judged_error: false,
                        ..
                    }) => acts.intact(filled_key.0, filled_key.1, bytes),
                    _ => false,
                };
                assert!(exact, "the get is a hit with the pattern's bytes: {got:?}");
                assert_eq!(put, Ok(Replied::Acked));
                assert!(
                    get_span >= LATENCY && fill_span >= LATENCY,
                    "each act waited on a delayed command: {get_span:?} {fill_span:?}"
                );
                assert!(
                    get_span < wait && fill_span < wait,
                    "each act ends inside the wire's wait: {get_span:?} {fill_span:?}"
                );
                assert_eq!(
                    record.acked,
                    rows + 1,
                    "the acknowledged refill is the one acknowledgment behind the pattern's"
                );
                assert!(kept.writes >= 1 && kept.reads >= 1, "{kept:?}");
            }
            Some(_) => {
                assert_eq!(
                    (got, put),
                    (Ok(Replied::Error), Ok(Replied::Refused)),
                    "past the wire's wait a get is answered with an error, and a fill, whose upload \
                     takes that wait as its deadline, as refused"
                );
                let slack = wait + Duration::from_secs(2);
                assert!(
                    get_span < slack && fill_span < slack,
                    "the answer comes at the wait's end: {get_span:?} {fill_span:?}"
                );
                assert_eq!(
                    record.acked, rows,
                    "an act the owner answered with no acknowledgment raises its count of them by none"
                );
            }
        }
        assert_eq!(
            (kept.timeout_us, kept.reports, kept.window_closed),
            (TIMEOUT_US, 0, false),
            "the simulated driver reports no timeout, and the Report is not delayed: {kept:?}"
        );
    }
}

#[test]
fn the_window_reads_closed_once_a_turn_finds_it_refusing_behind_one_that_found_it_open() {
    let counts = Rc::new(Counts::against(TIMEOUT_US));
    let mut kept = Keeping::of(counts);
    kept.sampled(true);
    kept.sampled(true);
    assert!(
        !kept.stated().window_closed,
        "the turns ahead of the tenure's first open window close nothing"
    );
    kept.sampled(false);
    assert!(!kept.stated().window_closed);
    kept.sampled(true);
    assert!(kept.stated().window_closed);
    kept.sampled(false);
    assert!(
        kept.stated().window_closed,
        "a window that reopens stays closed in the record"
    );
}

#[test]
fn a_watch_that_keeps_no_counts_never_reads_the_serving_window_and_one_that_keeps_them_reads_it_each_turn()
 {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), cycle.base());
    let sized = sizing::sized(&shape(), PATTERN, &BOUNDS).unwrap();
    let storage = sizing::storage(&shape(), PATTERN, &sized.layout).unwrap();
    let reads = Cell::new(0u32);
    let refusing = Cell::new(false);
    let refused = || {
        reads.set(reads.get() + 1);
        refusing.get()
    };
    let published = RefCell::new(Vec::new());
    let publish = |_: &str, bytes: &[u8]| -> std::io::Result<()> {
        published.borrow_mut().push(bytes.to_vec());
        Ok(())
    };
    let turned = |now_us: u64| {
        instants::turned(|| Turn {
            now_us,
            acts: Counted::default(),
            report: VolumeReport::default(),
            table_commands: 0,
            storage: &storage,
            session: SESSION,
            dir,
            publish: &publish,
            refused: &refused,
        });
    };
    let park = || Box::new(|| -> () { panic!("no case holds the owner") }) as Box<dyn FnMut()>;
    let of = (1, cycle.exercise.keys);
    for instant in [None, Some(Instant::Streaming), Some(Instant::Late)] {
        let watching = watching(Watch::of(dir, base, of, instant, park()).unwrap());
        turned(1);
        turned(2);
        drop(watching);
    }
    assert_eq!(
        reads.get(),
        0,
        "a watch that keeps no counts builds its view and leaves the serving window unread"
    );
    // A watch that keeps the counts reads the window once a turn, and its record states what the turns read:
    // closed where a turn found the gate refusing behind one that found it open, and open where none did.
    instants::ask(dir, base, 1).unwrap();
    for closes in [true, false] {
        let (before, records) = (reads.get(), published.borrow().len());
        let kept = Keeping::of(Rc::new(Counts::against(TIMEOUT_US)));
        let watch = Watch::of(dir, base, of, Some(Instant::Late), park()).unwrap();
        let watching = watching(watch.keeping(kept));
        refusing.set(false);
        turned(3);
        refusing.set(closes);
        turned(4);
        turned(instants::ASK_PERIOD_US);
        drop(watching);
        assert_eq!(reads.get() - before, 3, "one reading a turn");
        let published = published.borrow();
        assert_eq!(published.len(), records + 1, "one record behind the ask");
        let record: Record = serde_json::from_slice(published[records].trim_ascii_end()).unwrap();
        assert_eq!(
            record
                .late
                .map(|late| (late.timeout_us, late.window_closed)),
            Some((TIMEOUT_US, closes)),
            "the record states the window as the watch's turns read it"
        );
    }
    let source = include_str!("instants.rs");
    assert_eq!(source.matches("(turn.refused)()").count(), 1);
    let owner = include_str!("owner.rs");
    assert_eq!(owner.matches("authority_report()").count(), 1);
    assert_eq!(
        owner
            .matches("let refused = || owner.authority_report().refusal.is_some();")
            .count(),
        1,
        "the owner's turn makes the reading inside a closure it hands the watch"
    );
}
