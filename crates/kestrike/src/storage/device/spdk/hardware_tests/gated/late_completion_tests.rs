use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant as Reading};

use serde_json::{Value, json};

use super::super::cell::binding::asked;
use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::commands::{self, Seen, last_open, own_euid};
use super::super::cell::device::limits;
use super::super::cell::exercise::{Exercise, record_name, start_record};
use super::super::cell::ledger::Book;
use super::super::cell::measure::{Stopped, clock_us};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::{CellRig, Opened};
use super::super::cell::pattern::Pattern as Acts;
use super::super::cell::rules::Opening;
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::commands::counted;
use super::commands_tests::{Raised, SPAN, rebooted, unhooked};
use super::crash::{
    Handed, Interrupted, Reads, Reused, Stream, admitted, checking, filled, judged, late_marked,
    reusing, reusing_with, ruled, unreached, voided,
};
use super::crash_tests::{Cycle, WORKLOAD, check, entries, fill, tagged, unreserved};
use super::instant_tests::heard;
use super::instants::{
    self, ASKED, Armed, Given, Instant, Record, Turn, Watch, line, recorded, refilled, watching,
};
use super::late_completion::{
    Counts, Delayed, Form, Keeping, Kept, Late, Micros, Settled, Start, TIMEOUT, Timed, Waiting,
    digest, instant_us, quieting, settling, timeout,
};
use super::ops::{BACKSTOP_US, Counts as Counted, PLANT, Seen as Wired, refuted};
use super::owner::{BOUNDS, Direct, Inside, SERVICING, Tenured};
use super::owner_tests::{Doubled, PATTERN, Run, copied, device, rig, shape, tenured_by, widened};
use super::reading::launched;
use super::sizing;
use crate::bind::authority_tests::owner_setup;
use crate::net::{Outcome as Fetched, UploadOutcome};
use crate::storage::device::loss_pairing::{Subject, reports, unlatched};
use crate::storage::device::sim::{SimControl, Stage};
use crate::storage::gate_fixture::{self, Control, Reserving};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    CommandTable, CommandToken, Completion, CompletionSink, DeviceRange, Disk, EngineBudget,
    IO_UNIT, PoolKind, SpdkAttachError, VolumeReport,
};

/// The I/O timeout the late-completion exercise states, in microseconds, and the latency of its delay.
const TIMEOUT_US: u64 = 200_000;
const LATENCY: Duration = Duration::from_millis(300);
/// The boot of a start that stands behind a killed owner's host reboot.
const NEXT_BOOT: &str = "6f2a9a1c-0000-4000-8000-0000000000b2";
/// An instant the scripted cases state, and its microseconds since the Unix epoch.
const STATED: &str = "2026-12-15T22:01:00Z";
const STATED_US: u64 = 1_797_372_060_000_000;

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

thread_local! {
    /// The Reports a case withholds from the owner of this thread: while the flag is raised, the reservation
    /// doubles of the registry deliver no completion. Each service of a tenure that [`hooked`] hooks applies it.
    static WITHHELD: RefCell<Option<(Arc<AtomicBool>, Control)>> = const { RefCell::new(None) };
    /// The damage a case orders on the medium under the owner of this thread. A tenure that [`hooked`] hooks
    /// while an order book stands records the writes its device executes, and each of its services carries
    /// out an order that waits.
    static DAMAGING: RefCell<Option<Damaging>> = const { RefCell::new(None) };
}

/// What a case orders of the medium under an owner, and what came of the order.
#[derive(Default)]
enum Damage {
    #[default]
    Unasked,
    /// Damage the sector that holds the first of these bytes in the last write that carried them.
    Wanted(Vec<u8>),
    /// The device byte where the damaged sector starts; `None` where no recorded write carried the bytes.
    Done(Option<u64>),
}

type Damaging = Arc<Mutex<Damage>>;

/// `damaged` orders the damage of one sector below the last write that carried `bytes`, waits until a service
/// of the owner has carried the order out, and returns where the sector starts. The medium then holds other
/// bytes there than the write left, as it does where a write of a dead tenure lands late.
fn damaged(book: &Damaging, bytes: &[u8]) -> Option<u64> {
    *book.lock().unwrap() = Damage::Wanted(bytes.to_vec());
    let begun = Reading::now();
    loop {
        if let Damage::Done(at) = &*book.lock().unwrap() {
            return *at;
        }
        assert!(begun.elapsed() < SPAN, "a service carries the order out");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// `hooked` puts `delay` and a kill on the drivers `rig` hands out. Each service of the owner moves the device's
/// clock to the wall time behind the hook's start and delays each command that is ready and carries no delay.
/// Once `kill` is raised no device command executes from the owner's next service on, and `stop` is raised.
/// Where the thread holds an order book of [`DAMAGING`], each service also carries out the order that waits.
fn hooked(rig: &mut Sim<'_>, delay: &Delay, kill: Arc<AtomicBool>, stop: Arc<AtomicBool>) {
    let attached = Rc::new(RefCell::new(None::<SimControl>));
    let watched = Rc::clone(&attached);
    let book = DAMAGING.with_borrow(Clone::clone);
    let recording = book.is_some();
    rig.watch = Some(Box::new(move |control| {
        if let Some(control) = control.filter(|_| recording) {
            control.record_attempts();
        }
        *watched.borrow_mut() = control.cloned();
    }));
    let begun = Reading::now();
    let (on, latency_us) = (Arc::clone(&delay.on), delay.latency_us);
    let servicing = move || {
        WITHHELD.with_borrow(|withheld| {
            if let Some((raised, registry)) = withheld {
                registry.borrow_mut().budget = raised.load(Ordering::Acquire).then_some(0);
            }
        });
        let attached = attached.borrow();
        let Some(control) = attached.as_ref() else {
            return;
        };
        if let Some(book) = &book {
            let mut order = book.lock().unwrap();
            let wanted = match &*order {
                Damage::Wanted(bytes) => Some(bytes.clone()),
                Damage::Unasked | Damage::Done(_) => None,
            };
            if let Some(bytes) = wanted {
                let held = |start: u64, written: &[u8]| {
                    let at = (written.windows(bytes.len())).position(|window| window == bytes)?;
                    Some(start + at as u64)
                };
                let attempts = control.attempts();
                let found =
                    (attempts.iter().rev()).find_map(|attempt| held(attempt.start, &attempt.bytes));
                let sector = found.map(|at| at - at % 512);
                *order = Damage::Done(sector.filter(|at| control.try_damage(*at, 512).is_ok()));
            }
        }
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
    match start.boot {
        Some(boot) => cycle.started_on(boot, ordinal, given),
        None => cycle.started(ordinal, given),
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
    let clock = super::late_completion::boot_micros();
    // SAFETY: The reader reads nothing of the driver it is handed.
    unsafe { Kept::over(Doubled::new(), clock, |_| 0, Rc::clone(counts)) }
}

thread_local! {
    /// How often [`reported`] was read on this thread since [`reporting`] made its adapter.
    static READINGS: Cell<u64> = const { Cell::new(0) };
}

/// A stand-in for a driver's own count of timeout reports: 3 at its first reading, which a [`Timed`] takes as it
/// takes the driver, and 10 at each later one, so a wrapper that states the count's rise states 7.
fn reported(_: &mut Reserving) -> u64 {
    let readings = READINGS.get();
    READINGS.set(readings + 1);
    if readings == 0 { 3 } else { 10 }
}

/// The adapter of [`keeping`] with [`reported`] as its reader of the driver's count.
fn reporting(counts: &Rc<Counts>) -> Kept<Doubled, Reserving> {
    READINGS.set(0);
    let clock = super::late_completion::boot_micros();
    // SAFETY: `reported` reads a counter of this thread and nothing of the driver it is handed.
    unsafe { Kept::over(Doubled::new(), clock, reported, Rc::clone(counts)) }
}

/// What a start of these cases is given: `late`, and the timeout its owner counts against.
fn late(timeout_us: u64) -> Given {
    Given {
        instant: Some(Instant::Late),
        timeout_us: Some(timeout_us),
        ..Given::default()
    }
}

/// The wall clock as the commands that wait read it.
fn wall_us() -> u64 {
    super::late_completion::wall_us().unwrap()
}

/// The UTC text of `us` microseconds since the Unix epoch with six digits of fraction, as the cell's act
/// writes an instant: the date from the day count by the civil calendar's own arithmetic.
fn stamp(us: u64) -> String {
    let (seconds, micros) = (us / 1_000_000, us % 1_000_000);
    let (days, of_day) = (seconds / 86_400 + 719_468, seconds % 86_400);
    let (era, of_era) = (days / 146_097, days % 146_097);
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_based = (5 * of_year + 2) / 153;
    let day = of_year - (153 * march_based + 2) / 5 + 1;
    let month = if march_based < 10 {
        march_based + 3
    } else {
        march_based - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let (hour, minute, second) = (of_day / 3_600, of_day % 3_600 / 60, of_day % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{micros:06}Z")
}

/// `delayed` writes the delay record of `dir`'s cycle as the cell's act does: one line, the instants in UTC text.
fn delayed(dir: &Path, name: &str, (start_us, end_us): (u64, u64), latency_ms: u64) {
    let object = json!({"start": stamp(start_us), "latency_ms": latency_ms, "end": stamp(end_us)});
    state::publish(dir, name, format!("DELAY {object}\n").as_bytes()).unwrap();
}

#[test]
fn the_late_rig_sets_the_i_o_timeout_alone_where_the_cell_s_rig_sets_none_at_a_depth_above_ten_and_at_ten_or_below()
 {
    let setup = owner_setup();
    let lock = copied(&setup);
    let arena = shape().arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = gate_fixture::own();
    assert_eq!(
        super::super::CONFIG.timeout_io_us,
        Some(30_000_000),
        "premise: the standing configuration of the hardware tests asks an I/O timeout of 30 s"
    );
    for depth in [8u16, 10, 11, 64] {
        let standing = asked(depth, &lock);
        assert_eq!(
            (
                standing.queue_depth,
                standing.timeout_io_us,
                standing.timeout_admin_us
            ),
            (u32::from(depth).max(10), None, 30_000_000),
            "premise: the cell's rig asks no I/O timeout, an admin timeout of 30 s and the larger of 10 and \
             its depth"
        );
        let mut spdk = device(&lock, &env, &arena, own);
        spdk.depth = depth;
        let start = Start::over(Direct::new(super::owner::limits().unwrap()), TIMEOUT_US);
        let timed = crate::storage::SpdkConfig {
            timeout_io_us: Some(TIMEOUT_US),
            ..standing
        };
        assert_eq!(start.config(standing), timed, "depth {depth}");
        assert_eq!(
            (
                start.config(standing).queue_depth,
                start.config(standing).timeout_admin_us
            ),
            (standing.queue_depth, standing.timeout_admin_us),
            "depth {depth}: the queue depth and the admin timeout are the standing rig's"
        );
        let (registers, handed) = (Cell::new(0), Cell::new(None));
        let refused = start.started(
            &mut spdk,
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
        let left = &spdk;
        assert!(left.registration.is_none() && left.started.is_empty() && !left.unstopped);
    }
    let released = arena.release().map_err(|blocked| blocked.registrations);
    assert!(released.is_ok(), "{released:?}");
}

#[test]
fn the_late_rig_s_start_is_the_standing_start_call_for_call_and_an_untimed_owner_runs_the_standing_rig()
 {
    use crate::oracle::guard_tests::tokens;
    // The late start is one call of the cell's own start of a gated tenure's driver, with its registration
    // handed on and its bind step between. It holds no step of a start itself, so it makes each step that the
    // standing start makes, in that start's order, and each one that the standing start gains.
    let driven = include_str!("late_completion/rig.rs");
    let late = &driven[driven.find("\n    pub(crate) fn started<'a, 'l>(").unwrap()..];
    let opened = ") -> Result<Capped<SpdkDisk<'l>>, Refused> {";
    let late = &late[late.find(opened).unwrap() + opened.len()..];
    // A call that the formatter breaks over lines holds a comma behind its last word.
    let late = tokens(&late[..late.find("\n    }\n").unwrap()]).concat();
    let late = late.replace(",)", ")");
    assert_eq!(
        late.matches("rig.start_gated_by(register,").count(),
        1,
        "the late start holds one call of the standing start, with the registration it was handed: {late}"
    );
    for own in ["register(", ".map(", ".verify(", ".enable_reservations("] {
        assert_eq!(
            late.matches(own).count(),
            0,
            "{own}: the late start makes no step of a start itself: {late}"
        );
    }
    assert_eq!(
        late.matches("bind(host,lock,registration,self.config(standing),pair,limits)")
            .count(),
        1,
        "the bind step hands on what the standing start hands it, with the configuration timed: {late}"
    );
    assert_eq!(
        driven
            .matches("self.started(rig, ArenaRegistration::register, attach)")
            .count(),
        1,
        "the late start takes the standing registration and bind"
    );
    let cell = tokens(include_str!("../cell/device.rs")).concat();
    let gated = "self.start_by((self.pair,Medium::Gate),ArenaRegistration::register,attach,)";
    assert_eq!(
        cell.matches(gated).count(),
        1,
        "the cell's rig starts the gated tenure's driver under the gate medium, with that registration \
         and bind"
    );
    // The cell's case on the pairs under which its rigs attach counts this call as the fourth start of the
    // cell's device file.
    let handed = "self.start_by((self.pair,Medium::Gate),register,bind)";
    assert_eq!(
        cell.matches(handed).count(),
        1,
        "the start that the late start calls is that same start under the gate medium, through its \
         caller's registration and bind"
    );
    let command = tokens(include_str!("commands.rs")).concat();
    // The start and the owner both read what they are given through the launch's reader, ahead of any other
    // statement but the one read of the instant's variable, so a refused timeout and `late` with none exit 2
    // ahead of the launch and of every custody step.
    let entry = "letcrash=matchGiven::launching(&instant::crash_words(var)){\
                 Ok(crash)=>crash,Err(why)=>returnusage(&instant::beside(&why)),};";
    assert_eq!(command.matches(entry).count(), 2, "{entry}");
    // A start with no timeout runs the standing call under its road's adapter, through the takeover's
    // call, which with no form is `hold::tenured`; one with a timeout runs the same road, `hold::tenured` over
    // the cell's rig, under the late start.
    for wired in [
        "ifletSome(timeout)=timeout{\
         (tenured,latched)=under_timeout(&mutrig,direct,timeout,arming,gated);}else{\
         letdirect=road.adapter(direct,&rig,&gated.local);",
        "(tenured,latched)=takeover::tenured(&mutrig,direct,arming,gated,taking);}\
         letstop_requested=",
        "fnunder_timeout(rig:&mutSpdk<'_,'_>,direct:Direct,timeout:Timeout,arming:Arming,\
         gated:Gated<'_>,)->(Tenured,bool){",
        "letmutrig=Spdk{",
        "letstart=late_completion::Start::over(direct,timeout.micros());",
        "Timeout::Plain(_)=>hold::tenured(rig,start,arming,gated),",
        "Timeout::Counted(counts)=>{\
         hold::tenured(rig,late_completion::kept(start,counts),arming,gated)}",
        "lettimeout=match(crash.instant,crash.timeout_us){\
         (Some(instants::Instant::Late),Some(micros))=>{\
         Some(Timeout::Counted(Rc::new(Counts::against(micros))))}\
         (Some(instants::Instant::Late),None)=>returnusage(&Given::untimed()),\
         (_,micros)=>micros.map(Timeout::Plain),};",
        "(Ok(watch),Some(Timeout::Counted(counts)))=>{\
         watch.keeping(Keeping::of(Rc::clone(counts)))}",
    ] {
        assert_eq!(command.matches(wired).count(), 1, "{wired}");
    }
    // The late rig holds no stop and no watchdog of its own: the standing start, which it calls, stops a
    // driver that it cannot hand out and undoes the registration behind a refused bind.
    for own in ["stop_driver", "unstopped", "Watchdog", "TEARDOWN"] {
        assert_eq!(driven.matches(own).count(), 0, "{own}");
    }
    // The counting adapter over the late start runs on a device alone: its reader of the driver's count and
    // its clock are held by its text, and so is the hand-off of the timeout to the tenure. Its clock is the
    // owner's own reading of the boot clock, in microseconds.
    let adapter = "Kept::over(start, boot_micros(), |disk| disk.timeouts().0, counts)";
    assert_eq!(driven.matches(adapter).count(), 1, "{adapter}");
    let clock = "Rc::new(|| boot_ticks().map(|ticks| ticks / 1_000))";
    assert_eq!(driven.matches(clock).count(), 1, "{clock}");
    assert_eq!(command.matches("letarmed=(armed,timeout);").count(), 1);
}

#[test]
fn the_late_start_answers_through_the_device_rig_s_adapter_on_the_cell_s_rig() {
    use super::super::cell::device::Spdk;
    let setup = owner_setup();
    let lock = copied(&setup);
    let arena = shape().arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = gate_fixture::own();
    let timed = || Start::over(Direct::new(super::owner::limits().unwrap()), TIMEOUT_US);
    let mut rig = device(&lock, &env, &arena, own);
    let (direct, start) = (Direct::new(super::owner::limits().unwrap()), timed());
    let local = crate::bind::FreshRecords {
        lock: &lock.0,
        ..crate::bind::authority_tests::owner_records(&setup)
    };
    // The late start answers each call but the driver's start as the device rig's adapter answers it.
    assert_eq!(
        (
            Inside::<Spdk<'_, '_>>::issued(&start, &rig, own),
            Inside::<Spdk<'_, '_>>::issued(&direct, &rig, own),
        ),
        (own, own)
    );
    assert_eq!(Inside::<Spdk<'_, '_>>::binds(&start, &rig, &local), Ok(()));
    assert_eq!(
        Inside::<Spdk<'_, '_>>::limits(&start),
        super::owner::limits().unwrap()
    );
    assert!(!Inside::<Spdk<'_, '_>>::unproven(&start, &rig));
    // The adapter reads the rig and not its caller: it issues the rig's pair where the caller names another,
    // and it refuses a rig that attaches through another owner lock. The counting adapter over the late start
    // gives the same answers through it.
    let foreign = gate_fixture::foreign();
    let other = device(&lock, &env, &arena, foreign);
    let elsewhere = crate::bind::authority_tests::owner_records(&setup);
    let kept = super::late_completion::kept(timed(), Rc::new(Counts::against(TIMEOUT_US)));
    assert_eq!(
        (
            Inside::<Spdk<'_, '_>>::issued(&start, &other, own),
            Inside::<Spdk<'_, '_>>::issued(&kept, &other, own),
        ),
        (foreign, foreign),
        "the rig's pair, not the caller's"
    );
    assert!(Inside::<Spdk<'_, '_>>::binds(&start, &other, &elsewhere).is_err());
    assert!(Inside::<Spdk<'_, '_>>::binds(&kept, &other, &elsewhere).is_err());
    assert_eq!(Inside::<Spdk<'_, '_>>::binds(&kept, &rig, &local), Ok(()));
    assert_eq!(
        Inside::<Spdk<'_, '_>>::limits(&kept),
        super::owner::limits().unwrap()
    );
    assert!(!Inside::<Spdk<'_, '_>>::unproven(&kept, &rig));
    // The forwards that act on a device are held by their text: each call of the adapter's trait but the
    // driver's start hands the device rig's adapter the same call, and the counting adapter hands its inner
    // adapter each call, the driver's start among them.
    let source = include_str!("late_completion/rig.rs");
    for (forward, count) in [
        ("Inside::<Spdk<'a, 'l>>::limits(&self.inner)", 1),
        ("self.inner.limits()", 1),
        ("self.inner.issued(rig, caller)", 2),
        ("self.inner.binds(rig, local)", 2),
        ("self.inner.unproven(rig)", 2),
        ("self.inner.wrap(capped, pair)", 2),
        ("self.inner.unwrap(disk)", 1),
        ("self.inner.unwrap(capped)", 1),
        ("self.inner.gated(rig)", 1),
        ("self.started(rig, ArenaRegistration::register, attach)", 1),
    ] {
        assert_eq!(source.matches(forward).count(), count, "{forward}");
    }
    rig.unstopped = true;
    assert!(Inside::<Spdk<'_, '_>>::unproven(&start, &rig));
    assert!(Inside::<Spdk<'_, '_>>::unproven(&kept, &rig));
}

/// A driver that accepts or refuses each submit as the case says, posts an accepted command's completion at
/// once and hands the posted completions out in their order; where the case says so, a pick unwinds behind the
/// completions it pushed. It counts how often its count was read. The case holds the script beside the wrapper
/// that holds the driver.
#[derive(Default)]
struct Script {
    refusing: bool,
    unwinding: bool,
    quit: Option<Quit>,
    /// Has the reader of the driver's count unwind at each reading while it is set.
    unread: bool,
    posted: VecDeque<Completion>,
    read: u64,
}

/// The refusal of a scripted driver that refuses: one the driver may lift, with a code of its own.
const FULL: crate::storage::SubmitRefusal = crate::storage::SubmitRefusal {
    reason: crate::storage::RefusalReason::QueueFull,
    code: Some(libc::ENOMEM),
};

/// A scripted submit unwinds either before the refusal check or after it posted the accepted command's
/// completion.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Quit {
    Ahead,
    Behind,
}

const QUIT: &str = "the scripted submit unwinds";

/// The longest write and the longest read that the scripted driver states, in bytes.
const LONGEST: (u32, u32) = (32 * 4_096, 8 * 4_096);

struct Scripted(Rc<RefCell<Script>>);

impl Scripted {
    fn submitted(&mut self, token: CommandToken) -> Result<(), crate::storage::SubmitRefusal> {
        let mut script = self.0.borrow_mut();
        if script.quit == Some(Quit::Ahead) {
            drop(script);
            std::panic::panic_any(QUIT);
        }
        if script.refusing {
            return Err(FULL);
        }
        script.posted.push_back(Completion {
            token,
            status: crate::storage::DeviceStatus::Nvme(0),
        });
        if script.quit == Some(Quit::Behind) {
            drop(script);
            std::panic::panic_any(QUIT);
        }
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

    fn long_write(&self) -> u32 {
        LONGEST.0
    }

    fn long_read(&self) -> u32 {
        LONGEST.1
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

    fn ring(&mut self) -> u32 {
        0
    }
}

/// A [`Timed`] over a scripted driver, with the clock the case moves and the counts the wrapper raises. The
/// wrapper's reader of the driver's count returns how often it was read, behind the count the case gave the
/// driver ahead of the wrapper.
struct Bench {
    timed: Timed<Scripted>,
    script: Rc<RefCell<Script>>,
    now: Rc<Cell<Option<u64>>>,
    /// Has the clock unwind at each reading while it is set.
    broken: Rc<Cell<bool>>,
    /// How often the wrapper read the clock.
    readings: Rc<Cell<u64>>,
    counts: Rc<Counts>,
}

impl Bench {
    fn new() -> Self {
        Self::of(TIMEOUT_US, 0)
    }

    /// The bench whose wrapper counts against `timeout_us`, over a driver that read `reported` timeout reports
    /// ahead of the wrapper.
    fn of(timeout_us: u64, reported: u64) -> Self {
        let script = Script {
            read: reported,
            ..Script::default()
        };
        Self::over(timeout_us, script)
    }

    /// The bench whose wrapper counts against `timeout_us` and takes a driver that stands as `script` says.
    fn over(timeout_us: u64, script: Script) -> Self {
        let (now, counts) = (
            Rc::new(Cell::new(Some(1_000))),
            Rc::new(Counts::against(timeout_us)),
        );
        let broken = Rc::new(Cell::new(false));
        let readings = Rc::new(Cell::new(0));
        let (read, breaks, counted) = (Rc::clone(&now), Rc::clone(&broken), Rc::clone(&readings));
        let clock: Micros = Rc::new(move || {
            counted.set(counted.get() + 1);
            assert!(!breaks.get(), "the clock of this case unwinds");
            read.get()
        });
        let reports = |disk: &mut Scripted| {
            let mut script = disk.0.borrow_mut();
            assert!(!script.unread, "the reader of this case unwinds");
            script.read += 1;
            script.read
        };
        let script = Rc::new(RefCell::new(script));
        let driver = Scripted(Rc::clone(&script));
        // SAFETY: The reader touches the case's script alone, which the scripted driver shares: it raises and
        // returns the script's count of reports, takes no completion, and changes no command and no stop of the
        // driver. Where a case has it unwind, it unwinds ahead of that rise and has changed nothing.
        let timed = unsafe { Timed::over(driver, clock, reports, Rc::clone(&counts)) };
        Self {
            timed,
            script,
            now,
            broken,
            readings,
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
        self.submitted(kind, raw).is_ok()
    }

    /// One submit of `kind` under the token `raw`: what the wrapper returns.
    fn submitted(&mut self, kind: Op, raw: u64) -> Result<(), crate::storage::SubmitRefusal> {
        let token = CommandToken::from_raw(raw);
        let device = DeviceRange::new(0, IO_UNIT as u32).unwrap();
        let memory =
            crate::storage::DmaRange::new(std::ptr::NonNull::dangling(), 0, IO_UNIT as u32);
        let report = crate::storage::ReservationCommand::Report { not_before: 0 };
        // SAFETY: `Timed` passes the token and the ranges on unchanged, and the scripted driver keeps the token
        // alone: no layer reads or writes the memory the dangling range names.
        unsafe {
            match kind {
                Op::Get => self.timed.submit_read(token, device, memory),
                Op::Fill => self.timed.submit_write(token, device, memory),
                Op::Invalidate => self.timed.submit_reservation(token, report, memory),
            }
        }
    }

    /// One pick into a sink of `room` completions: the tokens the sink took, in its order.
    fn pick(&mut self, room: usize) -> Vec<u64> {
        let picked = self.picked(room);
        picked.iter().map(|done| done.token.raw()).collect()
    }

    /// One pick into a sink of `room` completions: what the sink took, in its order.
    fn picked(&mut self, room: usize) -> Vec<Completion> {
        let mut out = Vec::with_capacity(room);
        self.timed
            .pick_completions(&mut CompletionSink::new(&mut out, room));
        out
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
fn the_wrapper_counts_against_the_timeout_its_counts_hold_and_not_against_the_floor() {
    let kinds = [Op::Fill, Op::Get, Op::Invalidate];
    for (timeout_us, late) in [(TIMEOUT_US, (1, 1, 1)), (250_000, (0, 0, 0))] {
        let mut bench = Bench::of(timeout_us, 0);
        for (raw, kind) in (1..).zip(kinds) {
            assert!(bench.submit(kind, raw));
        }
        bench.later(225_000);
        assert_eq!(bench.pick(3), [1, 2, 3]);
        assert_eq!(
            (bench.late(), bench.stated().timeout_us),
            (late, timeout_us),
            "a terminal 225 ms behind its submit is late against 200 ms and not against 250 ms"
        );
    }
}

#[test]
fn the_wrapper_states_the_rise_of_the_driver_s_count_behind_its_first_reading() {
    let mut bench = Bench::of(TIMEOUT_US, 5);
    assert_eq!(
        bench.stated().reports,
        0,
        "the reports of the driver's start, ahead of the wrapper, count in no tenure"
    );
    assert!(bench.submit(Op::Fill, 1));
    assert_eq!((bench.pick(1), bench.stated().reports), (vec![1], 1));
    assert_eq!((bench.pick(1), bench.stated().reports), (vec![], 2));
    bench.script.borrow_mut().unread = true;
    assert!(bench.submit(Op::Fill, 2));
    assert_eq!(
        (bench.pick(1), bench.stated().reports),
        (vec![2], 2),
        "a reader that unwinds ends no pick, and the count stands as it was last read"
    );
    bench.script.borrow_mut().unread = false;
    assert_eq!(
        (bench.pick(1), bench.stated().reports),
        (vec![], 3),
        "the next reading adds its rise over the last one that returned"
    );
    let unread = Script {
        read: 5,
        unread: true,
        ..Script::default()
    };
    let mut bench = Bench::over(TIMEOUT_US, unread);
    bench.script.borrow_mut().unread = false;
    assert_eq!(
        (bench.pick(1), bench.stated().reports),
        (vec![], 0),
        "a reader that unwinds as the wrapper takes the driver ends no start, and the first reading that \
         returns adds none of the driver's reports ahead of it"
    );
    assert_eq!(
        (bench.pick(1), bench.stated().reports),
        (vec![], 1),
        "the later readings rise over that one"
    );
}

#[test]
fn the_rise_of_the_driver_s_count_saturates_the_tenure_s_total_and_a_fall_of_it_adds_none() {
    // The wrapper's first reading of this driver's count is 6, and each reading is one above the script's.
    let mut bench = Bench::of(TIMEOUT_US, 5);
    bench.script.borrow_mut().read = u64::MAX - 2;
    assert_eq!(
        (bench.pick(1), bench.stated().reports),
        (vec![], u64::MAX - 7),
        "a rise from 6 to the largest count but one"
    );
    bench.script.borrow_mut().read = 10;
    assert_eq!(
        (bench.pick(1), bench.stated().reports),
        (vec![], u64::MAX - 7),
        "a reading below the last one adds none"
    );
    bench.script.borrow_mut().read = 100;
    assert_eq!(
        (bench.pick(1), bench.stated().reports),
        (vec![], u64::MAX),
        "a rise of 90 past the largest total ends no pick and leaves the total at its bound"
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
    // Where the clock unwinds behind a pick of the driver that unwound, the unwind that goes on is the driver's.
    assert!(bench.submit(Op::Fill, 3));
    bench.script.borrow_mut().unwinding = true;
    bench.broken.set(true);
    let mut out = Vec::with_capacity(4);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bench
            .timed
            .pick_completions(&mut CompletionSink::new(&mut out, 4));
    }));
    let payload = unwound.expect_err("the driver's unwind goes on past the wrapper");
    assert_eq!(
        (
            payload.downcast_ref::<&str>().copied(),
            out.len(),
            bench.late()
        ),
        (
            Some("the scripted pick unwinds behind its pushes"),
            1,
            (2, 0, 0)
        ),
        "the sink holds the completion, its terminal counts in none, and the payload is the driver's"
    );
}

#[test]
fn a_clock_that_unwinds_ends_no_submit_and_no_pick_and_its_commands_count_in_none() {
    let mut bench = Bench::new();
    for raw in 1..=2 {
        assert!(bench.submit(Op::Fill, raw));
    }
    bench.later(TIMEOUT_US + 1);
    bench.broken.set(true);
    assert_eq!(
        bench.submitted(Op::Fill, 3),
        Ok(()),
        "the driver's acceptance passes through a submit whose reading of the clock unwinds"
    );
    let reports = bench.stated().reports;
    assert_eq!(
        bench.pick(2),
        [1, 2],
        "the pick returns with each completion behind a reading of the clock that unwinds"
    );
    assert_eq!(
        (bench.late(), bench.stated().reports),
        ((0, 0, 0), reports + 1),
        "a terminal whose reading unwinds counts in none, and the driver's count is still read"
    );
    bench.broken.set(false);
    bench.later(TIMEOUT_US + 1);
    assert_eq!(
        (bench.pick(4), bench.late()),
        (vec![3], (0, 0, 0)),
        "a command whose submit found the clock unwinding counts in none"
    );
    for raw in 1..=2 {
        assert!(bench.submit(Op::Fill, raw));
    }
    bench.later(TIMEOUT_US);
    assert_eq!(
        (bench.pick(4), bench.late()),
        (vec![1, 2], (0, 0, 0)),
        "each terminal took its command's entry, so a token taken again is timed from its own submit"
    );
}

fn unwound(bench: &mut Bench, kind: Op, raw: u64) -> Option<&'static str> {
    let submit = std::panic::AssertUnwindSafe(|| bench.submitted(kind, raw));
    let payload = std::panic::catch_unwind(submit).expect_err("the submit unwinds");
    payload.downcast_ref::<&str>().copied()
}

#[test]
fn a_submit_that_unwinds_behind_the_driver_s_acceptance_counts_once_at_its_late_terminal_in_its_kind()
 {
    let kinds = [
        (Op::Fill, (1, 0, 0)),
        (Op::Get, (0, 1, 0)),
        (Op::Invalidate, (0, 0, 1)),
    ];
    for (kind, late) in kinds {
        let mut bench = Bench::new();
        bench.script.borrow_mut().quit = Some(Quit::Behind);
        assert_eq!(
            unwound(&mut bench, kind, 1),
            Some(QUIT),
            "the unwind that goes on past the wrapper carries the driver's payload"
        );
        bench.later(TIMEOUT_US);
        assert_eq!(
            (bench.pick(4), bench.late()),
            (vec![1], (0, 0, 0)),
            "the terminal is handed out, and at the timeout to the microsecond behind the unwind it is not late"
        );
        assert_eq!(unwound(&mut bench, kind, 2), Some(QUIT));
        bench.later(TIMEOUT_US + 1);
        assert_eq!(
            (bench.pick(4), bench.late()),
            (vec![2], late),
            "one microsecond later than the timeout the command counts once, in its own kind"
        );
        assert_eq!(
            (bench.pick(4), bench.late()),
            (vec![], late),
            "and at no later pick"
        );
    }
}

#[test]
fn a_submit_that_unwinds_ahead_of_the_driver_s_acceptance_raises_no_count_and_times_no_later_command_of_its_token()
 {
    let mut bench = Bench::new();
    bench.script.borrow_mut().quit = Some(Quit::Ahead);
    assert_eq!(unwound(&mut bench, Op::Fill, 1), Some(QUIT));
    bench.script.borrow_mut().quit = None;
    bench.later(TIMEOUT_US + 1);
    assert_eq!(
        (bench.pick(4), bench.late()),
        (vec![], (0, 0, 0)),
        "the driver queued no command, so no terminal comes and no count rises"
    );
    assert!(bench.submit(Op::Fill, 1), "the token names a new command");
    bench.later(TIMEOUT_US);
    assert_eq!(
        (bench.pick(4), bench.late()),
        (vec![1], (0, 0, 0)),
        "the new command is timed from its own submit, 200,000 microseconds ahead of its terminal, and \
         the unwound submit of its token stands 400,001 ahead"
    );
    bench.script.borrow_mut().quit = Some(Quit::Ahead);
    assert_eq!(unwound(&mut bench, Op::Get, 2), Some(QUIT));
    bench.script.borrow_mut().quit = None;
    let readable = bench.now.replace(None);
    assert!(
        bench.submit(Op::Get, 2),
        "submitted under an unreadable clock"
    );
    bench.now.set(readable);
    bench.later(TIMEOUT_US + 1);
    assert_eq!(
        (bench.pick(4), bench.late()),
        (vec![2], (0, 0, 0)),
        "a command whose submit finds the clock unreadable counts in none, also behind an unwound \
         submit of its token"
    );
}

#[test]
fn a_clock_that_unwinds_or_is_unreadable_behind_a_submit_that_unwinds_keeps_the_driver_s_payload_and_counts_none()
 {
    let mut bench = Bench::new();
    bench.script.borrow_mut().quit = Some(Quit::Behind);
    bench.broken.set(true);
    assert_eq!(
        unwound(&mut bench, Op::Fill, 1),
        Some(QUIT),
        "the unwind that goes on is the driver's where the clock unwinds behind it"
    );
    bench.broken.set(false);
    let readable = bench.now.replace(None);
    assert_eq!(unwound(&mut bench, Op::Fill, 2), Some(QUIT));
    bench.now.set(readable);
    bench.later(TIMEOUT_US + 1);
    assert_eq!(
        (bench.pick(4), bench.late()),
        (vec![1, 2], (0, 0, 0)),
        "each terminal is handed out, and a command whose unwound submit found the clock unwinding or \
         unreadable counts in none"
    );
}

/// The trait answers one transfer of the geometry for a wrapper that states no length of its own.
#[test]
fn the_wrapper_states_the_driver_s_longest_write_and_longest_read() {
    let bench = Bench::new();
    assert_eq!((bench.timed.long_write(), bench.timed.long_read()), LONGEST);
}

#[test]
fn the_wrapper_hands_the_sink_each_completion_in_order_and_counts_what_it_handed_out_alone() {
    let mut bench = Bench::new();
    for raw in 1..=3 {
        assert!(bench.submit(Op::Fill, raw));
    }
    bench.later(TIMEOUT_US + 1);
    let read = bench.readings.get();
    assert_eq!(bench.pick(0), [0u64; 0], "a sink with no room takes none");
    assert_eq!(
        bench.readings.get() - read,
        0,
        "a pick that hands out no completion reads no clock"
    );
    let failed = crate::storage::DeviceStatus::Nvme(0x0281);
    bench.script.borrow_mut().posted[1].status = failed;
    let done = |raw: u64, status| Completion {
        token: CommandToken::from_raw(raw),
        status,
    };
    assert_eq!(
        (bench.picked(2), bench.late()),
        (
            vec![
                done(1, crate::storage::DeviceStatus::Nvme(0)),
                done(2, failed)
            ],
            (2, 0, 0)
        ),
        "the sink's room bounds the pick, each completion passes with its status, and the third command \
         is not at its terminal"
    );
    assert_eq!(
        bench.readings.get() - read,
        1,
        "one reading of the clock serves both terminals of the pick"
    );
    assert_eq!((bench.pick(4), bench.late()), (vec![3], (3, 0, 0)));
    assert_eq!(
        bench.stated().reports,
        3,
        "the driver's own count is read behind each pick"
    );

    bench.refusing(true);
    assert_eq!(
        bench.submitted(Op::Fill, 4),
        Err(FULL),
        "the driver's refusal passes through with its reason and its code"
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
fn the_counting_wrapper_forwards_its_simulated_device_s_loss_its_word_and_its_drained_answer() {
    use crate::storage::device::sim::{Mode, SCRIPT, SimConfig, SimDisk, StatusForm, sim};
    const BLOCK: u32 = 4096;
    let wrapped = || {
        let (disk, control) = sim(SimConfig {
            seed: 7,
            capacity: 64 * u64::from(BLOCK),
            queue_depth: 4,
            max_transfer: BLOCK,
            form: StatusForm::Kernel,
            mode: Mode::Direct,
            script: SCRIPT,
        });
        let clock: Micros = Rc::new(|| Some(1_000));
        let counts = Rc::new(Counts::against(TIMEOUT_US));
        // SAFETY: The reader reads nothing of the driver it is handed.
        let timed = unsafe { Timed::over(disk, clock, |_| 0, counts) };
        (timed, control)
    };
    reports::<Timed<SimDisk>>(|| {
        let (timed, control) = wrapped();
        Subject::simulated(timed, control)
    });
    // The wrapper hands on its driver's statement of the latest pick: none ahead of a pick, and the
    // driver's own behind a pick that found no completion ready.
    let (mut timed, _control) = wrapped();
    assert!(!timed.drained(), "no pick ran");
    let mut picked = Vec::with_capacity(1);
    timed.pick_completions(&mut CompletionSink::new(&mut picked, 1));
    assert!(
        picked.is_empty() && timed.drained(),
        "a pick over an idle device proves it drained"
    );
}

/// The scripted driver keeps the trait's defaults: `lost` answers false and `loss_word` answers `None`.
#[test]
fn the_scripted_driver_keeps_the_default_loss_answers() {
    unlatched::<Scripted>(&Scripted(Rc::default()));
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
    // SAFETY: The reader reads nothing of the driver it is handed.
    let timed = unsafe { Timed::over(driver, clock, |_| 0, Rc::clone(&counts)) };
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

#[test]
fn the_wrapper_meets_the_disk_contract_over_the_simulated_device_and_counts_its_commands() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let driver = rig.driver().unwrap();
    let control = rig.control().expect("the rig's driver").clone();
    let counts = Rc::new(Counts::against(TIMEOUT_US));
    // Each reading lies more than the timeout behind the last, so each command the contract ends is late.
    let now = Cell::new(0);
    let clock: Micros = Rc::new(move || {
        now.set(now.get() + TIMEOUT_US + 1);
        Some(now.get())
    });
    // SAFETY: The reader reads nothing of the driver it is handed.
    let mut timed = unsafe { Timed::over(driver, clock, |_| 0, Rc::clone(&counts)) };
    let depth = timed.geometry().queue_depth;
    let pools = crate::storage::volume_fixture::arena_with(depth, 4);
    control.set_quiesce(crate::storage::device::sim::QuiesceMode::Reset);
    // SAFETY: The simulated device reaches the buffers only on this thread inside driver and control calls, so
    // an unwind leaves no access in flight.
    unsafe {
        crate::storage::device::disk_contract::meets_the_disk_contract(
            &mut timed,
            &pools,
            Duration::ZERO,
            || control.tick(u32::MAX),
        );
    }
    assert!(pools.release().is_ok());
    let stated = Keeping::of(counts).stated();
    assert!(
        stated.writes > 0 && stated.reads > 0,
        "the contract's writes and reads reached their terminals through the wrapper: {stated:?}"
    );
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
    assert_eq!(
        (
            super::super::IO_REPORT_US,
            super::super::CONFIG.timeout_io_us,
            super::super::cell::device::asked_of(8, None).timeout_io_us,
        ),
        (30_000_000, Some(30_000_000), None),
        "the ceiling is the report threshold of the hardware tests' standing configuration, 30 s, and the \
         cell's rig asks no I/O timeout"
    );
    assert_eq!(read("30000000"), Ok(Some(30_000_000)));
    for refused in [
        "199999",
        "0",
        "200000us",
        " 200000",
        "-200000",
        "2e5",
        "+200000",
        "30000001",
        "18446744073709551615",
        "18446744073709551616",
    ] {
        let why = read(refused).unwrap_err();
        assert!(
            why.starts_with("KESTRIKE_FIS_TIMEOUT_US: "),
            "{refused}: {why}"
        );
    }
    let instant = "KESTRIKE_CELL_INSTANT";
    let given = Given::launching(&var_of(&[(instant, "late"), (TIMEOUT, "200000")])).unwrap();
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
    let below = Given::launching(&var_of(&[(instant, "late"), (TIMEOUT, "199999")]));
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
    assert_eq!(
        Given::launching(&var_of(&[(instant, "late")])),
        Err(refused),
        "a start and its owner refuse late with no timeout"
    );
    let filling = Given::read(&var_of(&[(instant, "late"), (TIMEOUT, "soon")])).unwrap();
    assert_eq!(
        (filling.instant, filling.timeout_us),
        (Some(Instant::Late), None),
        "a command that launches no owner reads no timeout and refuses none"
    );
    let timed = Given::launching(&var_of(&[(TIMEOUT, "250000")])).unwrap();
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
    let carried = |given: &Given| super::commands::carried(&cycle.exercise, &digest, given, None);
    let (plain, sized) = (
        carried(&Given::default()).unwrap().0,
        carried(&given).unwrap().0,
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
        let carried = |given: &Given| super::commands::carried(&exercise, &digest, given, None);
        let fits = carried(&Given::default()).is_ok();
        (fits.then(|| carried(&given).err()).flatten()).map(|why| (keys, why))
    });
    let (keys, past) =
        past.expect("a key count whose pattern the pool holds and whose round passes it");
    assert!(
        past.starts_with("the sizing: ") && past.contains("pass the slot pool's"),
        "the told sum with the round passes the pool's bound: {past}"
    );
    // The start asks `ahead_of_launch` ahead of its launch, and the case of the gated commands holds that
    // order on the start. For the key count whose round passes the pool, that refusal is the sizing's.
    let exercise = Exercise {
        keys,
        ..cycle.exercise.clone()
    };
    assert_eq!(
        super::commands::ahead_of_launch(&exercise, &digest, &given),
        Err(past),
        "the start's refusal ahead of its launch is the sizing's"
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

#[test]
fn an_instant_of_the_delay_s_record_reads_to_the_microsecond_and_one_out_of_its_form_is_refused() {
    let second = 1_000_000;
    let read = [
        ("1970-01-01T00:00:00Z", 0),
        (STATED, STATED_US),
        ("2026-12-15T22:01:00.5Z", STATED_US + second / 2),
        ("2026-12-15T22:01:00.250Z", STATED_US + second / 4),
        ("2026-12-15T22:01:00.000001Z", STATED_US + 1),
        ("2026-12-15T22:01:00.123456789Z", STATED_US + 123_456),
        ("2026-12-15T22:01:00.000000999Z", STATED_US),
        ("2024-02-29T23:59:59Z", 1_709_251_199 * second),
        ("2000-02-29T12:00:00Z", 951_825_600 * second),
        ("2000-03-01T00:00:00Z", 951_868_800 * second),
        ("2100-02-28T12:00:00Z", 4_107_499_200 * second),
        ("2027-01-01T00:00:00Z", 1_798_761_600 * second),
    ];
    for (text, micros) in read {
        assert_eq!(instant_us(text), Some(micros), "{text}");
    }
    for refused in [
        "2026-12-15T22:01:00",
        "2026-12-15T22:01:00+00:00",
        "2026-12-15T22:01:00.5+01:00",
        "2026-12-15T22:01:00z",
        "2026-12-15 22:01:00Z",
        "2026-12-15T22:01Z",
        "2026-12-15T22:01:00.Z",
        "2026-12-15T22:01:00.1234567890Z",
        "2026-12-15T22:01:00,5Z",
        "2026-13-15T22:01:00Z",
        "2026-00-15T22:01:00Z",
        "2026-12-32T22:01:00Z",
        "2026-12-00T22:01:00Z",
        "2026-11-31T22:01:00Z",
        "2026-02-29T22:01:00Z",
        "2100-02-29T12:00:00Z",
        "2026-12-15T24:00:00Z",
        "2026-12-15T22:60:00Z",
        "2026-12-15T22:01:60Z",
        "1969-12-31T23:59:59Z",
        "26-12-15T22:01:00Z",
        "2026-12-15T22:01:00Z ",
        "+026-12-15T22:01:00Z",
        "",
    ] {
        assert_eq!(instant_us(refused), None, "{refused:?}");
    }
    for micros in [
        0,
        1,
        STATED_US + 999_999,
        951_782_400 * second - 1,
        4_107_542_400 * second,
    ] {
        assert_eq!(
            instant_us(&stamp(micros)),
            Some(micros),
            "{}",
            stamp(micros)
        );
    }
    assert_eq!(stamp(STATED_US), "2026-12-15T22:01:00.000000Z");
}

#[test]
fn the_delay_s_record_is_one_line_of_the_cell_s_form_and_any_other_text_is_refused() {
    let object = |start: Value, latency: Value, end: Value| {
        format!(
            "DELAY {}",
            json!({"start": start, "latency_ms": latency, "end": end})
        )
    };
    let later = "2026-12-15T22:02:30.250Z";
    let whole = object(STATED.into(), 300.into(), later.into());
    let delay = Delayed {
        start_us: STATED_US,
        end_us: STATED_US + 90_250_000,
        latency_ms: 300,
    };
    assert_eq!(Delayed::parse(&whole), Some(delay));
    assert_eq!(delay.quiet_us(), Some(STATED_US + 90_550_000));
    assert_eq!(
        Delayed::parse(&format!("\n{whole}\n\n")),
        Some(delay),
        "empty lines around the one line"
    );
    let spaced =
        format!("DELAY {{\"start\": \"{STATED}\", \"latency_ms\": 300, \"end\": \"{later}\"}}\n");
    assert_eq!(
        Delayed::parse(&spaced),
        Some(delay),
        "the line as the cell's act spaces it"
    );
    let at_once = Delayed::parse(&object(STATED.into(), 0.into(), STATED.into()));
    assert_eq!(
        at_once.map(|delay| (delay.end_us, delay.quiet_us())),
        Some((STATED_US, Some(STATED_US))),
        "an end equal to the start"
    );
    let fourth = format!(
        "DELAY {}",
        json!({"start": STATED, "latency_ms": 300, "end": later, "kind": "io2"})
    );
    let missing = format!("DELAY {}", json!({"start": STATED, "end": later}));
    for refused in [
        object(STATED_US.into(), 300.into(), later.into()),
        object(STATED.into(), 300.into(), (STATED_US + 1).into()),
        object(STATED.into(), "300".into(), later.into()),
        object(STATED.into(), 300.5.into(), later.into()),
        object(STATED.into(), (-300).into(), later.into()),
        object("2026-12-15T22:01:00+00:00".into(), 300.into(), later.into()),
        object(STATED.into(), 300.into(), "2026-12-15T22:02:30".into()),
        object(STATED.into(), 300.into(), "2026-12-15T25:02:30Z".into()),
        object(later.into(), 300.into(), STATED.into()),
        fourth,
        missing,
        format!("{whole}\n{whole}\n"),
        format!("{whole}\nRESULT {{}}\n"),
        format!(" {whole}"),
        whole.replacen("DELAY ", "DELAYED ", 1),
        whole.replacen("DELAY ", "", 1),
        "DELAY [1, 2, 3]".to_owned(),
        String::new(),
    ] {
        assert_eq!(Delayed::parse(&refused), None, "{refused:?}");
    }
    let overflowing = Delayed {
        latency_ms: u64::MAX / 1_000 + 1,
        ..delay
    };
    assert_eq!(overflowing.quiet_us(), None);
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), cycle.base());
    assert_eq!(Delayed::name(base), format!("cell-delay.{RUN}.{CYCLE}"));
    let absent = Delayed::read(dir, base).unwrap_err();
    assert!(absent.contains(&Delayed::name(base)), "{absent}");
    state::publish(dir, &Delayed::name(base), format!("{whole}\n").as_bytes()).unwrap();
    assert_eq!(Delayed::read(dir, base), Ok(delay));
    state::publish(dir, &Delayed::name(base), b"DELAY {}\n").unwrap();
    let refused = Delayed::read(dir, base).unwrap_err();
    assert!(refused.contains(&Delayed::name(base)), "{refused}");
}

const SESSION: u64 = (1 << 32) | 2;

/// The record of start 1's owner that answers ask `ask`: `outstanding` payload writes in the table, and `late`.
fn asked_record(ask: Option<u64>, outstanding: u64, late: Option<Late>) -> Record {
    let record = json!({
        "form": 2, "run": RUN, "cycle": CYCLE, "ordinal": 1,
        "instant": ASKED, "ask": ask, "session": SESSION,
        "outstanding": {
            "payload_writes": outstanding, "metadata_commands": 0, "table_commands": outstanding,
        },
        "journal": {"certified": 0, "persisted": 5, "head": 5},
        "tries": {
            "pool_gate": 0, "shard_gates": 0, "capture_owner": 0,
            "capture_lane": {
                "sample": 0, "continuation": 0, "certification": 0, "extension": 0, "placement": 0,
                "open": 0,
            },
        },
        "acked": 4, "owed": 4, "in_flight": null, "ranges": [], "unlisted_rise": 0,
        "reuse": null, "late": late,
    });
    serde_json::from_value(record).unwrap()
}

fn counted_late(writes: u64, reads: u64, window_closed: bool) -> Late {
    Late {
        timeout_us: TIMEOUT_US,
        writes,
        reads,
        others: 0,
        reports: writes + reads,
        window_closed,
    }
}

/// A stand-in for the owner of start 1. Each turn answers an ask that stands unanswered with a record of the
/// next count of `outstanding`, and of the last one again once the others are spent; with no count it answers
/// nothing. `alone` names the one count of the record's three that takes the scripted count: 0 for the payload
/// writes, 1 for the metadata commands, 2 for the command table's commands.
struct Answering<'o> {
    dir: &'o Path,
    outstanding: RefCell<VecDeque<u64>>,
    answered: Cell<u64>,
    alone: Cell<Option<usize>>,
    /// Whether each record counts one act more owed than acknowledged.
    overdrawn: Cell<bool>,
}

impl<'o> Answering<'o> {
    fn of(dir: &'o Path, outstanding: &[u64]) -> Self {
        Self {
            dir,
            outstanding: RefCell::new(outstanding.iter().copied().collect()),
            answered: Cell::new(0),
            alone: Cell::new(None),
            overdrawn: Cell::new(false),
        }
    }

    fn turn(&self) {
        let Some(text) = state::read(self.dir, &record_name("ask", 1)).unwrap() else {
            return;
        };
        let ask: Value = serde_json::from_str(text.trim_end()).unwrap();
        let number = ask["ask"].as_u64().unwrap();
        if number <= self.answered.get() {
            return;
        }
        let mut outstanding = self.outstanding.borrow_mut();
        let left = match outstanding.len() {
            0 => return,
            1 => outstanding[0],
            _ => outstanding.pop_front().expect("a scripted count"),
        };
        let mut record = asked_record(Some(number), left, Some(counted_late(1, 1, false)));
        if self.overdrawn.get() {
            record.owed = record.acked + 1;
        }
        if let Some(alone) = self.alone.get() {
            let mut counts = [0; 3];
            counts[alone] = left;
            record.outstanding.payload_writes = counts[0];
            record.outstanding.metadata_commands = counts[1];
            record.outstanding.table_commands = counts[2];
        }
        let name = record_name("instant", 1);
        state::publish(self.dir, &name, line(&record).as_bytes()).unwrap();
        self.answered.set(number);
    }
}

/// What a scripted command noted: its exit, its lines, each pause with the count of asks answered by then, and
/// how often it read the wall clock.
struct Waited {
    exit: i32,
    out: String,
    pauses: Vec<(Duration, u64)>,
    walls: u64,
}

/// `scripted` runs `command` over a wall clock that reads each of `walls` once and the last of them from then
/// on, a cell clock that moves `step_us` a reading, and `owner`, which takes a turn at each reading of that
/// clock.
fn scripted(
    owner: &Answering<'_>,
    walls: &[u64],
    step_us: u64,
    command: impl FnOnce(&mut Waiting<'_>, &mut Vec<u8>) -> i32,
) -> Waited {
    let (read, ticks) = (Cell::new(0usize), Cell::new(0u64));
    let mut wall = || {
        let at = read.replace(read.get() + 1);
        walls.get(at).or(walls.last()).copied()
    };
    let mut clock = || {
        owner.turn();
        ticks.set(ticks.get() + step_us);
        Some(ticks.get())
    };
    let pauses = RefCell::new(Vec::new());
    let mut pause = |pace: Duration| pauses.borrow_mut().push((pace, owner.answered.get()));
    let mut out = Vec::new();
    let mut waiting = Waiting {
        wall: &mut wall,
        clock: &mut clock,
        pause: &mut pause,
    };
    let exit = command(&mut waiting, &mut out);
    Waited {
        exit,
        out: String::from_utf8(out).unwrap(),
        pauses: pauses.into_inner(),
        walls: read.get() as u64,
    }
}

const MS: Duration = Duration::from_millis(1);

/// The open record of start `ordinal` as its owner's command writes it behind an accepted open, under `session`:
/// `settle` takes an owner's record under the session of that open alone.
fn opened(cycle: &Cycle, ordinal: u64, session: u64) {
    use super::super::cell::exercise::open_record;
    use super::super::cell::owner::OpenRecord;
    let opened = OpenRecord {
        open: Opened::Cold,
        reason_code: "Open".to_owned(),
        reason: None,
        stop: None,
        generation: Some(session >> 32),
        session: Some(session),
        owner_file: false,
        fallback: false,
        unproven: false,
        cut: None,
    };
    let open = open_record(cycle.base(), ordinal, &opened);
    state::publish(cycle.dir(), &record_name("open", ordinal), open.as_bytes()).unwrap();
}

#[test]
fn settle_settled_waits_for_the_delay_s_end_and_for_a_record_with_no_command_outstanding() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), cycle.base());
    cycle.started(1, &late(TIMEOUT_US));
    opened(&cycle, 1, SESSION);
    let end_us = STATED_US + 2_000_000;
    delayed(dir, &Delayed::name(base), (STATED_US, end_us), 300);
    let owner = Answering::of(dir, &[3, 1, 0]);
    let walls = [STATED_US, end_us - 1, end_us];
    let waited = scripted(&owner, &walls, 1_000, |waiting, out| {
        settling(base, own_euid(), Form::Settled, waiting, out)
    });
    assert_eq!(waited.exit, 0, "{}", waited.out);
    assert_eq!(
        waited.pauses,
        [
            (10 * MS, 0),
            (Duration::from_micros(1), 0),
            (10 * MS, 1),
            (100 * MS, 1),
            (10 * MS, 2),
            (100 * MS, 2),
            (10 * MS, 3)
        ],
        "no ask ahead of the delay's end, one microsecond short of it included, and then an ask at most \
         every 100 ms while a command is outstanding, each with one pause of 10 ms for its answer"
    );
    assert_eq!(
        waited.walls, 3,
        "the wall clock is read until it reaches the end"
    );
    let record = Record::read(dir, base, 1).unwrap().unwrap();
    assert_eq!((record.ask, record.outstanding.total()), (Some(3), 0));
    assert_eq!(
        waited.out,
        format!("\nSETTLED {}\n", line(&record).trim_end())
    );
    let settled: Settled = recorded(dir, "settle", 1, base).unwrap().unwrap();
    assert_eq!((settled.settle, settled.ask), (Form::Settled, 3));
}

#[test]
fn settle_settled_waits_on_each_count_of_the_record_that_stands_outstanding_alone() {
    for alone in [0, 1, 2] {
        let cycle = Cycle::new();
        let (dir, base) = (cycle.dir(), cycle.base());
        cycle.started(1, &late(TIMEOUT_US));
        opened(&cycle, 1, SESSION);
        let end_us = STATED_US + 2_000_000;
        delayed(dir, &Delayed::name(base), (STATED_US, end_us), 300);
        let owner = Answering::of(dir, &[2, 0]);
        owner.alone.set(Some(alone));
        let waited = scripted(&owner, &[end_us], 1_000, |waiting, out| {
            settling(base, own_euid(), Form::Settled, waiting, out)
        });
        let record = Record::read(dir, base, 1).unwrap().unwrap();
        assert_eq!(
            (waited.exit, waited.pauses, record.ask),
            (0, vec![(10 * MS, 1), (100 * MS, 1), (10 * MS, 2)], Some(2)),
            "a record with count {alone} outstanding alone is asked for again"
        );
    }
}

#[test]
fn settle_settled_exits_1_at_its_limit_and_2_where_the_cycle_or_the_delay_s_record_is_refused() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), cycle.base());
    let settle = |owner: &Answering<'_>, walls: &[u64], step_us: u64| {
        let waited = scripted(owner, walls, step_us, |waiting, out| {
            settling(base, own_euid(), Form::Settled, waiting, out)
        });
        let record: Option<Settled> = recorded(dir, "settle", 1, base).unwrap();
        (waited.exit, waited.out, owner.answered.get(), record)
    };
    let (name, end_us) = (Delayed::name(base), STATED_US + 2_000_000);
    let idle = Answering::of(dir, &[0]);
    // The form `killed` reads no delay and asks at once, so its refusal stands on the armed record alone.
    let asked = |owner: &Answering<'_>| {
        let waited = scripted(owner, &[], 1_000, |waiting, out| {
            settling(base, own_euid(), Form::Killed, waiting, out)
        });
        let record: Option<Settled> = recorded(dir, "settle", 1, base).unwrap();
        (waited.exit, waited.out, owner.answered.get(), record)
    };
    cycle.started(1, &Given::default());
    delayed(dir, &name, (STATED_US, end_us), 300);
    assert_eq!(
        settle(&idle, &[end_us], 1_000),
        (2, String::new(), 0, None),
        "a start that was armed with no instant"
    );
    assert_eq!(
        asked(&idle),
        (2, String::new(), 0, None),
        "a start that was armed with no instant, in the form killed"
    );
    let streaming = Given {
        instant: Some(Instant::Streaming),
        ..Given::default()
    };
    // A start keeps the record it lodged on its instant, so the case takes the record of no instant away ahead
    // of the armed record of `streaming`.
    super::crash_tests::unworded(dir, 1);
    cycle.started(1, &streaming);
    assert_eq!(
        settle(&idle, &[end_us], 1_000),
        (2, String::new(), 0, None),
        "a start that was armed with another instant than late"
    );
    assert_eq!(
        asked(&idle),
        (2, String::new(), 0, None),
        "a start that was armed with another instant than late, in the form killed"
    );
    // A start keeps the armed record it lodged, so the case takes the record of `streaming` away ahead of the
    // one of `late`.
    std::fs::remove_file(dir.join(record_name("armed", 1))).unwrap();
    cycle.started(1, &late(TIMEOUT_US));
    opened(&cycle, 1, SESSION);
    std::fs::remove_file(dir.join(&name)).unwrap();
    assert_eq!(
        settle(&idle, &[end_us], 1_000),
        (2, String::new(), 0, None),
        "no record of the delay"
    );
    state::publish(
        dir,
        &name,
        b"DELAY {\"start\": 1, \"latency_ms\": 300, \"end\": 2}\n",
    )
    .unwrap();
    assert_eq!(
        settle(&idle, &[end_us], 1_000),
        (2, String::new(), 0, None),
        "a record whose instants are numbers"
    );
    delayed(dir, &name, (STATED_US, end_us), 300);
    let step_us = 20_000_000;
    assert_eq!(
        settle(&idle, &[end_us - 1], step_us),
        (1, String::new(), 0, None),
        "the wall clock stays one microsecond short of the delay's end until the limit: no ask is made"
    );
    let busy = Answering::of(dir, &[2]);
    let (exit, out, answered, record) = settle(&busy, &[end_us], step_us);
    assert_eq!(
        (exit, out.as_str(), record),
        (1, "", None),
        "a command that stays outstanding at the limit"
    );
    assert!(answered >= 2, "the owner was asked again: {answered}");
    assert_eq!(settle(&Answering::of(dir, &[]), &[end_us], step_us).0, 1);
}

/// After `n` pauses, the cell clock reads `clocks[n]` if present. It repeats the final entry after exhaustion
/// and returns `None` for an empty `clocks` slice.
fn paced(
    owner: &Answering<'_>,
    walls: &[u64],
    clocks: &[Option<u64>],
    command: impl FnOnce(&mut Waiting<'_>, &mut Vec<u8>) -> i32,
) -> Waited {
    let paused = Cell::new(0usize);
    scripted(owner, walls, 0, |waiting, out| {
        let mut clock = || {
            (waiting.clock)();
            clocks
                .get(paused.get())
                .or(clocks.last())
                .copied()
                .flatten()
        };
        let mut pause = |pace: Duration| {
            (waiting.pause)(pace);
            paused.set(paused.get() + 1);
        };
        let mut waiting = Waiting {
            wall: &mut *waiting.wall,
            clock: &mut clock,
            pause: &mut pause,
        };
        command(&mut waiting, out)
    })
}

fn paces(waited: &Waited) -> Vec<Duration> {
    waited.pauses.iter().map(|(pace, _)| *pace).collect()
}

/// A command whose first cell clock reading is 1,000 has its limit 160 s later.
const LIMIT_US: u64 = 160_001_000;

#[test]
fn settle_settled_asks_at_the_delay_s_end_only_while_the_cell_s_clock_reads_inside_its_limit() {
    let rows = [
        (Some(LIMIT_US - 1), true),
        (Some(LIMIT_US), false),
        (Some(LIMIT_US + 1), false),
        (None, false),
    ];
    for (behind, asks) in rows {
        let cycle = Cycle::new();
        let (dir, base) = (cycle.dir(), cycle.base());
        assert_eq!(base.limit_s, 160);
        cycle.started(1, &late(TIMEOUT_US));
        opened(&cycle, 1, SESSION);
        let end_us = STATED_US + 2_000_000;
        delayed(dir, &Delayed::name(base), (STATED_US, end_us), 300);
        let owner = Answering::of(dir, &[0]);
        let clocks = [Some(1_000), behind];
        let waited = paced(&owner, &[end_us - 1, end_us], &clocks, |waiting, out| {
            settling(base, own_euid(), Form::Settled, waiting, out)
        });
        let asked = dir.join(record_name("ask", 1)).exists();
        let settled = Settled::read(dir, base, 1).unwrap().is_some();
        assert_eq!(
            (waited.exit, waited.out.contains("SETTLED"), settled),
            (i32::from(!asks), asks, asks),
            "the pause ahead of the wall reading at the delay's end moves the cell's clock to {behind:?}: {}",
            waited.out
        );
        assert_eq!(
            (asked, owner.answered.get(), waited.walls),
            (asks, u64::from(asks), 2),
            "the cell's clock reads {behind:?}: an ask is placed only inside the limit of {LIMIT_US}"
        );
        let wait = asks.then_some(10 * MS);
        let expected: Vec<Duration> = [Duration::from_micros(1)].into_iter().chain(wait).collect();
        assert_eq!(
            paces(&waited),
            expected,
            "the cell's clock reads {behind:?}"
        );
    }
}

#[test]
fn settle_settled_waits_no_longer_than_the_time_left_behind_a_busy_answer_and_asks_no_more_at_its_limit()
 {
    let left = 40 * MS;
    for behind in [LIMIT_US, LIMIT_US + 1] {
        let cycle = Cycle::new();
        let (dir, base) = (cycle.dir(), cycle.base());
        assert_eq!(base.limit_s, 160);
        cycle.started(1, &late(TIMEOUT_US));
        opened(&cycle, 1, SESSION);
        let end_us = STATED_US + 2_000_000;
        delayed(dir, &Delayed::name(base), (STATED_US, end_us), 300);
        let owner = Answering::of(dir, &[2]);
        let clocks = [Some(1_000), Some(LIMIT_US - 40_000), Some(behind)];
        let waited = paced(&owner, &[end_us], &clocks, |waiting, out| {
            settling(base, own_euid(), Form::Settled, waiting, out)
        });
        let record = Record::read(dir, base, 1).unwrap().unwrap();
        assert_eq!(
            (record.ask, record.outstanding.total()),
            (Some(1), 4),
            "the owner's one answer names 4 commands outstanding"
        );
        assert_eq!(
            paces(&waited),
            [10 * MS, left],
            "the wait behind the busy answer is the 40 ms left to the limit, which is shorter than 100 ms"
        );
        let settled = Settled::read(dir, base, 1).unwrap().is_some();
        assert_eq!(
            (waited.exit, waited.out.as_str(), settled),
            (1, "", false),
            "the cell's clock reads {behind} behind that wait, and the limit is {LIMIT_US}"
        );
        let ask = state::read(dir, &record_name("ask", 1)).unwrap().unwrap();
        let ask: Value = serde_json::from_str(ask.trim_end()).unwrap();
        assert_eq!(
            (ask["ask"].as_u64(), owner.answered.get()),
            (Some(1), 1),
            "the ask that stands is the one placed ahead of the limit, and the owner answered it alone"
        );
    }
}

#[test]
fn settle_killed_takes_the_record_of_one_ask_and_waits_for_no_terminal() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), cycle.base());
    cycle.started(1, &late(TIMEOUT_US));
    opened(&cycle, 1, SESSION);
    // The delay's record stands while the delay runs, with an end that the wall clock has not reached: the form
    // `killed` reads neither, so its one ask lands inside the delay.
    delayed(
        dir,
        &Delayed::name(base),
        (STATED_US, STATED_US + 2_000_000),
        300,
    );
    let owner = Answering::of(dir, &[5]);
    let waited = scripted(&owner, &[STATED_US], 1_000, |waiting, out| {
        settling(base, own_euid(), Form::Killed, waiting, out)
    });
    assert_eq!(
        (waited.exit, &waited.pauses[..], waited.walls),
        (0, &[(10 * MS, 1)][..], 0),
        "it reads no delay and no wall clock beside a delay's record whose end lies ahead, and waits for no \
         terminal: its one pause is the wait for its ask's answer"
    );
    let record = Record::read(dir, base, 1).unwrap().unwrap();
    assert_eq!(
        waited.out,
        format!("\nASKED {}\n", line(&record).trim_end())
    );
    assert_eq!(
        (record.ask, record.outstanding.total(), owner.answered.get()),
        (Some(1), 10, 1),
        "one ask, whatever the record names outstanding"
    );
    let settled: Settled = recorded(dir, "settle", 1, base).unwrap().unwrap();
    assert_eq!((settled.settle, settled.ask), (Form::Killed, 1));
    let read = |word: &str| Form::read(&var_of(&[("KESTRIKE_CELL_SETTLE", word)]));
    assert_eq!(read("settled"), Ok(Form::Settled));
    assert_eq!(read("killed"), Ok(Form::Killed));
    for refused in ["", "Settled", "kill", "late"] {
        assert_eq!(
            read(refused),
            Err("KESTRIKE_CELL_SETTLE".to_owned()),
            "{refused:?}"
        );
    }
    assert_eq!(
        Form::read(&var_of(&[])),
        Err("KESTRIKE_CELL_SETTLE is not set".to_owned()),
        "an unset variable is told as the cell's reader tells one"
    );
}

#[test]
fn settle_in_either_form_refuses_a_record_of_another_session_and_one_with_more_acts_owed_than_acknowledged()
 {
    use super::super::cell::exercise::open_record;
    use super::super::cell::owner::OpenRecord;
    // The open record of start 1 names the session of the owner's record, or the next one; the owner's record
    // counts as many acts owed as acknowledged, or one more.
    let variants = [(true, false), (false, true), (false, false)];
    for (form, tag) in [(Form::Settled, "SETTLED"), (Form::Killed, "ASKED")] {
        for (foreign, overdrawn) in variants {
            let cycle = Cycle::new();
            let (dir, base) = (cycle.dir(), cycle.base());
            cycle.started(1, &late(TIMEOUT_US));
            let end_us = STATED_US + 2_000_000;
            delayed(dir, &Delayed::name(base), (STATED_US, end_us), 300);
            let opened = OpenRecord {
                open: Opened::Cold,
                reason_code: "Open".to_owned(),
                reason: None,
                stop: None,
                generation: Some(SESSION >> 32),
                session: Some(SESSION + u64::from(foreign)),
                owner_file: false,
                fallback: false,
                unproven: false,
                cut: None,
            };
            let open = open_record(base, 1, &opened);
            state::publish(dir, &record_name("open", 1), open.as_bytes()).unwrap();
            let owner = Answering::of(dir, &[0]);
            owner.overdrawn.set(overdrawn);
            let waited = scripted(&owner, &[end_us], 1_000, |waiting, out| {
                settling(base, own_euid(), form, waiting, out)
            });
            let settled = Settled::read(dir, base, 1).unwrap();
            let agrees = !foreign && !overdrawn;
            assert_eq!(
                (waited.exit, settled.is_some(), waited.out.contains(tag)),
                (i32::from(!agrees), agrees, agrees),
                "{form:?}, another session {foreign}, overdrawn {overdrawn}: {}",
                waited.out
            );
            let read = Record::read(dir, base, 1);
            let refused = "counts more owed acts than acknowledged ones";
            assert_eq!(
                read.as_ref().is_err_and(|why| why.contains(refused)),
                overdrawn,
                "the read of the owner's record refuses the overdrawn one alone, {form:?}, another session \
                 {foreign}: {read:?}"
            );
        }
    }
}

/// `uncounted` answers the pending ask for start 1 with `record.late` set to `None`.
fn uncounted(dir: &Path) {
    let Some(text) = state::read(dir, &record_name("ask", 1)).unwrap() else {
        return;
    };
    let ask: Value = serde_json::from_str(text.trim_end()).unwrap();
    let record = asked_record(ask["ask"].as_u64(), 0, None);
    let name = record_name("instant", 1);
    state::publish(dir, &name, line(&record).as_bytes()).unwrap();
}

#[test]
fn settle_in_either_form_refuses_a_record_that_holds_no_counts_of_late() {
    for (form, tag) in [(Form::Settled, "SETTLED"), (Form::Killed, "ASKED")] {
        for counted in [true, false] {
            let cycle = Cycle::new();
            let (dir, base) = (cycle.dir(), cycle.base());
            cycle.started(1, &late(TIMEOUT_US));
            opened(&cycle, 1, SESSION);
            let end_us = STATED_US + 2_000_000;
            delayed(dir, &Delayed::name(base), (STATED_US, end_us), 300);
            // `Answering` supplies the answer with `late` counts; `uncounted` supplies the answer with
            // `record.late` set to `None`.
            let answers: &[u64] = if counted { &[0] } else { &[] };
            let owner = Answering::of(dir, answers);
            let waited = scripted(&owner, &[end_us], 1_000, |waiting, out| {
                let mut clock = || {
                    if !counted {
                        uncounted(dir);
                    }
                    (waiting.clock)()
                };
                let mut waiting = Waiting {
                    wall: &mut *waiting.wall,
                    clock: &mut clock,
                    pause: &mut *waiting.pause,
                };
                settling(base, own_euid(), form, &mut waiting, out)
            });
            let record = Record::read(dir, base, 1).unwrap().unwrap();
            let stated = (record.ask, record.session, record.outstanding.total());
            assert_eq!(
                (stated, (record.acked, record.owed), record.late.is_some()),
                ((Some(1), SESSION, 0), (4, 4), counted),
                "{form:?}: the record answers the one ask under the open record's session, names no command \
                 outstanding and counts each acknowledged act as owed"
            );
            let paces: Vec<Duration> = waited.pauses.iter().map(|(pace, _)| *pace).collect();
            assert_eq!(
                paces,
                [10 * MS],
                "{form:?}: settle ends behind its one wait for the answer"
            );
            let settled = Settled::read(dir, base, 1).unwrap();
            assert_eq!(
                (waited.exit, settled.is_some(), waited.out.contains(tag)),
                (i32::from(!counted), counted, counted),
                "{form:?}, counts of late {counted}: {}",
                waited.out
            );
        }
    }
}

/// Answers the pending ask for start 1 with a record that keeps the counts of `late`, names no command
/// outstanding and states `ranges` and `unlisted_rise`.
fn answered_with(dir: &Path, ranges: &[[u64; 2]], unlisted_rise: u64) {
    let Some(text) = state::read(dir, &record_name("ask", 1)).unwrap() else {
        return;
    };
    let ask: Value = serde_json::from_str(text.trim_end()).unwrap();
    let mut record = asked_record(ask["ask"].as_u64(), 0, Some(counted_late(1, 1, false)));
    (record.ranges, record.unlisted_rise) = (ranges.to_vec(), unlisted_rise);
    let name = record_name("instant", 1);
    state::publish(dir, &name, line(&record).as_bytes()).unwrap();
}

#[test]
fn settle_in_either_form_refuses_a_late_record_that_names_a_range_and_takes_one_that_states_an_unlisted_rise()
 {
    for (form, tag) in [(Form::Settled, "SETTLED"), (Form::Killed, "ASKED")] {
        // A range is a claim of a watch armed with a held instant, which `check` refuses of a start armed
        // with `late`; an unlisted rise is read by no rule of `check`.
        let rows: [(&[[u64; 2]], u64, bool); 2] = [(&[[0, 4096]], 0, false), (&[], 3, true)];
        for (ranges, unlisted_rise, taken) in rows {
            let cycle = Cycle::new();
            let (dir, base) = (cycle.dir(), cycle.base());
            cycle.started(1, &late(TIMEOUT_US));
            opened(&cycle, 1, SESSION);
            let end_us = STATED_US + 2_000_000;
            delayed(dir, &Delayed::name(base), (STATED_US, end_us), 300);
            let owner = Answering::of(dir, &[]);
            let waited = scripted(&owner, &[end_us], 1_000, |waiting, out| {
                let mut clock = || {
                    answered_with(dir, ranges, unlisted_rise);
                    (waiting.clock)()
                };
                let mut waiting = Waiting {
                    wall: &mut *waiting.wall,
                    clock: &mut clock,
                    pause: &mut *waiting.pause,
                };
                settling(base, own_euid(), form, &mut waiting, out)
            });
            let record = Record::read(dir, base, 1).unwrap().unwrap();
            assert_eq!(
                (
                    record.ask,
                    record.late.is_some(),
                    record.ranges.len(),
                    record.unlisted_rise
                ),
                (Some(1), true, ranges.len(), unlisted_rise),
                "{form:?}: the record answers the one ask with its counts of late"
            );
            let settled = Settled::read(dir, base, 1).unwrap();
            assert_eq!(
                (waited.exit, settled.is_some(), waited.out.contains(tag)),
                (i32::from(!taken), taken, taken),
                "{form:?}, {} ranges and an unlisted rise of {unlisted_rise}: {}",
                ranges.len(),
                waited.out
            );
        }
    }
}

#[test]
fn quiet_returns_only_behind_the_delay_s_end_plus_its_latency_and_makes_no_ask() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), cycle.base());
    cycle.started(1, &late(TIMEOUT_US));
    let (name, end_us) = (Delayed::name(base), STATED_US + 2_000_000);
    let quiet_us = end_us + 300_000;
    let owner = Answering::of(dir, &[0]);
    let quiet = |walls: &[u64], step_us: u64| {
        let waited = scripted(&owner, walls, step_us, |waiting, out| {
            quieting(base, own_euid(), waiting, out)
        });
        (waited.exit, waited.out, waited.pauses)
    };
    assert_eq!(quiet(&[quiet_us], 1_000).0, 2, "no record of the delay");
    state::publish(dir, &name, b"DELAY {}\n").unwrap();
    assert_eq!(quiet(&[quiet_us], 1_000).0, 2, "a refused record");
    delayed(dir, &name, (STATED_US, end_us), 300);
    let (exit, out, pauses) = quiet(&[end_us, quiet_us - 1, quiet_us], 1_000);
    let line = json!({"end_us": end_us, "latency_ms": 300, "at_us": quiet_us});
    assert_eq!((exit, out), (0, format!("\nQUIET {line}\n")));
    assert_eq!(
        pauses,
        [(10 * MS, 0), (Duration::from_micros(1), 0)],
        "at the delay's end, and one microsecond short of its end plus its latency, it still waits"
    );
    assert_eq!(
        quiet(&[quiet_us + 7], 1_000).0,
        0,
        "behind the awaited reading"
    );
    let (exit, out, pauses) = quiet(&[quiet_us - 1], 20_000_000);
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "the awaited reading lies behind the command's limit"
    );
    let short = (Duration::from_micros(1), 0);
    assert!(!pauses.is_empty() && pauses.iter().all(|pause| *pause == short));
    assert_eq!(quiet(&[], 1_000).0, 1, "an unreadable wall clock");
    assert!(
        !dir.join(record_name("ask", 1)).exists(),
        "quiet places no ask for the owner's record"
    );
    // The clock the commands hold against the delay's instants reads microseconds since the Unix epoch.
    let system = || {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        u64::try_from(since.unwrap().as_micros()).unwrap()
    };
    let (before, read, behind) = (system(), wall_us(), system());
    assert!(
        before <= read && read <= behind,
        "the wall clock reads {read} between {before} and {behind}"
    );
}

#[test]
fn quiet_takes_a_wall_reading_at_the_awaited_instant_only_while_the_cell_s_clock_reads_inside_its_limit()
 {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), cycle.base());
    assert_eq!(base.limit_s, 160);
    cycle.started(1, &late(TIMEOUT_US));
    let end_us = STATED_US + 2_000_000;
    let quiet_us = end_us + 300_000;
    delayed(dir, &Delayed::name(base), (STATED_US, end_us), 300);
    let owner = Answering::of(dir, &[]);
    let line = json!({"end_us": end_us, "latency_ms": 300, "at_us": quiet_us});
    let rows = [
        (Some(LIMIT_US - 1), 0, format!("\nQUIET {line}\n")),
        (Some(LIMIT_US), 1, String::new()),
        (Some(LIMIT_US + 1), 1, String::new()),
        (None, 1, String::new()),
    ];
    for (behind, exit, out) in rows {
        let clocks = [Some(1_000), behind];
        let waited = paced(
            &owner,
            &[quiet_us - 1, quiet_us],
            &clocks,
            |waiting, out| quieting(base, own_euid(), waiting, out),
        );
        let paced = paces(&waited);
        assert_eq!(
            (waited.exit, waited.out, waited.walls),
            (exit, out, 2),
            "the pause ahead of the wall reading at the awaited instant moves the cell's clock to \
             {behind:?}, and the limit is {LIMIT_US}"
        );
        assert_eq!(paced, [Duration::from_micros(1)], "{behind:?}");
    }
    let clocks = [Some(1_000), Some(LIMIT_US - 3), Some(LIMIT_US)];
    let waited = paced(&owner, &[quiet_us - 2_000_000], &clocks, |waiting, out| {
        quieting(base, own_euid(), waiting, out)
    });
    assert_eq!(
        (waited.exit, waited.out.as_str(), paces(&waited)),
        (1, "", vec![10 * MS, Duration::from_micros(3)]),
        "with the wall clock 2 s short, a pause lasts 10 ms at most and no longer than the 3 us left to \
         the limit"
    );
}

/// `displaced` moves the state directory at `dir` aside and puts an empty directory of mode 0700 in its place.
/// It returns where the cycle's own directory then stands.
fn displaced(dir: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let moved = dir.with_extension("moved");
    std::fs::rename(dir, &moved).unwrap();
    std::fs::create_dir(dir).unwrap();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    moved
}

/// `displacing` runs `command` as [`scripted`] does, over a cell clock whose first reading calls `displace`
/// ahead of the owner's turn.
fn displacing(
    owner: &Answering<'_>,
    wall: u64,
    displace: impl FnOnce(),
    command: impl FnOnce(&mut Waiting<'_>, &mut Vec<u8>) -> i32,
) -> Waited {
    let mut displace = Some(displace);
    scripted(owner, &[wall], 100_000, |waiting, out| {
        let mut clock = || {
            if let Some(displace) = displace.take() {
                displace();
            }
            (waiting.clock)()
        };
        let mut waiting = Waiting {
            wall: &mut *waiting.wall,
            clock: &mut clock,
            pause: &mut *waiting.pause,
        };
        command(&mut waiting, out)
    })
}

#[test]
fn settle_reads_and_writes_in_the_directory_it_took_first_where_the_path_names_another_behind_its_first_reads()
 {
    for (form, tag) in [(Form::Settled, "SETTLED"), (Form::Killed, "ASKED")] {
        let cycle = Cycle::new();
        let (dir, base) = (cycle.dir(), cycle.base());
        cycle.started(1, &late(TIMEOUT_US));
        opened(&cycle, 1, SESSION);
        let end_us = STATED_US + 2_000_000;
        delayed(dir, &Delayed::name(base), (STATED_US, end_us), 300);
        // `settle` reads the cell's clock first for its limit, behind its reads of the armed record, the delay's
        // record and the open record and ahead of its ask. There the cycle's directory moves aside and an empty
        // one takes the path; the owner's stand-in answers in the cycle's own directory.
        let moved = dir.with_extension("moved");
        let owner = Answering::of(&moved, &[0]);
        let displace = || assert_eq!(displaced(dir), moved);
        let waited = displacing(&owner, end_us, displace, |waiting, out| {
            settling(base, own_euid(), form, waiting, out)
        });
        let settled = Settled::read(&moved, base, 1).unwrap();
        let asked = moved.join(record_name("ask", 1)).exists();
        let stray: Vec<_> = std::fs::read_dir(dir).unwrap().collect();
        assert_eq!(
            (waited.exit, waited.out.contains(tag), owner.answered.get()),
            (0, true, 1),
            "{form:?}: the ask is placed and its answer read in the directory settle took first: {}",
            waited.out
        );
        assert_eq!(
            (settled.map(|settled| settled.settle), asked, stray.len()),
            (Some(form), true, 0),
            "{form:?}: the settle record stands beside the records it was read from, and the directory \
             that took the path's place holds no entry: {stray:?}"
        );
        std::fs::remove_dir(dir).unwrap();
        std::fs::rename(&moved, dir).unwrap();
    }
}

#[test]
fn quiet_reads_the_delay_s_record_of_the_directory_it_took_where_the_path_names_another_behind_its_hold()
 {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), cycle.base());
    cycle.started(1, &late(TIMEOUT_US));
    let (name, end_us) = (Delayed::name(base), STATED_US + 2_000_000);
    let quiet_us = end_us + 300_000;
    delayed(dir, &name, (STATED_US, end_us), 300);
    // `quiet` reads the cell's clock for its limit behind its hold of the state directory and ahead of its read
    // of the delay's record. There the cycle's directory moves aside, and the one that takes the path holds a
    // delay's record with a later end and a longer latency, which the wall clock of the case never reaches.
    let moved = dir.with_extension("moved");
    let owner = Answering::of(&moved, &[]);
    let displace = || {
        assert_eq!(displaced(dir), moved);
        delayed(dir, &name, (STATED_US, end_us + 5_000_000), 700);
    };
    let waited = displacing(&owner, quiet_us, displace, |waiting, out| {
        quieting(base, own_euid(), waiting, out)
    });
    let line = json!({"end_us": end_us, "latency_ms": 300, "at_us": quiet_us});
    assert_eq!(
        (waited.exit, waited.out),
        (0, format!("\nQUIET {line}\n")),
        "quiet waits for the end and the latency of the record in the directory it took"
    );
    // The directory that took the path holds the delay's record the case put there and no entry of `quiet`.
    std::fs::remove_file(dir.join(&name)).unwrap();
    std::fs::remove_dir(dir).expect("quiet left no entry in the directory that took the path");
    std::fs::rename(&moved, dir).unwrap();
}

/// The replacement identity preserves the fixture's run and cycle and states `namespace`, `serial` and `bytes`.
fn identified(cycle: &Cycle, (namespace, serial): (&str, &str), bytes: u64) {
    use super::super::cell::record::{IDENTITY, identity};
    let stated = super::super::cell::inputs::Base {
        bytes,
        ..cycle.base().clone()
    };
    let record = identity(&stated, serial, namespace);
    state::publish(cycle.dir(), IDENTITY, record.as_bytes()).unwrap();
}

#[test]
fn settle_in_either_form_and_quiet_exit_2_ahead_of_any_write_over_an_identity_record_of_another_device_or_byte_count()
 {
    let (device, bytes) = ("nvme1n1", 1_u64 << 30);
    // The serial that the directory's mappings record names, and the serial of another volume.
    let serial = crate::bind::mappings_tests::sample(None)
        .nvme
        .unwrap()
        .serial;
    let other = "vol0fedcba9876543210";
    assert_ne!(serial, other);
    // A boot can give the volume another kernel name than its identity record holds, so the record's own
    // namespace is taken and the serial holds the device: `quiet` of the form `killed` runs behind that boot.
    let identities = [
        ((device, serial.as_str()), bytes, true),
        (("nvme2n1", serial.as_str()), bytes, true),
        ((device, other), bytes, false),
        ((device, serial.as_str()), 2 * bytes, false),
    ];
    let commands = [
        ("SETTLED", Some(Form::Settled)),
        ("ASKED", Some(Form::Killed)),
        ("QUIET", None),
    ];
    for (named, count, same) in identities {
        for (tag, form) in commands {
            let cycle = Cycle::new();
            let (dir, base) = (cycle.dir(), cycle.base());
            assert_eq!(
                (base.device.as_path(), base.bytes),
                (Path::new("/dev/nvme1n1"), bytes),
                "the device and the byte count that the cycle's commands name"
            );
            assert_eq!(
                super::super::cell::binding::exercise_serial(dir),
                Ok(Some(serial.clone())),
                "premise: the directory's mappings record names the cycle's serial"
            );
            cycle.started(1, &late(TIMEOUT_US));
            opened(&cycle, 1, SESSION);
            let end_us = STATED_US + 2_000_000;
            delayed(dir, &Delayed::name(base), (STATED_US, end_us), 300);
            identified(&cycle, named, count);
            let entries = || {
                let names = std::fs::read_dir(dir).unwrap();
                let names = names.map(|entry| entry.unwrap().file_name());
                names.collect::<std::collections::BTreeSet<_>>()
            };
            let before = entries();
            let owner = Answering::of(dir, &[0]);
            // The scripted wall clock reads the instant `quiet` awaits: `end_us` plus 300 ms of latency.
            let waited = scripted(
                &owner,
                &[end_us + 300_000],
                1_000,
                |waiting, out| match form {
                    Some(form) => settling(base, own_euid(), form, waiting, out),
                    None => quieting(base, own_euid(), waiting, out),
                },
            );
            let lodged = ["ask", "settle"].map(|kind| dir.join(record_name(kind, 1)).exists());
            let (namespace, serial) = named;
            let stated =
                format!("{tag} over the identity of {namespace}, {serial} and {count} bytes");
            if same {
                assert_eq!(
                    (waited.exit, waited.out.starts_with(&format!("\n{tag} "))),
                    (0, true),
                    "{stated}: the directory of the command's own volume and byte count is taken: {}",
                    waited.out
                );
                assert_eq!(lodged, [form.is_some(); 2], "{stated}");
                continue;
            }
            assert_eq!(
                (waited.exit, waited.out.as_str()),
                (2, ""),
                "{stated}: a directory of another identity is refused with no line of success"
            );
            assert_eq!(
                (lodged, owner.answered.get(), entries() == before),
                ([false; 2], 0, true),
                "{stated}: no ask and no settle record is placed, and the directory holds the entries it \
                 held ahead of the command: {:?}",
                entries()
            );
        }
    }
}

/// The interrupted start of a cycle behind `late`: start 1 with its owner's `record` and the record of the
/// `settle` that ran behind it, of the form and the ask `settled` names.
fn interrupted(record: Option<Record>, settled: Option<(Form, u64)>) -> Interrupted {
    let armed = json!({
        "form": 2, "run": RUN, "cycle": CYCLE, "ordinal": 1, "started": "",
        "instant": "late", "rounds": null, "pace_ms": null,
    });
    let settled = settled.map(|(form, ask)| {
        let taken = record.as_ref().map(digest).unwrap_or_default();
        let record = json!({
            "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1,
            "settle": form.word(), "ask": ask, "record_sha256": taken,
        });
        serde_json::from_value(record).unwrap()
    });
    Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: Some(serde_json::from_value(armed).unwrap()),
        record,
        settled,
    }
}

fn no_rows() -> super::super::cell::ledger::Ledger {
    super::super::cell::ledger::Ledger {
        header: super::super::cell::ledger::Header::new(RUN, CYCLE, super::owner_tests::SEED, 8),
        lines: Vec::new(),
    }
}

/// The stream of the rule-level cases: ten acts of the pattern, of which the ledger of [`owed_rows`] holds the
/// first four, and three keys that one round refills.
const STREAM: Stream = Stream {
    acts: 10,
    refilled: 3,
    written: 4,
};

/// The ledger of the rule-level cases: four fills under the interrupted session, of the keys from `first` on,
/// which are the acts that the owner's record of [`asked_record`] counts as acknowledged and owed.
fn owed_rows(first: u64) -> super::super::cell::ledger::Ledger {
    let line = |seq: u64| super::super::cell::ledger::Line {
        seq,
        op: Op::Fill,
        key: first + seq,
        version: 1,
        session: SESSION,
    };
    super::super::cell::ledger::Ledger {
        lines: (0..4).map(line).collect(),
        ..no_rows()
    }
}

/// The ledger of [`owed_rows`] behind a `reuse` of the judged start: one fill more of each key of `refilled`
/// under that start's session, which [`ruled_behind`] opens as `SESSION + 1`. Each is the row that `reuse`
/// appends behind a refill that the owner acknowledged.
fn refilled_rows(first: u64, refilled: &[u64]) -> super::super::cell::ledger::Ledger {
    let mut ledger = owed_rows(first);
    for &key in refilled {
        let seq = ledger.lines.len() as u64;
        ledger.lines.push(super::super::cell::ledger::Line {
            seq,
            op: Op::Fill,
            key,
            version: 1,
            session: SESSION + 1,
        });
    }
    ledger
}

/// `ruled` for a cycle with one interrupted start, as the rule-level cases state one: that start alone, its
/// accepted open and the judged start's, the stream of [`STREAM`] and no act that the ledger lacks.
fn ruled_behind(
    cycle: &Interrupted,
    reused: Option<&Reused>,
    ledger: &super::super::cell::ledger::Ledger,
    missed: &std::collections::BTreeSet<u64>,
    standing: (Value, Value),
) -> (Value, Result<Value, String>) {
    let opens = [(cycle.ordinal, SESSION), (cycle.ordinal + 1, SESSION + 1)];
    let rows = (ledger, STREAM, None);
    ruled(
        (std::slice::from_ref(cycle), &opens),
        reused,
        rows,
        (missed, &std::collections::BTreeMap::new()),
        standing,
    )
}

/// `record` as a `reuse` writes it where its pass ended at the hit of `key` with other bytes: one key more read,
/// which the pass lists last.
fn ended_at(mut record: Reused, key: u64) -> Reused {
    record.other = vec![key];
    record.keys.push(key);
    record.read += 1;
    record
}

/// `round`, the record of a pass whose every read was an exact hit with its refill acknowledged, as the same
/// pass writes it where it ended at the hit of `key` with other bytes: the keys it read up to that key, each
/// one ahead of it an exact hit with its refill.
fn cut_at(mut round: Reused, key: u64) -> Reused {
    let clean = round.missed.is_empty() && round.unanswered.is_empty() && round.unacked.is_empty();
    assert!(clean && round.other.is_empty(), "premise: {round:?}");
    let ahead = round.keys.iter().position(|read| *read == key);
    let ahead = ahead.expect("a key that the round read");
    round.keys.truncate(ahead + 1);
    (round.read, round.exact) = (ahead as u64 + 1, ahead as u64);
    round.acked = round.acked.map(|_| ahead as u64);
    round.other = vec![key];
    round
}

/// `record` with each key that it names `by` higher: the same pass over a ledger whose filled keys stand `by`
/// higher.
fn raised(record: &Reused, by: u64) -> Reused {
    let mut raised = record.clone();
    let lists = [
        &mut raised.keys,
        &mut raised.other,
        &mut raised.missed,
        &mut raised.unanswered,
        &mut raised.unacked,
    ];
    for keys in lists {
        keys.iter_mut().for_each(|key| *key += by);
    }
    raised
}

/// The record of a cycle's last `reuse`, behind start 2: the pass read `keys` in their order, each an exact hit
/// with one refill behind it, of which the owner left those of the keys `unacked` with no acknowledgment. It
/// began behind the four rows of [`owed_rows`], and a case whose ledger holds more rows ahead of the pass
/// states that count itself.
fn reuse_record(keys: std::ops::Range<u64>, unacked: &[u64]) -> Reused {
    let keys: Vec<u64> = keys.collect();
    assert!(
        unacked.iter().all(|key| keys.contains(key)),
        "a refill follows an exact hit: {unacked:?} of {keys:?}"
    );
    let exact = keys.len() as u64;
    let record = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 2, "earlier": 1,
        "read": exact, "keys": keys, "exact": exact, "other": [], "missed": [], "ranges": 0, "covered": 0, "pass": [4, u64::MAX],
        "unacked": unacked, "acked": exact - unacked.len() as u64,
    });
    serde_json::from_value(record).unwrap()
}

#[test]
fn a_settled_cycle_with_no_late_terminal_or_a_closed_window_and_a_killed_one_with_no_write_outstanding_are_no_result()
 {
    // The ledger holds the row of the one refill that a record of this case counts acknowledged, key 2's.
    let ledger = refilled_rows(0, &[2]);
    let refilled = reuse_record(0..3, &[]);
    let cut = |record: Option<Record>, settled: Option<(Form, u64)>| {
        let interrupted = interrupted(record, settled);
        let why = unreached(&interrupted, Some(&refilled), STREAM, &ledger, &[]);
        why.unwrap_or_default()
    };
    let record =
        |outstanding: u64, late: Late| Some(asked_record(Some(2), outstanding, Some(late)));
    let (settled, killed) = (Some((Form::Settled, 2)), Some((Form::Killed, 2)));

    let none = cut(record(0, counted_late(0, 0, false)), settled);
    assert!(none.contains("counts 0 late writes and reads"), "{none}");
    assert_eq!(
        cut(record(0, counted_late(1, 0, false)), settled),
        "",
        "one late write"
    );
    assert_eq!(
        cut(record(0, counted_late(0, 1, false)), settled),
        "",
        "one late read"
    );
    let others = Late {
        others: 4,
        reports: 4,
        ..counted_late(0, 0, false)
    };
    let other = cut(record(0, others), settled);
    assert!(
        other.contains("counts 0 late writes and reads"),
        "a late command of another kind is no late write or read: {other}"
    );

    let closed = cut(record(0, counted_late(2, 3, true)), settled);
    assert!(
        closed.contains("serving window of start 1 closed"),
        "{closed}"
    );
    assert_eq!(cut(record(0, counted_late(2, 3, false)), settled), "");

    // The form `killed` reads the writes the record names held at the settle's ask, ahead of the kill: the payload
    // writes and the metadata commands, and nothing of the command table's count, which a read or a reservation
    // command raises as well.
    let held = |payload_writes: u64, metadata_commands: u64, table_commands: u64| {
        let mut record = asked_record(Some(2), 0, Some(counted_late(4, 4, true)));
        record.outstanding.payload_writes = payload_writes;
        record.outstanding.metadata_commands = metadata_commands;
        record.outstanding.table_commands = table_commands;
        cut(Some(record), killed)
    };
    let wanted = "counts 0 payload writes and 0 metadata commands outstanding";
    assert_eq!(
        held(1, 0, 1),
        "",
        "one payload write outstanding, whatever the counts and the window read"
    );
    assert_eq!(held(0, 1, 1), "", "one metadata command outstanding");
    let table = held(0, 0, 1);
    assert!(
        table.contains(wanted),
        "a command of the table that is no write: {table}"
    );
    let idle = held(0, 0, 0);
    assert!(idle.contains(wanted), "{idle}");

    // Either form: a cycle whose last reuse had no refill acknowledged is no result where no judgment of it
    // fails, and one refill of several makes it a result. The rule is `ruled`'s, behind the rules on the
    // owner's record.
    let reached = [
        (record(0, counted_late(1, 1, false)), settled),
        (record(1, counted_late(0, 0, false)), killed),
    ];
    for (record, form) in reached {
        let interrupted = interrupted(record, form);
        let judged = |reused: Option<&Reused>| {
            let result = json!({"ok": true, "reason_code": "opened warm"});
            let report = json!({"missed_fills": 0, "result": result});
            let missed = std::collections::BTreeSet::new();
            let standing = (result, report);
            let (_, verdict) = ruled_behind(&interrupted, reused, &ledger, &missed, standing);
            verdict.err().unwrap_or_default()
        };
        let wanted = "last reuse had no refill acknowledged";
        let none = judged(Some(&reuse_record(0..3, &[0, 1, 2])));
        assert!(none.contains(wanted), "every refill unacknowledged: {none}");
        let unread = judged(Some(&reuse_record(0..0, &[])));
        assert!(unread.contains(wanted), "no key read exact: {unread}");
        let absent = judged(None);
        assert!(
            absent.contains("no reuse ran behind the cycle's last start"),
            "{absent}"
        );
        let mut uncounted = reuse_record(0..3, &[]);
        uncounted.acked = None;
        let unarmed = judged(Some(&uncounted));
        assert!(
            unarmed.contains("its start was not armed with late"),
            "a reuse that counted no refill: {unarmed}"
        );
        assert_eq!(
            judged(Some(&reuse_record(0..3, &[0, 1]))),
            "",
            "one refill of three acknowledged"
        );
        // A pass that ended with an error at the refill behind its second exact hit had none acknowledged:
        // the owner left the first hit's refill with no acknowledgment.
        let mut ended = reuse_record(0..2, &[0]);
        ended.acked = Some(0);
        let erred = judged(Some(&ended));
        assert!(erred.contains(wanted), "{erred}");
        // The pass read the ledger's third filled key behind its two exact hits and ended at it.
        let ended = ended_at(reuse_record(0..2, &[0, 1]), 2);
        assert_eq!(
            judged(Some(&ended)),
            "",
            "a reuse that ended at a hit with other bytes is judged, whatever it refilled"
        );
    }

    let kept = counted_late(1, 1, false);
    assert!(cut(record(0, kept), None).contains("no settle stated the cycle's form"));
    let another = cut(record(0, kept), Some((Form::Settled, 3)));
    assert!(another.contains("answers ask Some(2)"), "{another}");
    let uncounted = cut(Some(asked_record(Some(2), 0, None)), settled);
    assert!(uncounted.contains("kept no counts"), "{uncounted}");
    assert!(cut(None, settled).contains("left no record"));

    // A cycle that missed its event and whose last reuse ended at a hit with other bytes: `unreached` names the
    // missed precondition, and `ruled` fails the cycle all the same, since a hit with other bytes stands ahead
    // of every rule that names a cycle no result.
    let changed = ended_at(reuse_record(0..2, &[0, 1]), 2);
    let unmet = [
        (record(0, counted_late(0, 0, false)), settled),
        (record(0, counted_late(1, 1, false)), killed),
    ];
    for (record, form) in unmet {
        let interrupted = interrupted(record, form);
        let why = unreached(&interrupted, Some(&changed), STREAM, &ledger, &[]);
        assert!(
            why.as_deref().is_some_and(|why| why.contains("counts 0 ")),
            "a missed precondition and a hit with other bytes: {why:?}"
        );
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let missed = std::collections::BTreeSet::new();
        let standing = (result, report);
        let (_, verdict) = ruled_behind(&interrupted, Some(&changed), &ledger, &missed, standing);
        assert_eq!(
            verdict.map(|result| (result["ok"].clone(), result["reason_code"].clone())),
            Ok((json!(false), json!("check:1"))),
            "a missed precondition and a hit with other bytes: the cycle fails"
        );
    }

    // A start that left no armed record while its owner kept the counts of `late` is no result in either form;
    // one with no armed record and no counts is judged as every unarmed start.
    for form in [settled, killed] {
        let unarmed = Interrupted {
            armed: None,
            ..interrupted(record(1, kept), form)
        };
        let why = unreached(&unarmed, Some(&refilled), STREAM, &ledger, &[]);
        assert!(
            why.as_deref()
                .is_some_and(|why| why.contains("left no armed record")),
            "{why:?}"
        );
        // So is a start whose armed record names another instant while its owner kept those counts.
        let word = "payload-write-outstanding";
        let armed = json!({
            "form": 2, "run": RUN, "cycle": CYCLE, "ordinal": 1, "started": "",
            "instant": word, "rounds": null, "pace_ms": null,
        });
        let other = Interrupted {
            armed: Some(serde_json::from_value(armed).unwrap()),
            ..interrupted(record(1, kept), form)
        };
        let why = unreached(&other, Some(&refilled), STREAM, &ledger, &[]);
        let wanted = format!("was armed with {word}, and its owner kept the counts of late");
        assert!(
            why.as_deref().is_some_and(|why| why.contains(&wanted)),
            "{why:?}"
        );
        // Through `ruled` either cycle is no result.
        for cycle in [&unarmed, &other] {
            let result = json!({"ok": true, "reason_code": "opened warm"});
            let report = json!({"missed_fills": 0, "result": result});
            let missed = std::collections::BTreeSet::new();
            let standing = (result, report);
            let (_, verdict) = ruled_behind(cycle, Some(&refilled), &ledger, &missed, standing);
            assert!(
                verdict
                    .as_ref()
                    .is_err_and(|why| why.contains("kept the counts of late")),
                "{verdict:?}"
            );
        }
    }
    let plain = Interrupted {
        armed: None,
        settled: None,
        ..interrupted(Some(asked_record(Some(2), 1, None)), None)
    };
    assert_eq!(
        unreached(&plain, Some(&refilled), STREAM, &ledger, &[]),
        None
    );
}

#[test]
fn the_check_s_report_states_the_form_and_the_owner_s_counts_with_the_late_writes_apart() {
    // The ledger holds the row of the one refill that the round of this case had acknowledged, key 0's.
    let (ledger, missed) = (refilled_rows(0, &[0]), std::collections::BTreeSet::new());
    let rule = |interrupted: &Interrupted, reused: Option<&Reused>| {
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        ruled_behind(interrupted, reused, &ledger, &missed, (result, report))
    };
    let refills = |report: &Value| {
        ["reuse_refilled", "reuse_unanswered", "reuse_unacked"].map(|member| report[member].clone())
    };
    // One exact hit, whose refill the owner acknowledged, and three reads that the owner left unanswered: the
    // four filled keys of the ledger, each read once.
    let mut partly = reuse_record(0..1, &[]);
    partly.keys.extend([1, 2, 3]);
    (partly.unanswered, partly.read) = (vec![1, 2, 3], 4);
    let kept = Late {
        timeout_us: TIMEOUT_US,
        writes: 5,
        reads: 2,
        others: 1,
        reports: 8,
        window_closed: false,
    };
    let stated = |report: &Value| {
        [
            "settle",
            "timeout_us",
            "late_writes",
            "late_reads",
            "late_others",
        ]
        .map(|member| report[member].clone())
    };
    let whole = interrupted(
        Some(asked_record(Some(2), 0, Some(kept))),
        Some((Form::Settled, 2)),
    );
    let (report, verdict) = rule(&whole, Some(&partly));
    assert_eq!(verdict.map(|result| result["ok"].clone()), Ok(json!(true)));
    assert_eq!(
        refills(&report),
        [json!(1), json!(3), json!(0)],
        "one refill acknowledged makes the cycle a result, and the report counts the round"
    );
    let (report, verdict) = rule(&whole, Some(&reuse_record(0..3, &[0, 1, 2])));
    assert!(verdict.is_err_and(|why| why.contains("last reuse had no refill acknowledged")));
    assert_eq!(
        (&report["result"], report["no_result"].is_string()),
        (&Value::Null, true),
        "a cycle whose last reuse had no refill acknowledged, and of which no judgment fails, is no result"
    );
    assert_eq!(refills(&report), [json!(0), json!(0), json!(3)]);
    // The same round where a judgment fails: the rule yields, and the cycle prints its failing result. First
    // an owed fill that missed (a fill of the interrupted session inside its owed rows), then a standing
    // verdict that fails.
    let none = reuse_record(0..0, &[]);
    let lost = owed_rows(4);
    let passing = json!({"ok": true, "reason_code": "opened warm"});
    let standing = (
        passing.clone(),
        json!({"missed_fills": 1, "result": passing}),
    );
    let missed_fill = std::collections::BTreeSet::from([4]);
    let (report, verdict) = ruled_behind(&whole, Some(&none), &lost, &missed_fill, standing);
    assert_eq!(
        verdict.map(|result| (result["ok"].clone(), result["reason_code"].clone())),
        Ok((json!(false), json!("check:missed-fill"))),
        "no refill acknowledged and an owed fill that missed is judged and fails"
    );
    assert_eq!(
        (&report["no_result"], &report["missed_failing"]),
        (&Value::Null, &json!(1))
    );
    // A standing verdict that fails another rule than the two that stand ahead of every record's rule.
    let failing = json!({"ok": false, "reason_code": "check:3"});
    let standing = (
        failing.clone(),
        json!({"missed_fills": 0, "result": failing}),
    );
    let (_, verdict) = ruled_behind(&whole, Some(&none), &ledger, &missed, standing);
    assert_eq!(
        verdict,
        Ok(failing),
        "no refill acknowledged behind a standing verdict that fails is judged as that verdict reads"
    );
    let changed = ended_at(reuse_record(0..2, &[0, 1]), 2);
    let (_, verdict) = rule(&whole, Some(&changed));
    assert_eq!(
        verdict.map(|result| (result["ok"].clone(), result["reason_code"].clone())),
        Ok((json!(false), json!("check:1"))),
        "a last reuse that ended at a hit with other bytes is judged and fails, with no refill acknowledged"
    );
    let (report, verdict) = rule(&whole, Some(&partly));
    assert!(verdict.is_ok());
    assert_eq!(
        stated(&report),
        [
            json!("settled"),
            json!(TIMEOUT_US),
            json!(5),
            json!(2),
            json!(1)
        ]
    );
    assert_eq!(
        (
            &report["timeout_reports"],
            &report["window_closed"],
            &report["instant"]
        ),
        (&json!(8), &json!(false), &json!("late"))
    );
    assert_eq!(report["no_result"], Value::Null);

    let unsettled = Late {
        writes: 0,
        reads: 0,
        window_closed: true,
        ..kept
    };
    let none = interrupted(
        Some(asked_record(Some(2), 0, Some(unsettled))),
        Some((Form::Killed, 2)),
    );
    let (report, verdict) = rule(&none, Some(&partly));
    assert!(verdict.is_err_and(|why| {
        why.contains("counts 0 payload writes and 0 metadata commands outstanding")
    }));
    assert_eq!(
        (&report["result"], report["no_result"].is_string()),
        (&Value::Null, true)
    );
    assert_eq!(
        stated(&report),
        [
            json!("killed"),
            json!(TIMEOUT_US),
            json!(0),
            json!(0),
            json!(1)
        ],
        "a cycle that is no result states its counts too"
    );
    assert_eq!(
        report["window_closed"],
        json!(true),
        "the report states the window as the record reads it"
    );

    let plain = Interrupted {
        armed: None,
        settled: None,
        ..interrupted(Some(asked_record(Some(2), 0, None)), None)
    };
    let (report, verdict) = rule(&plain, None);
    assert!(verdict.is_ok());
    assert!(
        report.get("late_writes").is_none()
            && report.get("settle").is_none()
            && report.get("held_payload_writes").is_none()
            && report.get("reuse_refilled").is_none(),
        "a cycle with no late instant states none of the members: {report}"
    );

    let held = interrupted(
        Some(asked_record(Some(2), 2, Some(kept))),
        Some((Form::Killed, 2)),
    );
    let (report, verdict) = rule(&held, Some(&partly));
    assert!(verdict.is_ok());
    assert_eq!(
        (
            &report["held_payload_writes"],
            &report["held_metadata_commands"]
        ),
        (&json!(2), &json!(0)),
        "the report states the two counts of writes that the record names outstanding"
    );
}

/// What a cycle of the order's case reads beside its records: nothing that fails; a standing verdict that fails
/// its rule on a hit's bytes; a standing verdict that fails rule 2; a standing verdict that fails another rule
/// than those two; an owed fill that missed.
#[derive(Debug, Clone, Copy)]
enum Read {
    Clean,
    Changed,
    Covered,
    Failed,
    Lost,
}

#[test]
fn behind_late_other_bytes_stand_ahead_of_the_record_s_rules_those_ahead_of_a_failing_judgment_and_that_ahead_of_the_event_s_rules()
 {
    // The ledger holds the rows of the three refills that the round of this case had acknowledged.
    let empty = refilled_rows(0, &[0, 1, 2]);
    let lost = owed_rows(4);
    let none = std::collections::BTreeSet::new();
    let owed = std::collections::BTreeSet::from([4]);
    let passing = json!({"ok": true, "reason_code": "opened warm"});
    let failing = |rule: &str| json!({"ok": false, "reason_code": rule});
    // `extra` is added to the standing check's count of missed fills, so that it differs from the reads' count.
    let judged = |cycle: &Interrupted, reused: Option<&Reused>, read: Read, extra: u64| {
        let (ledger, missed, result, fills) = match read {
            Read::Clean => (&empty, &none, passing.clone(), 0),
            Read::Changed => (&empty, &none, failing("check:1"), 0),
            Read::Covered => (&empty, &none, failing("check:2"), 0),
            Read::Failed => (&empty, &none, failing("check:3"), 0),
            Read::Lost => (&lost, &owed, passing.clone(), 1),
        };
        let report = json!({"missed_fills": fills + extra, "result": result});
        let standing = (result, report);
        // Over the ledger whose first key the standing check missed, the round read the three keys behind it.
        let reused = reused.map(|reused| match read {
            Read::Lost => raised(reused, 5),
            _ => reused.clone(),
        });
        let (report, verdict) = ruled_behind(cycle, reused.as_ref(), ledger, missed, standing);
        assert_eq!(
            report["no_result"].is_string(),
            verdict.is_err(),
            "{report}"
        );
        verdict.map(|result| (result["ok"].clone(), result["reason_code"].clone()))
    };
    let fails = |rule: &str| -> Result<(Value, Value), String> { Ok((json!(false), json!(rule))) };
    let kept = counted_late(1, 1, false);
    // A record that names no command outstanding, which a settle of either form takes, and one that names a
    // payload write outstanding, which only the form `killed` states its form over.
    let whole = || Some(asked_record(Some(2), 0, Some(kept)));
    let busy = || Some(asked_record(Some(2), 1, Some(kept)));
    let (settled, killed) = (Some((Form::Settled, 2)), Some((Form::Killed, 2)));
    let refilled = reuse_record(0..3, &[]);
    let changed = ended_at(reuse_record(0..2, &[0, 1]), 2);

    // The rules on the owner's record: no record, no settle that stated the form, a record of another ask, a
    // record that names a command outstanding under a settle record of the form `settled`, a record with no
    // counts, and two counts of missed fills that differ. Each cuts ahead of a judgment that
    // fails another standing rule, and behind a hit with other bytes, which the reuse record or the standing
    // verdict names, and a standing failure of rule 2, which stand first behind every instant. An owed fill
    // that missed stands ahead of each of them where the miss is shown: where the owner left a record, which
    // states what it owes, and the two counts of missed fills agree.
    let uncounted = Some(asked_record(Some(2), 0, None));
    let unrecorded = [
        (interrupted(None, settled), 0, "left no record", false),
        (
            interrupted(whole(), None),
            0,
            "no settle stated the cycle's form",
            true,
        ),
        (
            interrupted(whole(), Some((Form::Settled, 3))),
            0,
            "answers ask Some(2)",
            true,
        ),
        (
            interrupted(busy(), settled),
            0,
            "states the form settled over a record that names 2 commands outstanding",
            true,
        ),
        (interrupted(uncounted, settled), 0, "kept no counts", true),
        (
            interrupted(whole(), settled),
            1,
            "missed fills and its reads show",
            false,
        ),
    ];
    for (cycle, extra, why, shown) in &unrecorded {
        for read in [Read::Clean, Read::Failed] {
            let cut = judged(cycle, Some(&refilled), read, *extra);
            assert!(
                cut.as_ref().is_err_and(|cut| cut.contains(why)),
                "{why}: the record's rule cuts, also ahead of a judgment that fails ({read:?}): {cut:?}"
            );
        }
        let lost = judged(cycle, Some(&refilled), Read::Lost, *extra);
        match shown {
            true => assert_eq!(
                lost,
                fails("check:missed-fill"),
                "{why}: an owed fill that missed stands ahead of the record's rule"
            ),
            false => assert!(
                lost.as_ref().is_err_and(|cut| cut.contains(why)),
                "{why}: the rule cuts where no miss is shown, with no record of what the start owes or \
                 with two counts of one read that differ: {lost:?}"
            ),
        }
        assert_eq!(
            judged(cycle, Some(&refilled), Read::Covered, *extra),
            fails("check:2"),
            "{why}: a standing failure of rule 2 fails the cycle, as behind every instant"
        );
        assert_eq!(
            judged(cycle, Some(&refilled), Read::Changed, *extra),
            fails("check:1"),
            "{why}: a hit with other bytes that the check read fails the cycle"
        );
        assert_eq!(
            judged(cycle, Some(&changed), Read::Clean, *extra),
            fails("check:1"),
            "{why}: a hit with other bytes that the reuse named fails the cycle"
        );
    }

    // The rules of the event: the precondition of each form, no reuse behind the last start, a reuse behind a
    // start that was not armed with late, and a last reuse with no refill acknowledged. Each names the cycle
    // no result where nothing fails, and yields to each failing judgment behind a record that stands.
    let idle = Some(asked_record(Some(2), 0, Some(counted_late(0, 0, false))));
    let unheld = Some(asked_record(Some(2), 0, Some(kept)));
    let closed = Some(asked_record(Some(2), 0, Some(counted_late(2, 3, true))));
    let mut unarmed = reuse_record(0..3, &[]);
    unarmed.acked = None;
    let unacked = reuse_record(0..3, &[0, 1, 2]);
    let unmet = [
        (
            interrupted(idle, settled),
            Some(&refilled),
            "counts 0 late writes and reads",
        ),
        (
            interrupted(unheld, killed),
            Some(&refilled),
            "counts 0 payload writes",
        ),
        (
            interrupted(closed, settled),
            Some(&refilled),
            "serving window of start 1 closed",
        ),
        (interrupted(whole(), settled), None, "no reuse ran"),
        (
            interrupted(whole(), settled),
            Some(&unarmed),
            "not armed with late",
        ),
        (
            interrupted(busy(), killed),
            Some(&unacked),
            "no refill acknowledged",
        ),
    ];
    for (cycle, reused, why) in &unmet {
        let cut = judged(cycle, *reused, Read::Clean, 0);
        assert!(
            cut.as_ref().is_err_and(|cut| cut.contains(why)),
            "{why}: the event's rule names the cycle no result where nothing fails: {cut:?}"
        );
        assert_eq!(
            judged(cycle, *reused, Read::Lost, 0),
            fails("check:missed-fill"),
            "{why}: an owed fill that missed fails the cycle"
        );
        assert_eq!(
            judged(cycle, *reused, Read::Covered, 0),
            fails("check:2"),
            "{why}: a standing verdict that fails is printed as it reads"
        );
        assert_eq!(
            judged(cycle, *reused, Read::Failed, 0),
            fails("check:3"),
            "{why}: a standing verdict that fails another rule is printed as it reads"
        );
        assert_eq!(
            judged(cycle, *reused, Read::Changed, 0),
            fails("check:1"),
            "{why}: a hit with other bytes fails the cycle"
        );
    }
    assert_eq!(
        judged(
            &interrupted(whole(), settled),
            Some(&refilled),
            Read::Clean,
            0
        ),
        Ok((json!(true), json!("opened warm"))),
        "a cycle that no rule names passes as the standing verdict reads"
    );
    assert_eq!(
        judged(
            &interrupted(busy(), killed),
            Some(&refilled),
            Read::Clean,
            0
        ),
        Ok((json!(true), json!("opened warm"))),
        "the record that names a payload write outstanding passes under a settle record of the form killed"
    );

    // The order is the late completion's, and its first point is every instant's: behind a held instant a hit
    // with other bytes, which the reuse named or the standing check read, fails a cycle whose start left no
    // record, and with no such hit that cycle is no result.
    let armed = json!({
        "form": 2, "run": RUN, "cycle": CYCLE, "ordinal": 1, "started": "",
        "instant": "payload-write-outstanding", "rounds": null, "pace_ms": null,
    });
    let held = Interrupted {
        armed: Some(serde_json::from_value(armed).unwrap()),
        ..interrupted(None, None)
    };
    for (reused, read) in [(&changed, Read::Clean), (&refilled, Read::Changed)] {
        assert_eq!(
            judged(&held, Some(reused), read, 0),
            fails("check:1"),
            "a hit with other bytes fails a cycle behind a held instant that missed it"
        );
    }
    let cut = judged(&held, Some(&refilled), Read::Clean, 0);
    let why = "was armed with payload-write-outstanding and its owner left no record";
    assert!(
        cut.as_ref().is_err_and(|cut| cut.contains(why)),
        "a cycle behind a held instant that missed it is no result: {cut:?}"
    );

    // The report states the owner's counts only beside a record that stands, and a count of the last reuse
    // only where a reuse took it.
    let reported = |cycle: &Interrupted, reused: Option<&Reused>| {
        let result = failing("check:1");
        let report = json!({"missed_fills": 0, "result": result});
        let (report, verdict) = ruled_behind(cycle, reused, &empty, &none, (result, report));
        assert_eq!(verdict, Ok(failing("check:1")));
        let members = [
            "settle",
            "late_writes",
            "reuse_refilled",
            "reuse_unanswered",
        ];
        members.map(|member| report.get(member).cloned())
    };
    let another = interrupted(whole(), Some((Form::Settled, 3)));
    assert_eq!(
        reported(&another, Some(&refilled)),
        [None, None, None, None],
        "a record of another ask gives the report no count beside the form that settle stated"
    );
    let stands = interrupted(whole(), settled);
    let (form, writes) = (Some(json!("settled")), Some(json!(1)));
    assert_eq!(
        reported(&stands, Some(&refilled)),
        [form.clone(), writes.clone(), Some(json!(3)), Some(json!(0))]
    );
    assert_eq!(
        reported(&stands, Some(&unarmed)),
        [
            form.clone(),
            writes.clone(),
            Some(Value::Null),
            Some(json!(0))
        ],
        "a reuse that counted no refill states none"
    );
    assert_eq!(
        reported(&stands, None),
        [form, writes, Some(Value::Null), Some(Value::Null)],
        "no reuse behind the last start states no count of one"
    );
}

#[test]
fn a_settle_record_of_the_form_settled_over_a_record_that_names_a_command_outstanding_is_no_result()
{
    // The ledger holds the rows of the three refills that the round of this case had acknowledged.
    let ledger = refilled_rows(0, &[0, 1, 2]);
    let refilled = reuse_record(0..3, &[]);
    let judged = |record: &Record, form: Form| {
        let cycle = interrupted(Some(record.clone()), Some((form, 2)));
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let missed = std::collections::BTreeSet::new();
        let (_, verdict) =
            ruled_behind(&cycle, Some(&refilled), &ledger, &missed, (result, report));
        verdict.map(|result| result["ok"].clone())
    };
    let refused = |verdict: &Result<Value, String>, commands: u64| {
        let why = format!(
            "states the form settled over a record that names {commands} commands outstanding, which no \
             settle writes"
        );
        verdict.as_ref().is_err_and(|cut| cut.contains(&why))
    };
    let kept = counted_late(1, 1, false);
    // One pair of a killed cycle that passes: the owner's record at the settle's ask names a payload write
    // outstanding, which the command table counts as well, and the settle record states the form `killed`.
    let busy = asked_record(Some(2), 1, Some(kept));
    assert_eq!(judged(&busy, Form::Killed), Ok(json!(true)));
    // The same pair with the settle record's form changed alone, the ask and the digest as they stood: a
    // settle of the form `settled` waits for a record that names no command outstanding and takes no other.
    let relabelled = judged(&busy, Form::Settled);
    assert!(refused(&relabelled, 2), "{relabelled:?}");
    // Each of the record's three counts alone.
    for alone in 0..3 {
        let mut record = asked_record(Some(2), 0, Some(kept));
        let held = &mut record.outstanding;
        match alone {
            0 => held.payload_writes = 1,
            1 => held.metadata_commands = 1,
            _ => held.table_commands = 1,
        }
        let one = judged(&record, Form::Settled);
        assert!(refused(&one, 1), "count {alone} alone: {one:?}");
    }
    // A record that names none is the one a settle of the form `settled` takes.
    let idle = asked_record(Some(2), 0, Some(kept));
    assert_eq!(judged(&idle, Form::Settled), Ok(json!(true)));
}

#[test]
fn the_same_records_with_an_unmet_event_and_an_owed_fill_missed_fail_behind_late_and_behind_streaming()
 {
    // One ledger, one reuse record and one count of missed fills: four fills that the owner's record counts
    // as acknowledged and owed, of which the standing check's read of key 4 missed; the round read the three
    // keys behind it. The stream of the
    // streaming start is in the ledger whole, so its kill cut no refill; the late start's record counts no
    // late terminal. Either way the event's precondition is unmet behind a record that stands.
    let (ledger, missed) = (owed_rows(4), std::collections::BTreeSet::from([4]));
    let refilled = reuse_record(5..8, &[]);
    let sent = Stream {
        acts: 4,
        refilled: 0,
        written: 4,
    };
    // `lost` is whether the standing check's read of key 4 missed.
    let judged = |cycle: &Interrupted, lost: bool| {
        let passing = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": u64::from(lost), "result": passing});
        let opens = [(1, SESSION), (2, SESSION + 1)];
        let none = std::collections::BTreeSet::new();
        let (report, verdict) = ruled(
            (std::slice::from_ref(cycle), &opens),
            Some(&refilled),
            (&ledger, sent, None),
            (
                if lost { &missed } else { &none },
                &std::collections::BTreeMap::new(),
            ),
            (passing, report),
        );
        let refused = report["refused"].as_str().map(str::to_owned);
        let verdict = verdict.map(|result| (result["ok"].clone(), result["reason_code"].clone()));
        (verdict, refused)
    };
    let idle = asked_record(Some(2), 0, Some(counted_late(0, 0, false)));
    let late = interrupted(Some(idle), Some((Form::Settled, 2)));
    let event = unreached(&late, Some(&refilled), sent, &ledger, &[]);
    assert!(
        event.is_some_and(|why| why.contains("counts 0 late writes and reads")),
        "premise: the late cycle did not reach its event"
    );
    assert_eq!(
        judged(&late, true),
        (Ok((json!(false), json!("check:missed-fill"))), None),
        "behind late an owed fill that missed prints its failing result ahead of the event's rule"
    );
    let armed = json!({
        "form": 2, "run": RUN, "cycle": CYCLE, "ordinal": 1, "started": "",
        "instant": "streaming", "rounds": 1, "pace_ms": 0,
    });
    let streaming = Interrupted {
        armed: Some(serde_json::from_value(armed).unwrap()),
        settled: None,
        ..interrupted(Some(asked_record(Some(2), 1, None)), None)
    };
    let (verdict, refused) = judged(&streaming, true);
    assert_eq!(
        verdict,
        Ok((json!(false), json!("check:missed-fill"))),
        "behind streaming an owed fill that missed stands ahead of an instant that was not reached"
    );
    assert!(
        refused
            .as_ref()
            .is_some_and(|why| why.contains("cut no refill")),
        "the report names the instant that was not reached beside the failure: {refused:?}"
    );
    let (cut, refused) = judged(&streaming, false);
    assert!(
        cut.as_ref().is_err_and(|why| why.contains("cut no refill")) && refused.is_none(),
        "behind streaming an instant that was not reached is no result where no fill missed, as before: \
         {cut:?}"
    );
}

/// The pass inside one session. The reuse record of the judged start credits one key, and the ledger holds the
/// row of that key's refill under the judged start's session. Where the row stands inside the span that the
/// record's `pass` states, from the ledger's count when the pass began to its count behind the acknowledged
/// refill, it is the pass's own row and the late cycle passes. Where the same row stands outside the span,
/// behind the pass as a later `check` that refilled the key leaves it, or ahead of it as a fill's stream
/// does, the record has no refill of its own: the row of the same session backs nothing, and the cycle is no
/// result.
#[test]
fn a_refill_row_of_the_judged_session_outside_the_pass_backs_no_refill_of_the_reuse_record() {
    let kept = counted_late(1, 1, false);
    let cycle = interrupted(
        Some(asked_record(Some(2), 0, Some(kept))),
        Some((Form::Settled, 2)),
    );
    // Four owed fills of the keys 0 to 3, and behind them the refill of key 0 under the judged session: row 4.
    let ledger = refilled_rows(0, &[0]);
    let none = std::collections::BTreeSet::new();
    let judged = |pass: [u64; 2]| {
        let mut record = reuse_record(0..1, &[]);
        record.pass = pass;
        let passing = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": passing});
        let (_, verdict) = ruled_behind(&cycle, Some(&record), &ledger, &none, (passing, report));
        verdict.map(|result| result["ok"].clone())
    };
    assert_eq!(
        judged([4, 5]),
        Ok(json!(true)),
        "the row inside the span is the pass's own refill, and the cycle passes as before"
    );
    for (pass, what) in [([3, 4], "behind the pass"), ([5, 6], "ahead of the pass")] {
        let cut = judged(pass);
        assert!(
            cut.as_ref().is_err_and(|why| {
                why.contains("counts 1 refills acknowledged")
                    && why.contains("holds a fill of 0 of those keys")
            }),
            "a row of the judged session that stands {what} backs no refill of the record: {cut:?}"
        );
    }
    let unordered = judged([5, 4]);
    assert!(
        unordered
            .as_ref()
            .is_err_and(|why| why.contains("which no reuse writes")),
        "a span whose first count lies above its second is one that no reuse writes: {unordered:?}"
    );
}

#[test]
fn a_late_reuse_record_counts_its_unanswered_reads_among_the_keys_read_and_no_other_record_names_one()
 {
    let cycle = interrupted(
        Some(asked_record(Some(2), 0, Some(counted_late(1, 1, false)))),
        Some((Form::Settled, 2)),
    );
    // Six keys read: three exact hits and three reads that the owner answered with an error. Two of the three
    // refills were left with no acknowledgment.
    let mut late = reuse_record(0..3, &[0, 1]);
    late.keys.extend([6, 7, 8]);
    (late.unanswered, late.read) = (vec![6, 7, 8], 6);
    assert_eq!(
        admitted(&cycle, Some(&late), None).map(|admitted| admitted.is_some()),
        Ok(true),
        "keys read = exact hits + misses + unanswered reads"
    );
    // One more key read beside a hit with other bytes, at which the pass ends.
    assert!(admitted(&cycle, Some(&ended_at(late.clone(), 9)), None).is_ok());
    let mut unnamed = late.clone();
    unnamed.unanswered = Vec::new();
    let short = admitted(&cycle, Some(&unnamed), None).map(drop);
    assert!(
        short
            .as_ref()
            .is_err_and(|why| why.contains("counts 6 keys read beside 3 hits")),
        "the same counts with no unanswered read are refused: {short:?}"
    );
    // A record that counts no acknowledged refill is one of a start that was not armed with `late`.
    let mut unarmed = late.clone();
    unarmed.acked = None;
    let mut unacked = reuse_record(0..3, &[0]);
    unacked.acked = None;
    for record in [&unarmed, &unacked] {
        let refused = admitted(&cycle, Some(record), None).map(drop);
        assert!(
            refused
                .as_ref()
                .is_err_and(|why| why.contains("its start was not armed with late")),
            "a late member behind a start that was not armed with late is refused: {refused:?}"
        );
    }
    // With its three late members empty a record is held to the sums of every other reuse.
    let mut plain = reuse_record(0..3, &[]);
    plain.acked = None;
    assert!(admitted(&cycle, Some(&plain), None).is_ok());
    plain.read = 5;
    assert!(admitted(&cycle, Some(&plain), None).is_err());
}

#[test]
fn a_late_reuse_record_holds_its_refills_to_its_exact_hits_and_one_fewer_only_where_the_pass_ended_at_a_refill()
 {
    let reached = Some(asked_record(Some(2), 0, Some(counted_late(1, 1, false))));
    let cycle = interrupted(reached, Some((Form::Settled, 2)));
    let admits = |cycle: &Interrupted, record: &Reused| {
        admitted(cycle, Some(record), None)
            .map(drop)
            .map_err(|why| {
                assert!(
                    why.contains("refills acknowledged") && why.contains("which no reuse writes"),
                    "another refusal than the one of the refills: {why}"
                );
                "the refills"
            })
    };
    // Three exact hits, each with one refill behind it: one acknowledged and two left with no acknowledgment.
    let equal = reuse_record(0..3, &[0, 1]);
    assert_eq!((equal.exact, equal.acked), (3, Some(1)));
    assert_eq!(
        admits(&cycle, &equal),
        Ok(()),
        "1 + 2 refills of 3 exact hits"
    );
    // One refill fewer: the pass ended at the error of the refill behind its third exact hit.
    let mut ended = reuse_record(0..3, &[0]);
    ended.acked = Some(1);
    assert_eq!(
        admits(&cycle, &ended),
        Ok(()),
        "1 + 1 refills of 3 exact hits, no key with other bytes and no key read beyond them"
    );
    // The same refills beside a key with other bytes: the pass ended at that hit, behind three whole refills.
    let changed = ended_at(ended.clone(), 9);
    assert_eq!(admits(&cycle, &changed), Err("the refills"));
    // The same refills and one key more read: the pass ended at that read's own error, and lists the key last.
    let mut unread = ended.clone();
    unread.read += 1;
    unread.keys.push(9);
    assert_eq!(admits(&cycle, &unread), Err("the refills"));
    // The same refills beside every range covered: the pass ended at the refill that covered the last one,
    // which the owner acknowledged. The interrupted start's hold names the one range.
    let mut hold = asked_record(None, 1, None);
    hold.ranges = vec![[0, 4096]];
    let held = interrupted(Some(hold), None);
    let mut whole = ended.clone();
    (whole.ranges, whole.covered) = (1, 1);
    assert_eq!(admits(&held, &whole), Err("the refills"));
    whole.acked = Some(2);
    assert_eq!(
        admits(&held, &whole),
        Ok(()),
        "2 + 1 refills of 3 exact hits beside the one range covered"
    );
    // A range covered beside no acknowledged refill: a pass takes the owner's count of covered ranges only
    // behind a refill that the owner acknowledged.
    let mut uncovered = reuse_record(0..3, &[0, 1, 2]);
    (uncovered.ranges, uncovered.covered) = (1, 1);
    assert_eq!(uncovered.acked, Some(0));
    let refused = admitted(&held, Some(&uncovered), None).map(drop);
    assert!(
        refused.as_ref().is_err_and(|why| {
            why.contains("states 1 ranges covered beside no refill acknowledged")
        }),
        "0 + 3 refills of 3 exact hits beside the one range covered: {refused:?}"
    );
    // Two refills fewer, and one refill more than the exact hits.
    let mut short = reuse_record(0..3, &[]);
    short.acked = Some(1);
    assert_eq!(admits(&cycle, &short), Err("the refills"));
    let mut above = reuse_record(0..3, &[0]);
    above.acked = Some(3);
    assert_eq!(admits(&cycle, &above), Err("the refills"));
    // A record that counts one refill acknowledged and no exact hit: no reuse sent that refill. The cycle
    // reached its event and its standing verdict holds, and it is no result.
    let mut unsent = reuse_record(0..0, &[]);
    unsent.acked = Some(1);
    assert_eq!(admits(&cycle, &unsent), Err("the refills"));
    let none = std::collections::BTreeSet::new();
    let passing = || json!({"ok": true, "reason_code": "opened warm"});
    type Rows = super::super::cell::ledger::Ledger;
    let verdict_of = |verdict: Result<Value, String>| {
        verdict.map(|result| (result["ok"].clone(), result["reason_code"].clone()))
    };
    let judged = |reused: &Reused, ledger: &Rows, result: Value| {
        let report = json!({"missed_fills": 0, "result": result});
        let (_, verdict) = ruled_behind(&cycle, Some(reused), ledger, &none, (result, report));
        verdict_of(verdict)
    };
    let passes = Ok((json!(true), json!("opened warm")));
    let fails = |rule: &str| Ok((json!(false), json!(rule)));
    let refused = judged(&unsent, &owed_rows(0), passing());
    assert!(
        refused.as_ref().is_err_and(|why| {
            why.contains("counts 1 refills acknowledged and 0 left unacknowledged beside 0 hits")
        }),
        "an acknowledged refill behind no exact hit: {refused:?}"
    );

    // The names of `unanswered` and of `unacked` decide which exact hits a record credits, so each is held to
    // the record's one read of its key, as a miss and the hit with other bytes are: a key of the record's
    // list, named once in the four lists. Each record below reads three exact hits with one refill
    // acknowledged and holds counts that a `reuse` writes, and each is refused for the name alone: its keys
    // read, and the keys it names as missed, as hit with other bytes, as left unanswered and as left
    // unacknowledged.
    let naming = |keys: &[u64], [missed, other, unanswered, unacked]: [&[u64]; 4]| {
        let mut record = equal.clone();
        (record.keys, record.read) = (keys.to_vec(), keys.len() as u64);
        (record.missed, record.other) = (missed.to_vec(), other.to_vec());
        (record.unanswered, record.unacked) = (unanswered.to_vec(), unacked.to_vec());
        record
    };
    let misnamed = [
        (
            "a key outside the list as left unacknowledged, twice",
            naming(&[0, 1, 2], [&[], &[], &[], &[7, 7]]),
            7,
        ),
        (
            "a key outside the list as left unacknowledged",
            naming(&[0, 1, 2], [&[], &[], &[], &[0, 7]]),
            7,
        ),
        (
            "a key of the list as left unacknowledged, twice",
            naming(&[0, 1, 2], [&[], &[], &[], &[1, 1]]),
            1,
        ),
        (
            "a key outside the list as left unanswered",
            naming(&[0, 1, 2, 6], [&[], &[], &[7], &[0, 1]]),
            7,
        ),
        (
            "a key of the list as left unanswered, twice",
            naming(&[0, 1, 2, 6, 8], [&[], &[], &[6, 6], &[0, 1]]),
            6,
        ),
        (
            "a key as missed and as left unanswered",
            naming(&[0, 6, 1, 2, 8], [&[6], &[], &[6], &[0, 1]]),
            6,
        ),
        (
            "a key as missed and as left unacknowledged",
            naming(&[0, 6, 1, 2], [&[6], &[], &[], &[0, 6]]),
            6,
        ),
        (
            "the key with other bytes as left unanswered",
            naming(&[0, 1, 2, 6, 9], [&[], &[9], &[9], &[0, 1]]),
            9,
        ),
        (
            "the key with other bytes as left unacknowledged",
            naming(&[0, 1, 2, 9], [&[], &[9], &[], &[0, 9]]),
            9,
        ),
        (
            "a key as left unanswered and as left unacknowledged",
            naming(&[0, 1, 2, 6], [&[], &[], &[6], &[0, 6]]),
            6,
        ),
    ];
    for (what, record, key) in &misnamed {
        let wanted = format!(
            "the reuse record names key {key} as missed, as hit with other bytes, as left unanswered or as \
             left unacknowledged outside its one read of that key, which no reuse writes"
        );
        assert_eq!(
            admitted(&cycle, Some(record), None).map(drop),
            Err(wanted),
            "a record that names {what}: {record:?}"
        );
    }
    // The first of them, over the ledger with the row of a refill of key 0: it would credit key 0, the first
    // key that it does not name, and the cycle is no result for the name.
    let forged = judged(&misnamed[0].1, &refilled_rows(0, &[0]), passing());
    assert!(
        forged
            .as_ref()
            .is_err_and(|why| why.contains("names key 7 as missed")),
        "a record that names a key outside its list credits no key: {forged:?}"
    );

    // The count of acknowledged refills is held to the ledger's fills under the judged start's session. A credit
    // is bound to its own key: the credited keys are the first keys of the record's list, as many as it counts
    // refills acknowledged, that it names neither missed nor unanswered nor left with no acknowledgment. A cycle
    // whose ledger holds such a fill of fewer of them than the record counts is no result, and the reason names
    // both counts.
    let uncredited = |verdict: &Result<(Value, Value), String>, (counted, held): (u64, u64)| {
        verdict.as_ref().is_err_and(|why| {
            why.contains(&format!("counts {counted} refills acknowledged"))
                && why.contains(&format!("holds a fill of {held} of those keys"))
                && why.contains("start 2")
        })
    };
    // `equal` counts one refill acknowledged, of key 2. The ledger of `owed_rows` holds the four fills of the
    // interrupted session alone, the one of key 2 among them, and no row under the judged start's session.
    let alone = judged(&equal, &owed_rows(0), passing());
    assert!(
        uncredited(&alone, (1, 0)),
        "the fills of the interrupted session alone support no refill of the judged start: {alone:?}"
    );
    assert_eq!(
        judged(&equal, &refilled_rows(0, &[2]), passing()),
        passes,
        "one fill of the credited key under the judged start's session: the cycle passes"
    );
    // A fill under the judged start's session of a key that the record does not credit, as the standing
    // check's own refill of that key writes it, stands in for no credited key's row. Key 3: the pass did not
    // read it, the owner left its read unanswered, as the first read of the pass, or the pass ended at that
    // read's own error, which lists the key last and names it in no list. Key 0: an exact hit whose refill the
    // record names as left with no acknowledgment. Key 2 of `ended`, the pass that ended at the error of that
    // key's refill and credits key 1 alone. Each record passes over the same ledger with the row of its
    // credited key.
    let mut unanswered = equal.clone();
    unanswered.keys.insert(0, 3);
    (unanswered.unanswered, unanswered.read) = (vec![3], 4);
    let mut erred = equal.clone();
    erred.keys.push(3);
    erred.read = 4;
    let strays = [
        ("which the pass did not read", &equal, 3, 2),
        ("whose read the owner left unanswered", &unanswered, 3, 2),
        ("at whose read the pass ended", &erred, 3, 2),
        (
            "whose refill the owner left with no acknowledgment",
            &equal,
            0,
            2,
        ),
        ("at whose refill the pass ended", &ended, 2, 1),
    ];
    for (what, record, stray, credited) in strays {
        let unheld = judged(record, &refilled_rows(0, &[stray]), passing());
        assert!(
            uncredited(&unheld, (1, 0)),
            "a fill of key {stray}, {what}: {unheld:?}"
        );
        assert_eq!(
            judged(record, &refilled_rows(0, &[stray, credited]), passing()),
            passes,
            "premise, key {stray}: the record passes over the row of key {credited}, which it credits"
        );
    }
    // A key that the pass read as a miss ahead of two of its exact hits. The interrupted session filled key 4
    // behind the four acts that its record owes, so the miss fails no judgment, and the standing check
    // refilled the key under the judged start's session: that row supports no refill of the pass.
    let mut missing = equal.clone();
    missing.keys.insert(1, 4);
    (missing.missed, missing.read) = (vec![4], 4);
    // The pass began behind the five fills of the interrupted session.
    missing.pass[0] = 5;
    let unowed = |refilled: &[u64]| {
        let mut ledger = refilled_rows(0, refilled);
        let fill = |session: u64| super::super::cell::ledger::Line {
            key: 4,
            session,
            ..ledger.lines[0]
        };
        let (owed, refill) = (fill(SESSION), fill(SESSION + 1));
        ledger.lines.insert(4, owed);
        ledger.lines.push(refill);
        for (seq, line) in (0..).zip(&mut ledger.lines) {
            line.seq = seq;
        }
        ledger
    };
    let missed = judged(&missing, &unowed(&[]), passing());
    assert!(
        uncredited(&missed, (1, 0)),
        "a fill of a key that the pass read as a miss: {missed:?}"
    );
    assert_eq!(
        judged(&missing, &unowed(&[2]), passing()),
        passes,
        "premise: the same record passes over the row of its credited key"
    );
    // Two refills acknowledged, of the keys 1 and 2: two rows of one key are rows of two passes, which the
    // ledger does not tell apart, and hold neither of them.
    let two = reuse_record(0..3, &[0]);
    assert_eq!(two.acked, Some(2));
    let doubled = judged(&two, &refilled_rows(0, &[2, 2]), passing());
    assert!(
        uncredited(&doubled, (2, 0)),
        "two rows of key 2: {doubled:?}"
    );
    assert_eq!(
        judged(&two, &refilled_rows(0, &[1, 2]), passing()),
        passes,
        "a row of each credited key"
    );
    // The rule is one of the event, asked where no judgment fails. Over the ledger with no row of the judged
    // start's session a standing verdict that fails prints as it reads, a pass that ended at a hit with other
    // bytes behind its one acknowledged refill fails the cycle, and so does an owed fill that missed: over
    // the ledger whose interrupted session owes the fill of key 4, the same round five keys higher.
    let failing = json!({"ok": false, "reason_code": "check:3"});
    assert_eq!(judged(&equal, &owed_rows(0), failing), fails("check:3"));
    let met = ended_at(reuse_record(0..2, &[0]), 2);
    assert_eq!((met.acked, met.other.as_slice()), (Some(1), &[2][..]));
    assert_eq!(judged(&met, &owed_rows(0), passing()), fails("check:1"));
    let lost = std::collections::BTreeSet::from([4]);
    let report = json!({"missed_fills": 1, "result": passing()});
    let round = raised(&equal, 5);
    let (_, verdict) = ruled_behind(
        &cycle,
        Some(&round),
        &owed_rows(4),
        &lost,
        (passing(), report),
    );
    assert_eq!(
        verdict_of(verdict),
        fails("check:missed-fill"),
        "an owed fill that missed fails the cycle ahead of the rule on the refill's rows"
    );
}

#[test]
fn behind_late_a_credited_key_that_the_standing_check_missed_fails_the_cycle_and_counts_once() {
    let reached = Some(asked_record(Some(2), 0, Some(counted_late(1, 1, false))));
    let cycle = interrupted(reached, Some((Form::Settled, 2)));
    // Five fills of the interrupted session, of the keys 0 to 4, of which its record owes the first four, and
    // behind them the row of the one refill that the judged start's `reuse` had acknowledged, of `refilled`.
    let rows = |refilled: u64| {
        let mut ledger = refilled_rows(0, &[refilled]);
        let fifth = super::super::cell::ledger::Line {
            key: 4,
            ..ledger.lines[0]
        };
        ledger.lines.insert(4, fifth);
        for (seq, line) in (0..).zip(&mut ledger.lines) {
            line.seq = seq;
        }
        ledger
    };
    // The round of the judged start: five exact hits, of which the owner acknowledged the refill of `key` alone,
    // so the record credits that key and names each other one in `unacked`.
    let crediting = |key: u64| {
        let unacked: Vec<u64> = (0..5).filter(|other| *other != key).collect();
        let mut record = reuse_record(0..5, &unacked);
        // The pass began behind the five fills of the interrupted session.
        record.pass[0] = 5;
        assert_eq!((record.exact, record.acked), (5, Some(1)));
        record
    };
    // What `ruled` returns over the rows with the refill of `refilled`, where the round credits `credited`,
    // the first reads of the
    // standing check missed `missed` and that check counts as many missed fills: the verdict, the report's
    // counts of the misses it noted, of those that fail and of those that pass, and the keys it names.
    let judged_over = |credited: u64, refilled: u64, missed: &[u64]| {
        let missed: std::collections::BTreeSet<u64> = missed.iter().copied().collect();
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": missed.len(), "result": result});
        let (record, ledger) = (crediting(credited), rows(refilled));
        let standing = (result, report);
        let (report, verdict) = ruled_behind(&cycle, Some(&record), &ledger, &missed, standing);
        let verdict = verdict.map(|result| (result["ok"].clone(), result["reason_code"].clone()));
        let counts = ["missed_noted", "missed_failing", "missed_passing"];
        let counts = counts.map(|member| report[member].clone());
        (verdict, counts, report.get("missed_refilled").cloned())
    };
    let judged = |credited: u64, missed: &[u64]| judged_over(credited, credited, missed);
    let passes = || Ok((json!(true), json!("opened warm")));
    let fails = || Ok((json!(false), json!("check:missed-fill")));
    assert_eq!(
        judged(4, &[4]),
        (fails(), [json!(1), json!(1), json!(0)], Some(json!([4]))),
        "key 4, whose fill the interrupted session does not owe: the round had its refill acknowledged and \
         the standing check missed it, so the cycle fails and the report names the key"
    );
    // The same key where an earlier check of the start read its miss and recorded it, and this check's own
    // read found it. The pass's span is the one that the ledger holds: the five fills of the interrupted
    // session stand ahead of it, and the row of its one refill is the sixth. `at` is the count of the ledger's
    // rows that the earlier check read.
    let recorded = |at: u64| {
        let none = std::collections::BTreeSet::new();
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let (mut record, ledger) = (crediting(4), rows(4));
        record.pass = [5, 6];
        assert_eq!(
            ledger.lines.len(),
            6,
            "premise: the pass's refill is the sixth row"
        );
        let earlier = [(4, at)].into();
        let opens = [(cycle.ordinal, SESSION), (cycle.ordinal + 1, SESSION + 1)];
        let (report, verdict) = ruled(
            (std::slice::from_ref(&cycle), &opens),
            Some(&record),
            (&ledger, STREAM, None),
            (&none, &earlier),
            (result, report),
        );
        let verdict = verdict.map(|result| (result["ok"].clone(), result["reason_code"].clone()));
        let counts = ["missed_noted", "missed_failing", "missed_passing"];
        let counts = counts.map(|member| report[member].clone());
        (verdict, counts, report.get("missed_refilled").cloned())
    };
    // At the pass's last row and later the miss was read behind the pass.
    for behind in [6, 7] {
        assert_eq!(
            recorded(behind),
            (fails(), [json!(0), json!(1), json!(0)], Some(json!([4]))),
            "key 4 where the record of the start's checks names a miss that was read at {behind} rows, \
             behind the pass, and this check's read found it: the cycle fails as it failed at the check \
             that read the miss"
        );
    }
    // A miss that a check read ahead of the pass is the one that the pass refilled: the acknowledged refill
    // came behind it, so nothing was lost behind that refill. A rule that charges each recorded key that the
    // pass credits fails this cycle, which passed ahead of the record.
    assert_eq!(
        recorded(5),
        (passes(), [json!(0), json!(0), json!(1)], None),
        "key 4 where the recorded miss was read one row ahead of the pass's last: the pass's refill answers \
         it, the miss passes and the report names no key"
    );
    assert_eq!(
        judged(3, &[4]),
        (passes(), [json!(1), json!(0), json!(1)], None),
        "the same miss where the round names key 4 in `unacked` and credits key 3: no recovery owes the \
         fill of key 4 and no refill of it was acknowledged, so the miss passes and the report names no key"
    );
    assert_eq!(
        judged(4, &[]),
        (passes(), [json!(0), json!(0), json!(0)], None),
        "the round that credits key 4 and a standing check that missed no key: the cycle passes"
    );
    assert_eq!(
        judged(2, &[2]),
        (fails(), [json!(1), json!(1), json!(0)], Some(json!([2]))),
        "key 2, whose fill the interrupted session owes and whose refill the round had acknowledged: the \
         miss fails the cycle and counts once"
    );
    // The record's word alone charges no miss. The round credits key 4 and the ledger holds the refill of
    // key 3 in its place: the miss of key 4, which no recovery owes, charges nobody, and the cycle is no
    // result by the rule on the refill's rows.
    let (verdict, counts, named) = judged_over(4, 3, &[4]);
    let unbacked = verdict.expect_err("a credited miss with no row of its refill");
    assert!(
        unbacked.contains("counts 1 refills acknowledged")
            && unbacked.contains("holds a fill of 0 of those keys"),
        "{unbacked}"
    );
    assert_eq!(
        (counts, named),
        ([json!(1), json!(0), json!(1)], None),
        "the miss of key 4 is noted and passes, and the report names no key"
    );
    assert_eq!(
        judged_over(4, 3, &[4, 2]),
        (fails(), [json!(2), json!(1), json!(1)], None),
        "the same record beside the miss of key 2, whose fill the interrupted session owes: that loss \
         fails the cycle by itself"
    );
}

#[test]
fn a_mark_of_late_on_an_earlier_start_is_read_for_a_judged_start_with_no_instant_and_no_mark_reads_none()
 {
    // No start holds a mark: the judged start keeps what the read of its own armed record gives it.
    let plain = Cycle::new();
    plain.started(1, &Given::default());
    plain.started(2, &Given::default());
    assert_eq!(late_marked(plain.dir(), plain.base(), 2), Ok(None));
    // An armed record of `late` at the start below the judged one, which the read of the judged start's own
    // armed record does not see.
    let armed = Cycle::new();
    armed.started(1, &late(TIMEOUT_US));
    armed.started(2, &Given::default());
    let marked = late_marked(armed.dir(), armed.base(), 2).unwrap();
    let wanted = "start 1 was armed with late, and start 2 stands behind no interrupted start";
    assert_eq!(marked.as_deref(), Some(wanted));
    // The counts of `late` in that start's owner's record, beside no armed record; the same record with no
    // counts is no mark.
    let counted = Cycle::new();
    counted.started(1, &Given::default());
    counted.started(2, &Given::default());
    let name = record_name("instant", 1);
    let put =
        |record: &Record| state::publish(counted.dir(), &name, line(record).as_bytes()).unwrap();
    put(&asked_record(Some(1), 0, Some(counted_late(1, 0, false))));
    let marked = late_marked(counted.dir(), counted.base(), 2).unwrap();
    let wanted = "start 1 has an owner's record that keeps the counts of late, and start 2 stands behind no \
                  interrupted start";
    assert_eq!(marked.as_deref(), Some(wanted));
    put(&asked_record(Some(1), 0, None));
    assert_eq!(late_marked(counted.dir(), counted.base(), 2), Ok(None));
}

#[test]
fn the_lowest_marked_start_is_named_by_its_armed_record_first_and_a_listing_that_fails_is_refused()
{
    let counts = line(&asked_record(Some(1), 0, Some(counted_late(1, 0, false))));
    let instant = record_name("instant", 1);
    let rising = Cycle::new();
    rising.started(1, &Given::default());
    state::publish(rising.dir(), &instant, counts.as_bytes()).unwrap();
    rising.started(2, &late(TIMEOUT_US));
    rising.started(3, &Given::default());
    let marked = late_marked(rising.dir(), rising.base(), 3).unwrap();
    let wanted = "start 1 has an owner's record that keeps the counts of late, and start 3 stands behind no \
                  interrupted start";
    assert_eq!(
        marked.as_deref(),
        Some(wanted),
        "the counts at start 1 stand below the armed record of start 2"
    );
    let both = Cycle::new();
    both.started(1, &late(TIMEOUT_US));
    state::publish(both.dir(), &instant, counts.as_bytes()).unwrap();
    both.started(2, &Given::default());
    let marked = late_marked(both.dir(), both.base(), 2).unwrap();
    let wanted = "start 1 was armed with late, and start 2 stands behind no interrupted start";
    assert_eq!(marked.as_deref(), Some(wanted), "one start with both marks");
    let above = Cycle::new();
    above.started(1, &Given::default());
    above.started(2, &late(TIMEOUT_US));
    assert_eq!(
        late_marked(above.dir(), above.base(), 1),
        Ok(None),
        "a mark above the judged start is none of its history"
    );
    for kind in ["armed", "instant"] {
        let unlisted = Cycle::new();
        unlisted.started(1, &Given::default());
        unlisted.started(2, &Given::default());
        std::fs::write(unlisted.dir().join(format!("cell-{kind}.x")), b"").unwrap();
        assert_eq!(
            late_marked(unlisted.dir(), unlisted.base(), 2),
            Err(format!("the {kind} records: InvalidData")),
            "a name under the records' prefix that holds no ordinal fails the listing"
        );
    }
}

#[test]
fn a_check_of_a_distant_last_start_reads_the_marks_of_late_from_the_records_that_stand() {
    // A distant `last` tests whether `late_marked` meets the child's 20-second deadline by
    // reading only the listed `armed` and `instant` starts at or below `last`.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::late_completion_tests::a_check_of_a_distant_last_start_reads_the_marks_of_late_from_the_records_that_stand",
        Duration::from_secs(20),
        checks_behind_a_distant_last_start,
    );
}

fn checks_behind_a_distant_last_start() {
    use super::super::cell::exercise::{Ended, end_record};
    let given = Given::default();
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let delay = Delay::of(LATENCY);
    let started = |ordinal: u64| Started {
        ordinal,
        given: &given,
        boot: None,
        counts: None,
    };
    let (first, sent) = tenure(&cycle, (&mut rig, &mut doubled), started(1), &delay, |_| {
        fill(exercise, &given)
    });
    assert_eq!(
        (first.open, &first.stopped, sent),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "start 1 fills and stops clean: {first:?}"
    );
    let end = end_record(base, 1, Ended::Clean);
    state::publish(dir, &record_name("end", 1), end.as_bytes()).unwrap();
    let far = 1 << 40;
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let read = |(exit, out): (i32, String)| (exit, tagged(&out, "RESULT"), check_report(dir, far));
    let (second, (unmarked, lodged, marked)) = tenure(
        &cycle,
        (&mut rig, &mut doubled),
        started(far),
        &delay,
        |_| {
            let unmarked = read(check(exercise));
            // Start 1 as a start that was given `late` leaves its records: the armed record alone.
            super::crash_tests::unworded(dir, 1);
            let lodged = Armed::lodged(dir, base, 1, &late(TIMEOUT_US));
            (unmarked, lodged, read(check(exercise)))
        },
    );
    assert_eq!(
        (second.open, &second.stopped, lodged),
        (Opened::Warm, &Stopped::Clean, Ok(())),
        "the distant start opens behind the clean stop of start 1: {second:?}"
    );
    let (exit, result, report) = &unmarked;
    let ok = result.as_ref().and_then(|result| result["ok"].as_bool());
    assert_eq!(
        (
            *exit,
            ok,
            report.get("no_result"),
            report.get("interrupted")
        ),
        (0, Some(true), None, None),
        "no start holds a mark of late: the standing lines pass, and the report holds no member of the \
         crash: {unmarked:?}"
    );
    assert!(
        no_result(
            &marked,
            "start 1 was armed with late, and start 1099511627776 stands behind no interrupted start"
        ),
        "the mark of start 1 is named across the gap to the judged start: {marked:?}"
    );
}

/// A connection to an owner whose open dropped the entries of earlier processes: the first read of each key
/// is answered as a miss, and every later request is the owner's own answer.
struct Dropped<C>(C, std::collections::BTreeSet<u64>);

impl<C: Call> Call for Dropped<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.0.call(request)?;
        if request.op == Op::Get && self.1.insert(request.key) {
            reply.replied = Replied::Miss;
        }
        Ok(reply)
    }
}

/// A clean restart whose open dropped its old entries passes, also beside the record of the keys that its
/// check refilled. Start 1 fills the pattern and stops clean. Start 2 stands behind no interrupted start, and
/// its open reads as a warm load under an untrusted reading of the segment clock that installed none of the
/// entries and omitted them all, so the standing check refills each key of start 1's session that misses. The
/// first check's connection answers the first read of each key as a miss, as an owner whose open dropped the
/// entries does: the check records the keys, refills them and passes. The second
/// check reads a hit of each and passes as well, with the record on disk: the fills that the keys missed were
/// of start 1's session, and a tenure behind no interruption is charged for the fills of its own session
/// alone. A judgment that charges such a tenure with each fill of the clean tenures below it fails both
/// checks with `check:missed-fill`.
#[test]
fn a_clean_restart_whose_open_dropped_its_old_entries_passes_twice_beside_the_record_of_its_refill()
{
    use super::super::cell::exercise::{Ended, end_record};
    let given = Given::default();
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let delay = Delay::of(LATENCY);
    let started = |ordinal: u64| Started {
        ordinal,
        given: &given,
        boot: None,
        counts: None,
    };
    let (first, sent) = tenure(&cycle, (&mut rig, &mut doubled), started(1), &delay, |_| {
        fill(exercise, &given)
    });
    assert_eq!(
        (first.open, &first.stopped, sent),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "start 1 fills and stops clean: {first:?}"
    );
    let end = end_record(base, 1, Ended::Clean);
    state::publish(dir, &record_name("end", 1), end.as_bytes()).unwrap();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let read = |(exit, result): (i32, Value)| (exit, result["ok"].clone(), check_report(dir, 2));
    let (second, (key, rows, checks, noted)) =
        tenure(&cycle, (&mut rig, &mut doubled), started(2), &delay, |_| {
            let held = Book::open(dir, &exercise.header()).unwrap();
            let ledger = held.expect("the fill's ledger").0;
            let (keys, rows) = (filled(&ledger), ledger.lines.len());
            // The cycle's records as a cycle under the segment clock states them: the clock's mark, the cold
            // open of start 1 with a reading that was not taken, and the open of start 2 as a warm load under
            // an untrusted reading that omitted each entry.
            let clocked = |ordinal: u64, reading: &str, reason: Option<&str>, load: Value| {
                let name = record_name("open", ordinal);
                let text = state::read(dir, &name).unwrap().expect("the open record");
                let mut open: Value = serde_json::from_str(text.trim_end()).unwrap();
                open["clock"] =
                    json!({"provider": "segment", "reading": reading, "reason": reason});
                open["load"] = load;
                state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
            };
            let mark = super::super::cell::rules::Clock::mark();
            state::publish(dir, super::super::cell::rules::CLOCK_MARK, mark.as_bytes()).unwrap();
            clocked(1, "unread", None, Value::Null);
            let load =
                json!({"installed": 0, "omitted": keys.len(), "cause": null, "reason": null});
            clocked(2, "untrusted", Some("UnorderedWriter"), load);
            let key: Vec<u64> = keys.iter().map(|(key, _)| *key).collect();
            let first = read(check_through(exercise, |exercise, acts, opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Dropped(call, std::collections::BTreeSet::new()))
            }));
            let noted = state::read(dir, &record_name("missed", 2)).unwrap();
            let (exit, out) = check(exercise);
            let result = tagged(&out, "RESULT").unwrap_or(Value::Null);
            (key, rows, [first, read((exit, result))], noted)
        });
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    let noted: Value =
        serde_json::from_str(noted.expect("the record of the missed keys").trim_end())
            .expect("a record");
    let recorded: std::collections::BTreeMap<u64, usize> =
        serde_json::from_value(noted["keys"].clone()).expect("the keys with their rows");
    assert_eq!(
        recorded,
        key.iter().map(|key| (*key, rows)).collect(),
        "premise: the first check recorded each key of start 1's session, which it missed and refilled"
    );
    for (which, (exit, ok, report)) in ["first", "second"].into_iter().zip(&checks) {
        assert_eq!(
            (*exit, ok, report.get("missed_carried")),
            (0, &json!(true), None),
            "the {which} check of a clean restart that dropped its old entries: {report}"
        );
    }
}

#[test]
fn settle_exits_2_where_the_state_directory_lacks_the_entries_it_reserves() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), cycle.base());
    cycle.started(1, &late(TIMEOUT_US));
    opened(&cycle, 1, SESSION);
    // One entry short of the scan's budget: the scans of the cycle's records still pass, and the room that
    // `settle` reserves for its record and its ask is not there.
    let scan = super::super::cell::exercise::SCAN_ENTRIES;
    let held = std::fs::read_dir(dir).unwrap().count();
    for pad in held..scan - 1 {
        std::fs::write(dir.join(format!("pad.{pad}")), b"").unwrap();
    }
    let owner = Answering::of(dir, &[0]);
    let waited = scripted(&owner, &[], 1_000, |waiting, out| {
        settling(base, own_euid(), Form::Killed, waiting, out)
    });
    let record: Option<Settled> = recorded(dir, "settle", 1, base).unwrap();
    assert_eq!(
        (
            waited.exit,
            waited.out.as_str(),
            owner.answered.get(),
            record
        ),
        (2, "", 0, None),
        "settle refuses ahead of its ask and writes nothing"
    );
    assert!(scan - held > super::late_completion::SETTLE_RESERVE);
    for pad in scan - 1 - super::late_completion::SETTLE_RESERVE..scan - 1 {
        std::fs::remove_file(dir.join(format!("pad.{pad}"))).unwrap();
    }
    let waited = scripted(&owner, &[], 1_000, |waiting, out| {
        settling(base, own_euid(), Form::Killed, waiting, out)
    });
    assert_eq!(
        (waited.exit, owner.answered.get()),
        (0, 1),
        "with the reserved entries free it asks and takes the record: {}",
        waited.out
    );
}

/// The owner's record of start `ordinal` in answer to one ask, under the session of that start's open record.
fn asked_of(dir: &Path, base: &super::super::cell::inputs::Base, ordinal: u64) -> Record {
    let opened = super::super::cell::exercise::opening(dir, ordinal, base).unwrap();
    let session = opened.and_then(|(opening, _)| opening.session);
    let session = session.expect("an open record that names a session");
    let limit_us = clock_us().unwrap() + 20_000_000;
    let pause = &mut std::thread::sleep;
    super::crash::answer(
        (dir, base, ordinal),
        session,
        (&mut clock_us, limit_us),
        pause,
    )
    .unwrap()
}

/// `quiesced` asks the owner of start 1 until its record names no command outstanding, and returns that record.
fn quiesced(dir: &Path, base: &super::super::cell::inputs::Base) -> Record {
    let begun = Reading::now();
    loop {
        let record = asked_of(dir, base, 1);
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
    // The wire's own wait of 5 s holds both acts. A wait of 1 s ends the get as the wire ends an act past its
    // wait. The fill behind it ends on the owner's answer that the upload did not publish, ahead of any wait,
    // or in a rare run at that wait with the wire's error for an upload whose outcome it does not know.
    for wait_us in [None, Some(1_000_000)] {
        let given = late(TIMEOUT_US);
        let cycle = Cycle::new();
        let (exercise, acts) = (&cycle.exercise, &cycle.acts);
        let (dir, base) = (cycle.dir(), cycle.base());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let counts = Rc::new(Counts::against(TIMEOUT_US));
        // Under the wire's own wait the adapter's reader stands in for a driver's count, which rises by 7
        // behind the wrapper's first reading; under the short wait it reads 0, as the simulated driver does.
        let (mut kept, reports) = match wait_us {
            None => (reporting(&counts), 7),
            Some(_) => (keeping(&counts), 0),
        };
        let delay = Delay::of(LATENCY);
        let log = Rc::new(RefCell::new(Vec::new()));
        PLANT.with(|plant| {
            let mut plant = plant.borrow_mut();
            (plant.wait_us, plant.seen) = (wait_us, Some(Rc::clone(&log)));
        });
        let start = Started {
            ordinal: 1,
            given: &given,
            boot: None,
            counts: Some(Rc::clone(&counts)),
        };
        let (first, (sent, filled_key, answers, record)) =
            tenure(&cycle, (&mut rig, &mut kept), start, &delay, |kill| {
                let sent = fill(exercise, &given);
                // The record that stands at the fill's return is the one its own wait took: no ask is made here.
                let owed =
                    (Record::read(dir, base, 1).unwrap()).expect("the record the fill's wait took");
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
                (sent, (key, version), answers, (owed, record))
            });
        let (owed, record) = record;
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
        assert_eq!(
            (owed.acked, owed.owed),
            (rows, rows),
            "at the fill's return the owner's record counts each act of the pattern as acknowledged and owed"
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
                    got,
                    Ok(Replied::Error),
                    "past the wire's wait a get is answered with an error"
                );
                // The wire counts its wait from its turn's reading of the clock, which can lie ahead of this
                // case's own reading by a part of a turn, so an act that ended at the wait can read a little
                // short of it here.
                let waited = Duration::from_micros(wait_us.unwrap_or_default());
                let at_wait = |span: Duration| span >= waited - waited / 10;
                // The fill behind the get is answered with no acknowledgment, in one of two ways that the
                // wire's log tells apart. Most runs the owner answers that the upload did not publish, ahead
                // of any wait. In a rare run no reply settles the upload inside the wire's wait, and the wire
                // answers an outcome it does not know with its error. A failed connection is neither.
                let ended = log.borrow().last().copied();
                let unpublished = match (&put, ended) {
                    (Ok(Replied::Refused), Some(Wired::Uploaded(UploadOutcome::Failed(_)))) => true,
                    (Ok(Replied::Error), Some(Wired::Uploaded(UploadOutcome::Unknown))) => {
                        at_wait(fill_span)
                    }
                    _ => false,
                };
                assert!(
                    unpublished,
                    "the fill behind it is answered with no acknowledgment: as refused, which is the owner's \
                     answer that the upload did not publish, or with the wire's error at the end of its wait \
                     for an upload whose outcome it does not know: {put:?} {ended:?} {fill_span:?}"
                );
                let slack = wait + Duration::from_secs(2);
                assert!(
                    get_span < slack && fill_span < slack,
                    "the answer comes at the wait's end: {get_span:?} {fill_span:?}"
                );
                assert!(
                    at_wait(get_span),
                    "the get ends at the wire's wait and not ahead of it, less the tenth of the wait that this \
                     case's reading of the clock may lie behind the wire's: {get_span:?}"
                );
                assert_eq!(
                    record.acked, rows,
                    "an act the owner answered with no acknowledgment raises its count of them by none"
                );
            }
        }
        assert_eq!(
            (kept.timeout_us, kept.reports, kept.window_closed),
            (TIMEOUT_US, reports, false),
            "the record states the rise the adapter's reader read behind the wrapper's first reading, and \
             the Report is not delayed: {kept:?}"
        );
    }
}

#[test]
fn a_start_under_a_terminal_delayed_by_300_ms_opens_warm_and_answers_a_get() {
    let given = late(TIMEOUT_US);
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(LATENCY);
    let started = |ordinal, boot| Started {
        ordinal,
        given: &given,
        boot,
        counts: Some(Rc::clone(&counts)),
    };
    let (first, sent) = tenure(
        &cycle,
        (&mut rig, &mut kept),
        started(1, None),
        &delay,
        |kill| {
            let sent = fill(exercise, &given);
            kill.store(true, Ordering::Release);
            sent
        },
    );
    assert_eq!((first.open, sent.0), (Opened::Cold, 0), "{first:?}");
    // The two tenures share one set of counts, so the second start is held to a rise over the first's.
    let before = Keeping::of(Rc::clone(&counts)).stated();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    delay.raise(true);
    let next = started(2, Some(NEXT_BOOT));
    let (second, (met, got)) = tenure(&cycle, (&mut rig, &mut kept), next, &delay, |_| {
        // The record behind the open states what the start's own commands met: the delay.
        let met = asked_of(dir, base, 2);
        let (key, version) = largest_filled(exercise, acts);
        let (_, opening) = last_open(exercise, WORKLOAD).unwrap();
        let mut call = commands::remote(exercise, acts, &opening).unwrap();
        let class = acts.class(key);
        let asked = Reading::now();
        let reply = call.call(Request {
            op: Op::Get,
            key,
            version: 0,
            class,
        });
        let span = asked.elapsed();
        delay.raise(false);
        let exact = match reply.map(|reply| reply.replied) {
            Ok(Replied::Hit {
                bytes,
                judged_error: false,
                ..
            }) => acts.intact(key, version, &bytes),
            _ => false,
        };
        (met, (exact, span))
    });
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "the start's recovery and bring-up end under the delay: {second:?}"
    );
    let met = met.late.expect("the owner keeps the counts");
    assert!(
        met.writes + met.reads > before.writes + before.reads,
        "a command of the second start ended later than the timeout, so that start ran under the delay: \
         {met:?} behind {before:?}"
    );
    assert!(
        got.0,
        "a get under the delay behind the warm open is a hit with the pattern's bytes"
    );
    assert!(
        got.1 >= LATENCY,
        "the get waited on a delayed read: {:?}",
        got.1
    );
}

/// The timeout and the latency of the settled cycle's case, a tenth of the exercise's two values: that cycle
/// sends one round of `reuse` under the delay over 8 keys, and each of its commands takes the latency. The
/// killed cycle's case runs the exercise's own values over 3 keys.
const SCALED_TIMEOUT_US: u64 = TIMEOUT_US / 10;
const SCALED_LATENCY: Duration = Duration::from_millis(30);

/// The cell clock, the wall clock and a real pause, for a command of a cycle that waits.
fn waited(command: impl FnOnce(&mut Waiting<'_>, &mut Vec<u8>) -> i32) -> (i32, String) {
    let mut out = Vec::new();
    let mut waiting = Waiting {
        wall: &mut super::late_completion::wall_us,
        clock: &mut clock_us,
        pause: &mut |pace| std::thread::sleep(pace),
    };
    let exit = command(&mut waiting, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// A connection that answers every read as a miss, as an owner whose recovery lost every fill.
struct Missing<C>(C);

impl<C: Call> Call for Missing<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.0.call(request)?;
        if request.op == Op::Get {
            reply.replied = Replied::Miss;
        }
        Ok(reply)
    }
}

/// `check` through a connection that answers the read of `miss` as a miss and hands back other bytes in each
/// hit of `other`.
fn check_changed(exercise: &Exercise, (miss, other): (Option<u64>, Option<u64>)) -> (i32, Value) {
    check_through(exercise, |exercise, acts, opening| {
        let call = commands::remote(exercise, acts, opening)?;
        Ok(super::crash_tests::Changing {
            call,
            miss,
            other,
            sent: None,
        })
    })
}

/// `check` through the connection `connect` makes.
fn check_through<C: Call>(
    exercise: &Exercise,
    connect: impl FnOnce(&Exercise, &Acts, &Opening) -> Result<C, String>,
) -> (i32, Value) {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let mut out = Vec::new();
    let seams = (commands::answering, connect);
    let held = exercise.clone();
    let exit = checking(
        held,
        (own_euid(), None),
        &seen,
        seams,
        &mut clock_us,
        &mut out,
    );
    let result = tagged(&String::from_utf8(out).unwrap(), "RESULT");
    (exit, result.unwrap_or(Value::Null))
}

#[test]
fn a_settled_cycle_counts_its_late_terminals_inside_the_tenure_and_its_check_judges_every_key() {
    let given = late(SCALED_TIMEOUT_US);
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(SCALED_LATENCY);
    let started = |ordinal, boot| Started {
        ordinal,
        given: &given,
        boot,
        counts: Some(Rc::clone(&counts)),
    };
    let (first, (sent, reused, settled)) = tenure(
        &cycle,
        (&mut rig, &mut kept),
        started(1, None),
        &delay,
        |kill| {
            let sent = fill(exercise, &given);
            let start_us = wall_us();
            delay.raise(true);
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            delay.raise(false);
            delayed(dir, &Delayed::name(base), (start_us, wall_us()), 30);
            let settled =
                waited(|waiting, out| settling(base, own_euid(), Form::Settled, waiting, out));
            kill.store(true, Ordering::Release);
            (sent, reused, settled)
        },
    );
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!((sent.0, reused, settled.0), (0, 0, 0), "{}", settled.1);
    let record = cycle.record(1).expect("the record that settle took");
    assert_eq!(
        tagged(&settled.1, "SETTLED"),
        serde_json::to_value(&record).ok()
    );
    let counted = record.late.expect("the owner keeps the counts");
    assert!(
        counted.writes >= 1 && counted.reads >= 1,
        "the round's writes and reads ended later than the timeout: {counted:?}"
    );
    assert_eq!(
        (
            counted.timeout_us,
            counted.window_closed,
            record.outstanding.total()
        ),
        (SCALED_TIMEOUT_US, false, 0)
    );
    let tally: Reused = recorded(dir, "reuse", 1, base).unwrap().unwrap();
    assert!(
        tally.other.is_empty() && tally.unanswered.is_empty() && tally.unacked.is_empty(),
        "each act of the round is answered inside the wire's wait: {tally:?}"
    );
    assert_eq!(tally.exact, refilled(acts), "one refill of each filled key");
    let rows = cycle.ledger().lines.len() as u64;
    assert_eq!(
        (rows, record.acked),
        (acts.steps().count() as u64 + tally.exact, rows),
        "a row behind each acknowledgment, and the owner counts no other"
    );

    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let next = started(2, Some(NEXT_BOOT));
    let (key, _) = filled(&cycle.ledger())[0];
    let (second, (reused, quiet, checked, changed, round, (lost, restated))) =
        tenure(&cycle, (&mut rig, &mut kept), next, &delay, |_| {
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            let quiet = waited(|waiting, out| quieting(base, own_euid(), waiting, out));
            let checked = check(exercise);
            let changed = check_changed(exercise, (None, Some(key)));
            // The same cycle with another last round. First a round through a connection that answers every
            // read as a miss, and its check through the same: no refill acknowledged and every owed fill
            // missed. Then the first round's record restated: no refill acknowledged, then none and a hit
            // with other bytes, then one refill.
            let round: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
            let name = record_name("reuse", 2);
            let missing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                commands::remote(exercise, acts, opening).map(Missing)
            };
            unreserved(dir, 2);
            let unread = reusing(exercise, own_euid(), missing, &mut clock_us);
            let none: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
            let lost = (unread, none, check_through(exercise, missing));
            // The round's record restated as a reuse writes one: the keys behind the acknowledged refills
            // are the unacknowledged ones. The round read every filled key, so a pass that ended at a hit
            // with other bytes names the last key it read so, and counts one exact hit fewer.
            let states = [(0, false), (0, true), (1, false)];
            let restated = states.map(|(acked, ended)| {
                let mut restated = round.clone();
                let mut exact = restated.keys.clone();
                if ended {
                    restated.other = exact.pop().into_iter().collect();
                }
                restated.exact = exact.len() as u64;
                restated.acked = Some(acked as u64);
                restated.unacked = exact[acked..].to_vec();
                state::publish(dir, &name, line(&restated).as_bytes()).unwrap();
                (check(exercise), check_report(dir, 2)["no_result"].clone())
            });
            (reused, quiet, checked, changed, round, (lost, restated))
        });
    let [(unfilled, unfilled_why), (other, _), (one, _)] = restated;
    let (unread, none, lost) = lost;
    assert_eq!(
        (unread, none.exact, none.acked, none.missed.len() as u64),
        (0, 0, Some(0), refilled(acts)),
        "a round whose every read misses refills nothing: {none:?}"
    );
    assert_eq!(
        (lost.0, lost.1["ok"].as_bool(), &lost.1["reason_code"]),
        (0, Some(false), &json!("check:missed-fill")),
        "no refill acknowledged and every owed fill missed: the cycle is judged and fails"
    );
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    assert_eq!((reused, quiet.0), (0, 0), "{}", quiet.1);
    assert!(tagged(&quiet.1, "QUIET").is_some(), "{}", quiet.1);
    assert_eq!(
        (unfilled.0, tagged(&unfilled.1, "RESULT")),
        (1, None),
        "a cycle whose last reuse had no refill acknowledged is no result: {}",
        unfilled.1
    );
    assert!(
        (unfilled_why.as_str()).is_some_and(|why| why.contains("had no refill acknowledged")),
        "the restated round is one a reuse writes, and the cycle is no result by the rule of the event: \
         {unfilled_why}"
    );
    let judged = tagged(&other.1, "RESULT").expect("a RESULT line behind a hit with other bytes");
    assert_eq!(
        (other.0, judged["ok"].as_bool(), &judged["reason_code"]),
        (0, Some(false), &json!("check:1")),
        "a last reuse that ended at a hit with other bytes is judged and fails, with no refill \
         acknowledged: {}",
        other.1
    );
    let acknowledged = tagged(&one.1, "RESULT").expect("a RESULT line behind one refill");
    assert_eq!(
        (one.0, acknowledged["ok"].as_bool()),
        (0, Some(true)),
        "one refill of several acknowledged makes the cycle a result: {}",
        one.1
    );
    assert_eq!(
        (round.exact, round.acked),
        (refilled(acts), Some(refilled(acts))),
        "the second tenure's round reads each filled key exact and has each refill acknowledged: {round:?}"
    );
    assert!(
        round.missed.is_empty() && round.unanswered.is_empty() && round.unacked.is_empty(),
        "{round:?}"
    );
    assert_eq!(
        round.keys.len() as u64,
        round.exact,
        "premise: the restated rounds name each key the round read exact"
    );
    let result = tagged(&checked.1, "RESULT").expect("a RESULT line");
    assert_eq!(
        (checked.0, result["ok"].as_bool()),
        (0, Some(true)),
        "{}",
        checked.1
    );
    assert_eq!(
        (
            changed.0,
            changed.1["ok"].as_bool(),
            &changed.1["reason_code"]
        ),
        (0, Some(false), &json!("check:1")),
        "a refilled key whose bytes differ from the pattern's fails the cycle"
    );
    let report = cycle.report(2);
    let stated = [
        "interrupted",
        "instant",
        "settle",
        "late_writes",
        "late_reads",
    ];
    assert_eq!(
        stated.map(|member| report[member].clone()),
        [
            json!(1),
            json!("late"),
            json!("settled"),
            json!(counted.writes),
            json!(counted.reads)
        ]
    );
    assert_eq!(
        (&report["window_closed"], &report["missed_noted"]),
        (&json!(false), &report["missed_fills"]),
        "{report}"
    );
    assert_eq!(
        (
            &report["reuse_refilled"],
            &report["reuse_unanswered"],
            &report["reuse_unacked"]
        ),
        (&json!(1), &json!(0), &json!(refilled(acts) - 1)),
        "the report counts the restated round, one refill acknowledged and each other left with no \
         acknowledgment: {report}"
    );
}

/// The boot of a third start, behind the kill of the second.
const LAST_BOOT: &str = "6f2a9a1c-0000-4000-8000-0000000000b3";

/// A cycle of three starts that are each armed with `late`, the first two interrupted. The reuse of start 2 names
/// one missed key, and the `check` of start 3 judges that miss as the `check` of start 2 would have: by the late
/// order over the record of start 1 and the settle record over it. In both rows the record of start 1 meets no
/// precondition of its form, which the late order asks last and only of a cycle in which nothing fails. Where
/// the miss is of a fill that start 1 owes, the cycle fails with `check:missed-fill`. Where the record of start 1
/// counts no act as owed, the miss passes, and the cycle reads as its standing verdict reads.
#[test]
fn a_miss_that_the_reuse_of_an_earlier_late_start_names_is_judged_by_the_late_order_over_that_start_s_records()
 {
    let given = late(SCALED_TIMEOUT_US);
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(SCALED_LATENCY);
    let started = |ordinal, boot| Started {
        ordinal,
        given: &given,
        boot,
        counts: Some(Rc::clone(&counts)),
    };
    // One round of `reuse` under the delay, whose read of `miss` is answered as a miss, and the `settle` of the
    // form `settled` behind it: what a tenure of the exercise runs ahead of its kill.
    let round = |miss: Option<u64>| {
        let missing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            let (other, sent) = (None, None);
            Ok(super::crash_tests::Changing {
                call,
                miss,
                other,
                sent,
            })
        };
        let start_us = wall_us();
        delay.raise(true);
        let reused = reusing(exercise, own_euid(), missing, &mut clock_us);
        delay.raise(false);
        delayed(dir, &Delayed::name(base), (start_us, wall_us()), 30);
        let settled =
            waited(|waiting, out| settling(base, own_euid(), Form::Settled, waiting, out));
        (reused, settled)
    };
    let first = started(1, None);
    let (first, (sent, ran)) = tenure(&cycle, (&mut rig, &mut kept), first, &delay, |kill| {
        let ran = (fill(exercise, &given), round(None));
        kill.store(true, Ordering::Release);
        ran
    });
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!((sent.0, ran.0, ran.1.0), (0, 0, 0), "{}", ran.1.1);
    let (key, _) = filled(&cycle.ledger())[0];
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let second = started(2, Some(NEXT_BOOT));
    let (second, ran) = tenure(&cycle, (&mut rig, &mut kept), second, &delay, |kill| {
        let ran = round(Some(key));
        kill.store(true, Ordering::Release);
        ran
    });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    assert_eq!((ran.0, ran.1.0), (0, 0), "{}", ran.1.1);
    let named: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        named.missed,
        vec![key],
        "premise: the reuse of start 2 names the one key as missed: {named:?}"
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    // The record of start 1 as a tenure with no late terminal leaves it, counting `owed` of its acknowledged
    // acts as owed, with the settle record that took it: the form `settled` over 0 late writes and reads.
    let record = cycle.record(1).expect("the record that settle took");
    let settle: Settled = recorded(dir, "settle", 1, base).unwrap().unwrap();
    let third = started(3, Some(LAST_BOOT));
    let (third, (reused, rows)) = tenure(&cycle, (&mut rig, &mut kept), third, &delay, |_| {
        let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
        let restated = |owed: u64| {
            let mut record = record.clone();
            let late = record.late.as_mut().expect("the owner keeps the counts");
            (late.writes, late.reads, record.owed) = (0, 0, owed);
            let settle = Settled {
                record_sha256: digest(&record),
                ..settle.clone()
            };
            state::publish(dir, &record_name("instant", 1), line(&record).as_bytes()).unwrap();
            state::publish(dir, &record_name("settle", 1), line(&settle).as_bytes()).unwrap();
            let unmet = super::late_completion::unreached(1, &record, Some(&settle));
            (check(exercise), check_report(dir, 3), unmet)
        };
        (reused, [record.owed, 0].map(restated))
    });
    assert_eq!(
        (third.open, &third.stopped, reused),
        (Opened::Warm, &Stopped::Clean, 0),
        "{third:?}"
    );
    let [(owed, owed_report, unmet), (passing, passing_report, _)] = rows;
    assert!(
        unmet.is_some_and(|why| why.contains("counts 0 late writes and reads")),
        "premise: the record of start 1 meets no precondition of its form"
    );
    let result = tagged(&owed.1, "RESULT").expect("a RESULT line behind the owed miss");
    assert_eq!(
        (owed.0, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:missed-fill")),
        "the miss of a fill that start 1 owes fails the cycle, whatever the event's rule names of start 1: {}",
        owed.1
    );
    assert_eq!(
        (&owed_report["no_result"], &owed_report["missed_carried"]),
        (&Value::Null, &json!(1)),
        "{owed_report}"
    );
    let told = passing_report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (passing.0, tagged(&passing.1, "RESULT")),
        (1, None),
        "the record of start 1 restated to count no act as owed, where its fill ended only once each act \
         was owed: the answer lowers no debt, the recorded miss is excused by no record, and the cycle is \
         no result: {}",
        passing.1
    );
    assert!(
        told.contains("is an answer that counts 0 owed acts") && told.contains("lowers no debt"),
        "{passing_report}"
    );
    assert_eq!(
        passing_report.get("missed_carried"),
        None,
        "{passing_report}"
    );
}

#[test]
fn a_killed_cycle_takes_its_record_inside_the_delay_and_its_check_reads_behind_the_delay_s_end() {
    let given = late(TIMEOUT_US);
    let cycle = Cycle::of(3);
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(LATENCY);
    let started = |ordinal, boot| Started {
        ordinal,
        given: &given,
        boot,
        counts: Some(Rc::clone(&counts)),
    };
    let latency_ms = LATENCY.as_millis() as u64;
    let (first, (sent, reused, asked)) = tenure(
        &cycle,
        (&mut rig, &mut kept),
        started(1, None),
        &delay,
        |kill| {
            let sent = fill(exercise, &given);
            let start_us = wall_us();
            delay.raise(true);
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            let asked =
                waited(|waiting, out| settling(base, own_euid(), Form::Killed, waiting, out));
            kill.store(true, Ordering::Release);
            delay.raise(false);
            delayed(dir, &Delayed::name(base), (start_us, wall_us()), latency_ms);
            (sent, reused, asked)
        },
    );
    assert!(matches!(first.stopped, Stopped::Unproven(_)), "{first:?}");
    assert_eq!((sent.0, reused, asked.0), (0, 0, 0), "{}", asked.1);
    let record = cycle.record(1).expect("the record that settle took");
    assert_eq!(
        tagged(&asked.1, "ASKED"),
        serde_json::to_value(&record).ok()
    );
    let held = &record.outstanding;
    assert!(
        held.payload_writes + held.metadata_commands >= 1,
        "the ask behind the round's last acknowledgment finds a write on its way: {record:?}"
    );
    let settled: Settled = recorded(dir, "settle", 1, base).unwrap().unwrap();
    assert_eq!(
        (settled.settle, Some(settled.ask)),
        (Form::Killed, record.ask)
    );
    let rows = cycle.ledger().lines.len() as u64;
    assert_eq!(rows, record.acked, "a row behind each acknowledgment");

    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let next = started(2, Some(NEXT_BOOT));
    let quiet_us = Delayed::read(dir, base).unwrap().quiet_us().unwrap();
    let (key, _) = filled(&cycle.ledger())[0];
    let (second, (reused, quiet, behind, checked, changed)) =
        tenure(&cycle, (&mut rig, &mut kept), next, &delay, |_| {
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            let quiet = waited(|waiting, out| quieting(base, own_euid(), waiting, out));
            let behind = wall_us() >= quiet_us;
            let changed = check_changed(exercise, (None, Some(key)));
            (reused, quiet, behind, check(exercise), changed)
        });
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    assert_eq!((reused, quiet.0, behind), (0, 0, true), "{}", quiet.1);
    let round: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (round.exact, round.acked),
        (refilled(acts), Some(refilled(acts))),
        "the next tenure fills over each filled key, and the owner acknowledges each refill: {round:?}"
    );
    assert!(
        round.missed.is_empty() && round.unanswered.is_empty() && round.unacked.is_empty(),
        "{round:?}"
    );
    assert_eq!(
        (
            changed.0,
            changed.1["ok"].as_bool(),
            &changed.1["reason_code"]
        ),
        (0, Some(false), &json!("check:1")),
        "a refilled key whose bytes differ from the pattern's fails the cycle of this form too"
    );
    let result = tagged(&checked.1, "RESULT").expect("a RESULT line");
    assert_eq!(
        (checked.0, result["ok"].as_bool()),
        (0, Some(true)),
        "{}",
        checked.1
    );
    let report = cycle.report(2);
    assert_eq!(
        (&report["settle"], &report["no_result"], &report["result"]),
        (&json!("killed"), &Value::Null, &result),
        "{report}"
    );
    let filled_keys = filled(&cycle.ledger()).len() as u64;
    assert_eq!(
        filled_keys,
        refilled(acts),
        "premise: the round covers each filled key"
    );
}

/// A connection that answers the read of `unread` with an error and the refill of each key of `unfilled` with
/// the word beside it, as the owner answers an act past its wait: a get with an error, a fill with an error or
/// a refusal. It hands every other request to the connection it holds.
struct Erring<C> {
    call: C,
    session: u64,
    unread: Option<u64>,
    unfilled: Vec<(u64, Replied)>,
    /// The key whose refill the connection fails with an error of its own.
    failing: Option<u64>,
    /// The key whose refill is answered as refused under another session than the open record's.
    foreign: Option<u64>,
}

impl<C: Call> Call for Erring<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if request.op == Op::Fill && Some(request.key) == self.failing {
            return Err("the connection of this case fails the refill".to_owned());
        }
        if request.op == Op::Fill && Some(request.key) == self.foreign {
            return Ok(Reply {
                session: self.session + 1,
                replied: Replied::Refused,
            });
        }
        let answered = match request.op {
            Op::Get => (Some(request.key) == self.unread).then_some(Replied::Error),
            Op::Fill => (self.unfilled.iter())
                .find(|(key, _)| *key == request.key)
                .map(|(_, replied)| replied.clone()),
            Op::Invalidate => None,
        };
        match answered {
            Some(replied) => Ok(Reply {
                session: self.session,
                replied,
            }),
            None => self.call.call(request),
        }
    }
}

/// What one run of the reuse case adds to the answers its connection scripts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Twist {
    Plain,
    /// The connection fails the first key's refill with an error of its own.
    Failing,
    /// The first key's refill is answered as refused under another session than the open record's.
    Foreign,
    /// The start was given no instant, and an armed record of another instant than `late` stands for it.
    Armed,
    /// The second key's hit comes back with other bytes than the pattern's.
    Changed,
}

#[test]
fn a_reuse_behind_late_goes_on_past_an_error_and_takes_no_row_for_it_and_any_other_reuse_ends_at_it()
 {
    // Behind `late` the pass goes on past each act with no acknowledgment. Behind no instant it ends at the
    // first one: at an unanswered read, and with every read answered at a refill answered with either word;
    // so it does behind a start whose armed record names another instant. Behind `late` too, a refill that
    // the connection fails ends the pass, and its record counts no refill; and so does a refill answered
    // under another session, whatever the answer reads. A round under the delay that reads a hit with other
    // bytes ends there with exit 0 at its own step and names the key; the tolerant run is its counterpart.
    let words = [Replied::Refused, Replied::Error];
    let exchanged = [Replied::Error, Replied::Refused];
    let runs = [
        (late(TIMEOUT_US), true, words.clone(), Twist::Plain),
        (Given::default(), true, words.clone(), Twist::Plain),
        (Given::default(), false, words.clone(), Twist::Plain),
        (Given::default(), false, exchanged, Twist::Plain),
        (Given::default(), true, words.clone(), Twist::Armed),
        (late(TIMEOUT_US), false, words.clone(), Twist::Failing),
        (late(TIMEOUT_US), false, words.clone(), Twist::Changed),
        (late(TIMEOUT_US), false, words, Twist::Foreign),
    ];
    for (given, unread, [second, third], twist) in runs {
        let tolerant = given.instant == Some(Instant::Late);
        let cycle = Cycle::new();
        let exercise = &cycle.exercise;
        let (dir, base) = (cycle.dir(), cycle.base());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let counts = Rc::new(Counts::against(TIMEOUT_US));
        let mut kept = keeping(&counts);
        let start = Started {
            ordinal: 1,
            given: &given,
            boot: None,
            counts: tolerant.then(|| Rc::clone(&counts)),
        };
        let delay = Delay::of(LATENCY);
        let (first, (keys, (rows, session), reused, record)) =
            tenure(&cycle, (&mut rig, &mut kept), start, &delay, |kill| {
                assert_eq!(fill(exercise, &given).0, 0);
                let held = Book::open(dir, &exercise.header()).unwrap().unwrap().0;
                let (keys, rows) = (filled(&held), held.lines.len() as u64);
                let session = held.lines.last().map(|line| line.session);
                if twist == Twist::Armed {
                    let streaming = Given {
                        instant: Some(Instant::Streaming),
                        ..Given::default()
                    };
                    // The start's records as a start that was given `streaming` leaves them.
                    let last = super::super::cell::exercise::last_start(dir).unwrap();
                    super::crash_tests::unworded(dir, last);
                    let armed = Armed::lodged(dir, &exercise.base, last, &streaming);
                    assert_eq!(armed, Ok(()), "the armed record of another instant");
                }
                let erring = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    let call = super::crash_tests::Changing {
                        call: commands::remote(exercise, acts, opening)?,
                        miss: None,
                        other: (twist == Twist::Changed).then_some(keys[1].0),
                        sent: None,
                    };
                    Ok(Erring {
                        call,
                        session: opening.session.unwrap(),
                        unread: unread.then_some(keys[0].0),
                        unfilled: vec![(keys[1].0, second.clone()), (keys[2].0, third.clone())],
                        failing: (twist == Twist::Failing).then_some(keys[0].0),
                        foreign: (twist == Twist::Foreign).then_some(keys[0].0),
                    })
                };
                let reused = reusing(exercise, own_euid(), erring, &mut clock_us);
                let record = quiesced(dir, base);
                kill.store(true, Ordering::Release);
                (keys, (rows, session), reused, record)
            });
        assert_eq!(first.open, Opened::Cold, "{first:?}");
        let tally: Reused = recorded(dir, "reuse", 1, base).unwrap().unwrap();
        let grown = cycle.ledger().lines.len() as u64 - rows;
        let line = state::read(dir, &record_name("reuse", 1)).unwrap().unwrap();
        if twist == Twist::Changed {
            assert_eq!(
                (reused, tally.read, tally.exact, tally.acked, grown),
                (0, 2, 1, Some(1), 1),
                "a round behind late that reads a hit with other bytes ends at it and names it for the check, \
                 with exit 0 as every reuse ends there, behind the refill of the key ahead of it: {tally:?}"
            );
            assert_eq!(tally.other, vec![keys[1].0], "its record names the key");
            assert!(
                tally.unanswered.is_empty() && tally.unacked.is_empty(),
                "a hit with other bytes is no tolerated answer: {tally:?}"
            );
            continue;
        }
        if matches!(twist, Twist::Failing | Twist::Foreign) {
            assert_eq!(
                (reused, tally.read, tally.exact, tally.acked, grown),
                (1, 1, 1, Some(0), 0),
                "a refill that the connection fails, and one answered under another session, ends the \
                 pass, and the record counts no refill for the exact hit ahead of it: {tally:?}"
            );
            assert!(
                tally.unacked.is_empty(),
                "the refill that ended the pass is no tolerated answer: {tally:?}"
            );
            continue;
        }
        if !tolerant {
            // With the read of the first key unanswered the pass ends there. With it answered the first
            // key is refilled and the pass ends at the second key's refill, which takes no row.
            let ended = if unread { (1, 1, 0) } else { (1, 2, 1) };
            assert_eq!(
                (reused, tally.read, grown),
                ended,
                "a reuse behind no late instant ends at the first act with no acknowledgment: {tally:?}"
            );
            assert!(
                !line.contains("unanswered") && !line.contains("acked"),
                "its record holds none of the three members: {line}"
            );
            continue;
        }
        let read = keys.len() as u64;
        assert_eq!(
            (reused, tally.read, tally.exact),
            (0, read, read - 1),
            "the pass tries every key: {tally:?}"
        );
        assert_eq!(
            (&tally.unanswered, &tally.unacked),
            (&vec![keys[0].0], &vec![keys[1].0, keys[2].0])
        );
        assert_eq!(
            (grown, record.acked, tally.acked),
            (read - 3, rows + grown, Some(read - 3)),
            "an act with no acknowledgment takes no row, the rows stay in step with the owner's count, \
             and the record counts the refills that took one"
        );
        let ledger = cycle.ledger();
        let appended = ledger.lines[rows as usize..].iter();
        let appended: Vec<_> = appended
            .map(|line| (line.op, (line.key, line.version), Some(line.session)))
            .collect();
        let acknowledged: Vec<_> = (keys[3..].iter())
            .map(|row| (Op::Fill, *row, session))
            .collect();
        assert_eq!(
            appended, acknowledged,
            "the rows the pass appended are the fills of the acknowledged keys, in their order and under \
             the tenure's session, and none of a key left unanswered or unacknowledged"
        );
        assert!(
            line.contains("\"unanswered\":[") && line.contains("\"unacked\":["),
            "{line}"
        );
    }
}

/// Whether an end the wire's log holds is a get that the owner refused at its integrity check.
fn refused_get(seen: &Wired) -> bool {
    matches!(seen, Wired::Fetched(outcome, _) if refuted(*outcome))
}

/// The bytes a case looks for under a key's refill: 32 bytes of the pattern's content of the key at the
/// version, taken where the payload of every class holds them inside its first chunk and past its header.
fn payload_of(acts: &Acts, (key, version): (u64, u64)) -> Vec<u8> {
    acts.content(key, version)[2048..2080].to_vec()
}

#[test]
fn behind_late_a_medium_damaged_below_an_acknowledged_refill_fails_the_cycle_and_the_reuse_names_the_key()
 {
    let given = late(SCALED_TIMEOUT_US);
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(SCALED_LATENCY);
    let started = |ordinal, boot| Started {
        ordinal,
        given: &given,
        boot,
        counts: Some(Rc::clone(&counts)),
    };
    let (first, (sent, reused, settled)) = tenure(
        &cycle,
        (&mut rig, &mut kept),
        started(1, None),
        &delay,
        |kill| {
            let sent = fill(exercise, &given);
            let start_us = wall_us();
            delay.raise(true);
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            delay.raise(false);
            delayed(dir, &Delayed::name(base), (start_us, wall_us()), 30);
            let settled =
                waited(|waiting, out| settling(base, own_euid(), Form::Settled, waiting, out));
            kill.store(true, Ordering::Release);
            (sent, reused, settled)
        },
    );
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!((sent.0, reused, settled.0), (0, 0, 0), "{}", settled.1);

    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (key, version) = filled(&cycle.ledger())[1];
    // The key that a round reads behind it, which takes the same damage ahead of the further round.
    let next = filled(&cycle.ledger())[2];
    let book = Damaging::default();
    DAMAGING.set(Some(Arc::clone(&book)));
    let log = Rc::new(RefCell::new(Vec::new()));
    PLANT.with(|plant| plant.borrow_mut().seen = Some(Rc::clone(&log)));
    let next_start = started(2, Some(NEXT_BOOT));
    let (second, (round, at, checked, again, judged)) =
        tenure(&cycle, (&mut rig, &mut kept), next_start, &delay, |_| {
            // The exercise's order: the round of `reuse`, `quiet` and `check`. Between the round and the
            // check a sector below the refill of one key takes other bytes, as it does where a write of the
            // dead tenure lands behind this tenure's fill of the extent.
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            let round: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
            let quiet = waited(|waiting, out| quieting(base, own_euid(), waiting, out));
            // The control: with the medium as the round's refills left it, the cycle passes.
            let whole = check(exercise);
            let at = damaged(&book, &payload_of(acts, (key, version)));
            let checked = check(exercise);
            // A further round reads the keys itself, and the check behind it reads that round's record. The
            // first read of a damaged object judges it: the check above was that read of `key`, and behind
            // the volume's own second read the object is evicted, so the round reads `key` as a miss. One more
            // key takes the same damage ahead of the round, which is the first reader of its object. The
            // round reads no settle record: for its length a text that no reader admits stands in that place.
            let further = damaged(&book, &payload_of(acts, next));
            let settle = record_name("settle", 1);
            let stated = state::read(dir, &settle)
                .unwrap()
                .expect("the settle record");
            state::publish(dir, &settle, b"no record\n").unwrap();
            unreserved(dir, 2);
            let again = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            state::publish(dir, &settle, stated.as_bytes()).unwrap();
            let named: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
            let judged = check(exercise);
            (
                (reused, quiet.0, round),
                (whole, at, further),
                checked,
                (again, named),
                judged,
            )
        });
    DAMAGING.set(None);
    assert!(
        log.borrow().iter().any(refused_get),
        "the owner's own read refused the damaged object at its integrity check: {:?}",
        log.borrow()
    );
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    let (reused, quiet, round) = round;
    assert_eq!(
        (reused, quiet, round.exact, round.acked),
        (0, 0, refilled(acts), Some(refilled(acts))),
        "the owner acknowledged the refill of each filled key, the damaged one among them: {round:?}"
    );
    let (whole, at, further) = at;
    let result = tagged(&whole.1, "RESULT").expect("a RESULT line ahead of the damage");
    assert_eq!(
        (whole.0, result["ok"].as_bool()),
        (0, Some(true)),
        "the control: the same cycle passes while the medium holds what the refills wrote: {}",
        whole.1
    );
    assert!(
        at.is_some() && further.is_some(),
        "a write of this tenure carried each damaged key's bytes"
    );
    let result = tagged(&checked.1, "RESULT").expect("a RESULT line behind the damaged refill");
    assert_eq!(
        (checked.0, result["ok"].as_bool()),
        (0, Some(false)),
        "a read that fails its integrity check behind late fails the cycle and is no missing result: {}",
        checked.1
    );
    assert_eq!(
        result["reason_code"],
        json!("check:1"),
        "the check's own first read of a damaged object fails the cycle with check:1: {}",
        checked.1
    );
    let (again, named) = again;
    assert_eq!(
        (again, &named.other, named.read, named.exact, named.acked),
        (0, &vec![next.0], 3, 1, Some(1)),
        "the round ends at the key damaged ahead of it as at a hit with other bytes, at its first read of \
         that object, with exit 0, and names it: {named:?}"
    );
    assert_eq!(
        named.missed,
        vec![key],
        "the key that the check judged at its first read is a miss at the round's read, behind the \
         volume's own second read: {named:?}"
    );
    assert!(
        named.unanswered.is_empty() && named.unacked.is_empty(),
        "the refused read is no tolerated answer: {named:?}"
    );
    let result =
        tagged(&judged.1, "RESULT").expect("a RESULT line behind the round that named the key");
    assert_eq!(
        (judged.0, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:1")),
        "{}",
        judged.1
    );
    assert_eq!(
        cycle.report(2)["no_result"],
        Value::Null,
        "the cycle is a result"
    );
}

#[test]
fn the_same_damage_behind_a_start_that_was_given_no_instant_is_answered_with_the_bare_error() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(LATENCY);
    let book = Damaging::default();
    DAMAGING.set(Some(Arc::clone(&book)));
    let log = Rc::new(RefCell::new(Vec::new()));
    PLANT.with(|plant| plant.borrow_mut().seen = Some(Rc::clone(&log)));
    let start = Started {
        ordinal: 1,
        given: &given,
        boot: None,
        counts: None,
    };
    let (first, (whole, at, got, again, ended)) =
        tenure(&cycle, (&mut rig, &mut kept), start, &delay, |kill| {
            assert_eq!(fill(exercise, &given).0, 0);
            let held = Book::open(dir, &exercise.header()).unwrap().unwrap().0;
            let (key, version) = filled(&held)[1];
            // The two keys that a round reads behind it: each takes the same damage ahead of the command
            // whose refused read the case holds, so that command is the first reader of a damaged object.
            let (next, last) = (filled(&held)[2], filled(&held)[3]);
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            let whole = (reused, check(exercise));
            let at = damaged(&book, &payload_of(acts, (key, version)));
            let (_, opening) = last_open(exercise, WORKLOAD).unwrap();
            let mut call = commands::remote(exercise, acts, &opening).unwrap();
            let class = acts.class(key);
            let got = call.call(Request {
                op: Op::Get,
                key,
                version: 0,
                class,
            });
            drop(call);
            // The get above was the first read of the damaged object. Behind the volume's own second read
            // the object is evicted, and the round reads `key` as a miss and goes on to `next`.
            let further = damaged(&book, &payload_of(acts, next));
            unreserved(dir, 1);
            let again = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            let named: Reused = recorded(dir, "reuse", 1, base).unwrap().unwrap();
            let third = damaged(&book, &payload_of(acts, last));
            let ended = check(exercise);
            kill.store(true, Ordering::Release);
            let keys = (key, next.0);
            (
                whole,
                (at, further, third),
                got,
                (again, named, keys),
                ended,
            )
        });
    DAMAGING.set(None);
    assert!(
        log.borrow().iter().any(refused_get),
        "the owner's own read refused the damaged object at its integrity check: {:?}",
        log.borrow()
    );
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    let (reused, checked) = whole;
    let result = tagged(&checked.1, "RESULT").expect("a RESULT line ahead of the damage");
    assert_eq!(
        (reused, checked.0, result["ok"].as_bool()),
        (0, 0, Some(true)),
        "premise: ahead of the damage the round refills each key and the check passes: {}",
        checked.1
    );
    assert!(
        at.0.is_some() && at.1.is_some() && at.2.is_some(),
        "a write of this tenure carried each damaged key's bytes: {at:?}"
    );
    assert_eq!(
        got.map(|reply| reply.replied),
        Ok(Replied::Error),
        "a tenure that was not given late answers the refused read with the bare error"
    );
    let (again, named, (key, next)) = again;
    assert_eq!(
        (again, named.read, named.exact),
        (1, 3, 1),
        "the round ends at the error, at its first read of the key damaged ahead of it: {named:?}"
    );
    assert_eq!(
        (&named.missed, named.keys.last()),
        (&vec![key], Some(&next)),
        "the key that the get read first is a miss at the round's read, behind the volume's own second \
         read, and the round ends at the key behind it: {named:?}"
    );
    assert!(
        named.other.is_empty() && named.unanswered.is_empty(),
        "the key is named as no hit with other bytes and as no tolerated answer: {named:?}"
    );
    assert_eq!(
        (ended.0, tagged(&ended.1, "RESULT")),
        (1, None),
        "the standing check ends at the error and prints no RESULT, as it did: {}",
        ended.1
    );
}

#[test]
fn behind_late_a_read_that_ends_at_the_wire_s_wait_stays_a_bare_error_that_the_round_goes_on_past()
{
    // The wire's wait of 400 ms ends each get under a terminal delayed by 1 s, ahead of its read's terminal:
    // the wire's log of the tenure names how each get ended, and none ended at the owner's integrity check.
    let given = late(TIMEOUT_US);
    let cycle = Cycle::of(3);
    let exercise = &cycle.exercise;
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(Duration::from_secs(1));
    let log = Rc::new(RefCell::new(Vec::new()));
    PLANT.with(|plant| {
        let mut plant = plant.borrow_mut();
        (plant.wait_us, plant.seen) = (Some(400_000), Some(Rc::clone(&log)));
    });
    let start = Started {
        ordinal: 1,
        given: &given,
        boot: None,
        counts: Some(Rc::clone(&counts)),
    };
    let (first, (sent, keys, reused, tally)) =
        tenure(&cycle, (&mut rig, &mut kept), start, &delay, |kill| {
            let sent = fill(exercise, &given);
            let held = Book::open(dir, &exercise.header()).unwrap().unwrap().0;
            let keys = filled(&held);
            delay.raise(true);
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            delay.raise(false);
            let tally: Reused = recorded(dir, "reuse", 1, base).unwrap().unwrap();
            quiesced(dir, base);
            kill.store(true, Ordering::Release);
            (sent, keys, reused, tally)
        });
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!((sent.0, reused), (0, 0), "the round tolerates each timeout");
    let read: Vec<u64> = keys.iter().map(|(key, _)| *key).collect();
    assert_eq!(
        (&tally.unanswered, tally.exact, tally.acked),
        (&read, 0, Some(0)),
        "each read past the wire's wait is an unanswered key of the round: {tally:?}"
    );
    assert!(
        tally.other.is_empty() && tally.missed.is_empty() && tally.unacked.is_empty(),
        "a timeout is no hit with other bytes: {tally:?}"
    );
    let gets = |seen: &Wired| match seen {
        Wired::Fetched(..) | Wired::Cancelled(Op::Get) | Wired::Late(Op::Get) => true,
        Wired::Uploaded(_) | Wired::Unmatched(_) | Wired::Refused(_) => false,
        Wired::Cancelled(_) | Wired::Late(_) => false,
    };
    let ends: Vec<Wired> = log.borrow().iter().copied().filter(gets).collect();
    assert_eq!(
        ends.len(),
        read.len(),
        "the round's reads are the tenure's gets: {ends:?}"
    );
    let timed = |seen: &Wired| match seen {
        Wired::Fetched(outcome, _) => {
            !refuted(*outcome) && !matches!(outcome, Fetched::Complete | Fetched::Missing)
        }
        _ => true,
    };
    assert!(
        ends.iter().all(timed),
        "each get ended at the wire's wait or on a status that is no integrity failure: {ends:?}"
    );
}

#[test]
fn the_owner_s_record_states_a_window_that_closed_behind_withheld_reports_and_keeps_it_behind_the_renewal()
 {
    let given = late(TIMEOUT_US);
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(TIMEOUT_US));
    let doubled = Doubled::new();
    let withheld = Arc::new(AtomicBool::new(false));
    WITHHELD.set(Some((Arc::clone(&withheld), Rc::clone(doubled.registry()))));
    let clock = super::late_completion::boot_micros();
    // SAFETY: The reader reads nothing of the driver it is handed.
    let mut kept = unsafe { Kept::over(doubled, clock, |_| 0, Rc::clone(&counts)) };
    let start = Started {
        ordinal: 1,
        given: &given,
        boot: None,
        counts: Some(Rc::clone(&counts)),
    };
    // The owner's record as one ask reads it, and the first of them, inside the cases' span, whose window
    // reads as `closed`.
    let asked = || asked_of(dir, base, 1);
    let window = |record: &Record| record.late.map(|late| late.window_closed);
    let until = |closed: bool| {
        let begun = Reading::now();
        loop {
            let record = asked();
            if window(&record) == Some(closed) || begun.elapsed() >= SPAN {
                return record;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let delay = Delay::of(LATENCY);
    let (first, (sent, open, closed, hit, renewed)) =
        tenure(&cycle, (&mut rig, &mut kept), start, &delay, |kill| {
            let sent = fill(exercise, &given);
            let open = asked();
            // No Report ends while the flag is raised, so the one outstanding passes its deadline and the
            // owner's read gate refuses.
            withheld.store(true, Ordering::Release);
            let closed = until(true);
            withheld.store(false, Ordering::Release);
            // The window is renewed once a get is a hit again.
            let (key, version) = largest_filled(exercise, acts);
            let (_, opening) = last_open(exercise, WORKLOAD).unwrap();
            let mut call = commands::remote(exercise, acts, &opening).unwrap();
            let begun = Reading::now();
            let hit = loop {
                let reply = call.call(Request {
                    op: Op::Get,
                    key,
                    version: 0,
                    class: acts.class(key),
                });
                let exact = match reply.map(|reply| reply.replied) {
                    Ok(Replied::Hit { bytes, .. }) => acts.intact(key, version, &bytes),
                    _ => false,
                };
                if exact || begun.elapsed() >= SPAN {
                    break exact;
                }
                std::thread::sleep(Duration::from_millis(50));
            };
            let renewed = asked();
            kill.store(true, Ordering::Release);
            (sent, open, closed, hit, renewed)
        });
    WITHHELD.set(None);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!(sent, (0, String::new()));
    assert_eq!(
        window(&open),
        Some(false),
        "the window stands open behind the fill: {open:?}"
    );
    assert_eq!(
        window(&closed),
        Some(true),
        "the owner's own turn read the gate refusing once the Report passed its deadline: {closed:?}"
    );
    assert!(hit, "the window is renewed: a get is a hit again");
    assert_eq!(
        window(&renewed),
        Some(true),
        "a window that reopens stays closed in the owner's record: {renewed:?}"
    );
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
    let sized = sizing::sized(&widened(&shape()), PATTERN, &BOUNDS).unwrap();
    let storage = sizing::storage(&widened(&shape()), PATTERN, &sized.layout).unwrap();
    let reads = Cell::new(0u32);
    let refusing = Cell::new(false);
    let refused = || {
        reads.set(reads.get() + 1);
        // Only a watch of late reads the window, and a closure of its turn may read the tenure's instant.
        assert!(
            instants::given_late(),
            "the reading takes no borrow of the watch"
        );
        refusing.get()
    };
    let published = RefCell::new(Vec::new());
    let publish = |_: &str, bytes: &[u8]| -> std::io::Result<()> {
        published.borrow_mut().push(bytes.to_vec());
        Ok(())
    };
    let turned = |now_us: u64| {
        let turn = || Turn {
            now_us,
            acts: Counted::default(),
            report: VolumeReport::default(),
            table_commands: 0,
            capture_lost: Default::default(),
            storage: &storage,
            session: SESSION,
            held_invalidations: 0,
            ending: false,
            stopped: &|| false,
            publish: &publish,
            refused: &refused,
        };
        instants::turned(turn);
        // The worker's piece runs on this thread, and its answer is taken, until the worker owes none.
        while instants::worked(turn) {}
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
    // A watch that keeps no counts answers an ask with a record that holds no `late` member.
    instants::ask(dir, base, 1).unwrap();
    let records = published.borrow().len();
    let unkept = watching(Watch::of(dir, base, of, None, park()).unwrap());
    turned(instants::ASK_PERIOD_US);
    drop(unkept);
    assert_eq!(
        (published.borrow().len(), reads.get()),
        (records + 1, 0),
        "one record behind the ask, and the window unread"
    );
    let line = String::from_utf8(published.borrow()[records].clone()).unwrap();
    assert!(
        !line.contains("\"late\""),
        "the record of a tenure that was not given late holds no such member: {line}"
    );
    // A watch that keeps the counts reads the window once a turn, and its record states what the turns read:
    // closed where a turn found the gate refusing behind one that found it open, also where the gate is open
    // again on the turn that publishes, and open where none did.
    for (gate, closed) in [
        ([false, true, true], true),
        ([false, false, false], false),
        ([false, true, false], true),
    ] {
        let (before, records) = (reads.get(), published.borrow().len());
        let kept = Keeping::of(Rc::new(Counts::against(TIMEOUT_US)));
        let watch = Watch::of(dir, base, of, Some(Instant::Late), park()).unwrap();
        let watching = watching(watch.keeping(kept));
        for (refuses, now_us) in gate.into_iter().zip([3, 4, instants::ASK_PERIOD_US]) {
            refusing.set(refuses);
            turned(now_us);
        }
        drop(watching);
        assert_eq!(reads.get() - before, 3, "one reading a turn");
        let published = published.borrow();
        assert_eq!(published.len(), records + 1, "one record behind the ask");
        let record: Record = serde_json::from_slice(published[records].trim_ascii_end()).unwrap();
        assert_eq!(
            record
                .late
                .map(|late| (late.timeout_us, late.window_closed)),
            Some((TIMEOUT_US, closed)),
            "{gate:?}: the record states the window as the watch's turns read it"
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

fn check_report(dir: &Path, ordinal: u64) -> Value {
    let text = state::read(dir, &record_name("check", ordinal)).unwrap();
    serde_json::from_str(text.expect("the check report").trim_end()).unwrap()
}

fn no_result(read: &(i32, Option<Value>, Value), why: &str) -> bool {
    let (exit, result, report) = read;
    let named = report["no_result"].as_str();
    (*exit, result) == (1, &None) && named.is_some_and(|named| named.contains(why))
}

fn fails_on_bytes(exit: i32, result: &Value) -> bool {
    (exit, result["ok"].as_bool(), &result["reason_code"]) == (0, Some(false), &json!("check:1"))
}

#[test]
fn a_late_cycle_s_check_reads_each_round_holds_the_record_to_the_settle_s_digest_and_grades_no_lone_mark()
 {
    let given = late(SCALED_TIMEOUT_US);
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(SCALED_LATENCY);
    let started = |ordinal, boot| Started {
        ordinal,
        given: &given,
        boot,
        counts: Some(Rc::clone(&counts)),
    };
    let names = ["armed", "instant", "settle", "reuse"].map(|kind| record_name(kind, 1));
    let text = |at: usize| {
        state::read(dir, &names[at])
            .unwrap()
            .expect("a record of start 1")
    };
    let put = |at: usize, text: &str| state::publish(dir, &names[at], text.as_bytes()).unwrap();
    let cut = |at: usize| {
        let _ = std::fs::remove_file(dir.join(&names[at]));
    };
    let read = |ordinal: u64, (exit, out): (i32, String)| {
        (exit, tagged(&out, "RESULT"), check_report(dir, ordinal))
    };
    let (first, (went, lone)) = tenure(
        &cycle,
        (&mut rig, &mut kept),
        started(1, None),
        &delay,
        |kill| {
            let sent = fill(exercise, &given);
            let start_us = wall_us();
            delay.raise(true);
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            delay.raise(false);
            delayed(dir, &Delayed::name(base), (start_us, wall_us()), 30);
            let settled =
                waited(|waiting, out| settling(base, own_euid(), Form::Settled, waiting, out));
            // The last start stands behind no interrupted start. With its armed record it is no result, as
            // before. With that record gone and no other on the start's instant it is no result either: the
            // judgment holds the start's accepted open, and a gated start leaves one of the two records. With
            // the record of a start that was given no instant in the armed record's place, the counts of late
            // in its owner's record make the cycle no result;
            // a settle record alone is read by no command, since `settle` refuses a start that was not armed
            // with late, and with neither the standing verdict passes as before.
            let texts = [text(0), text(1), text(2)];
            let mut uncounted: Record = serde_json::from_str(texts[1].trim_end()).unwrap();
            uncounted.late = None;
            let armed = read(1, check(exercise));
            cut(0);
            let gone = read(1, check(exercise));
            Armed::lodged(dir, base, 1, &Given::default()).unwrap();
            let refusal =
                waited(|waiting, out| settling(base, own_euid(), Form::Killed, waiting, out)).0;
            let kept = read(1, check(exercise));
            put(1, &line(&uncounted));
            let settle = read(1, check(exercise));
            cut(2);
            let none = read(1, check(exercise));
            put(1, &texts[1]);
            let counted = read(1, check(exercise));
            super::crash_tests::unworded(dir, 1);
            put(0, &texts[0]);
            put(2, &texts[2]);
            kill.store(true, Ordering::Release);
            let lone = [armed, gone, kept, settle, none, counted];
            ((sent.0, reused, settled.0, refusal), lone)
        },
    );
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!(
        went,
        (0, 0, 0, 2),
        "the cycle's commands pass, and settle refuses a start with no armed record of late"
    );
    let [armed, gone, kept_alone, settle_alone, none, counted] = lone;
    assert!(no_result(
        &armed,
        "was given late and stands behind no interrupted start"
    ));
    // This row held that a judged start with no armed record read as one that was given no instant. The
    // start's open is accepted and names the cache's own owner, so its owner left a record: with none the
    // armed record is gone, and a stream or a tenure of late that lost it is no plain start.
    assert!(
        no_result(&gone, "start 1 left neither cell-armed.1 nor cell-given.1"),
        "a judged start whose armed record is gone: {gone:?}"
    );
    for marked in [&kept_alone, &counted] {
        assert!(
            no_result(
                marked,
                "keeps the counts of late, and start 1 stands behind no"
            ),
            "{marked:?}"
        );
    }
    for unmarked in [&settle_alone, &none] {
        assert_eq!(
            (unmarked.0, unmarked.1.is_some(), &unmarked.2["no_result"]),
            (0, true, &Value::Null),
            "a last start that was given no instant and keeps no counts of late keeps the standing verdict, \
             with a settle record that no command reads or with none: {unmarked:?}"
        );
    }
    second_tenure_of_the_marks_case(&cycle, (&rig, &mut kept), (&given, &counts), &delay);
}

/// A connection that hands back other bytes in each hit of `other` and answers the read of `unread` with a bare
/// error, at which the standing check ends.
fn cut_short<C: Call>(
    call: C,
    opening: &Opening,
    (other, unread): (Option<u64>, u64),
) -> Erring<super::crash_tests::Changing<'static, C>> {
    let call = super::crash_tests::Changing {
        call,
        miss: None,
        other,
        sent: None,
    };
    Erring {
        call,
        session: opening.session.unwrap(),
        unread: Some(unread),
        unfilled: Vec::new(),
        failing: None,
        foreign: None,
    }
}

/// The second tenure of the case above: the checks of a late cycle whose interrupted start is start 1.
fn second_tenure_of_the_marks_case(
    cycle: &Cycle,
    (killed, kept): (&Sim<'_>, &mut Kept<Doubled, Reserving>),
    (given, counts): (&Given, &Rc<Counts>),
    delay: &Delay,
) {
    let exercise = &cycle.exercise;
    let (dir, base) = (cycle.dir(), cycle.base());
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(killed, &fresh);
    let next = Started {
        ordinal: 2,
        given,
        boot: Some(NEXT_BOOT),
        counts: Some(Rc::clone(counts)),
    };
    let keys = filled(&cycle.ledger());
    let (key, later) = (keys[0].0, keys[keys.len() - 1].0);
    assert!(
        key < later,
        "the standing check reads {key} ahead of {later}"
    );
    // A key below `later` that the pattern fills twice, with the bytes of its first version, which the
    // ledger's second fill of the key superseded.
    let rows = cycle.ledger();
    let superseded = keys.iter().copied().find_map(|(twice, second)| {
        let first = second.checked_sub(1)?;
        let own = rows.lines.iter().filter(|line| line.key == twice);
        let own: Vec<(Op, u64)> = own.map(|line| (line.op, line.version)).collect();
        let acts = [
            (Op::Fill, first),
            (Op::Invalidate, first),
            (Op::Fill, second),
        ];
        (twice < later && own.starts_with(&acts)).then(|| (twice, cycle.acts.content(twice, first)))
    });
    let (twice, first_bytes) =
        superseded.expect("a key below the last filled one that the ledger fills twice");
    let names = ["armed", "instant", "settle", "reuse"].map(|kind| record_name(kind, 1));
    let text = |at: usize| {
        state::read(dir, &names[at])
            .unwrap()
            .expect("a record of start 1")
    };
    let put = |at: usize, text: &str| state::publish(dir, &names[at], text.as_bytes()).unwrap();
    let cut = |at: usize| {
        let _ = std::fs::remove_file(dir.join(&names[at]));
    };
    let read = |(exit, out): (i32, String)| (exit, tagged(&out, "RESULT"), check_report(dir, 2));
    let acts = &cycle.acts;
    let ok = |read: &(i32, Option<Value>, Value)| {
        let ok = read.1.as_ref().and_then(|result| result["ok"].as_bool());
        (read.0, ok)
    };
    let (second, (digests, earlier, (marks, foreign, refused), scans, shapes, ends)) =
        tenure(cycle, (&mut rig, kept), next, delay, |_| {
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            let quiet = waited(|waiting, out| quieting(base, own_euid(), waiting, out));
            assert_eq!((reused, quiet.0), (0, 0), "{}", quiet.1);
            let whole = read(check(exercise));
            let texts = [text(0), text(1), text(2), text(3)];
            let record: Record = serde_json::from_str(texts[1].trim_end()).unwrap();
            let settle: Settled = serde_json::from_str(texts[2].trim_end()).unwrap();
            let round: Reused = serde_json::from_str(texts[3].trim_end()).unwrap();
            // The owner's record replaced behind the settle, under the same ask: one more late write.
            let mut replaced = record.clone();
            replaced.late = record.late.map(|kept| Late {
                writes: kept.writes + 1,
                ..kept
            });
            put(1, &line(&replaced));
            let swapped = read(check(exercise));
            put(1, &texts[1]);
            let same = read(check(exercise));
            // The first round's record restated with a hit with other bytes, as a pass that ended at it
            // writes its record; the second round is clean.
            let ended = cut_at(round.clone(), key);
            put(3, &line(&ended));
            let earlier = read(check(exercise));
            // The first round's record as a text that is no record of the cycle: no result with a clean last
            // round and scan, and the failing verdict where the scan reads a hit with other bytes.
            put(3, "{}\n");
            let unread = read(check(exercise));
            let unread_changed = check_changed(exercise, (None, Some(key)));
            let unread_cut = check_through(exercise, |exercise, acts, opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(cut_short(call, opening, (Some(key), later)))
            });
            put(3, &texts[3]);
            let earlier = (earlier, unread, (unread_changed, unread_cut));
            // Each combination of the three marks of late on the interrupted start: its armed record, the
            // counts in its owner's record, and its settle record, which states the record that stands.
            let mut uncounted = record.clone();
            uncounted.late = None;
            let stated = |owner: &Record| {
                let mut settle = settle.clone();
                settle.record_sha256 = digest(owner);
                line(&settle)
            };
            let combinations = [
                [true, false, false],
                [true, true, false],
                [true, false, true],
                [false, true, false],
                [false, false, true],
                [false, true, true],
                [false, false, false],
            ];
            // The record on the instant of start 1: its armed record of `late`, or in its place the record of
            // a start that was given no instant, which is what a gated start with no armed record leaves.
            let word = |armed: bool| {
                cut(0);
                super::crash_tests::unworded(dir, 1);
                match armed {
                    true => put(0, &texts[0]),
                    false => Armed::lodged(dir, &exercise.base, 1, &Given::default()).unwrap(),
                }
            };
            let marks = combinations.map(|[armed, counted, settled]| {
                word(armed);
                let owner = if counted { &record } else { &uncounted };
                put(1, &line(owner));
                match settled {
                    true => put(2, &stated(owner)),
                    false => cut(2),
                }
                read(check(exercise))
            });
            // Start 1 with no record on its instant at all, beside the counts and the settle record.
            cut(0);
            super::crash_tests::unworded(dir, 1);
            put(1, &line(&record));
            put(2, &stated(&record));
            let wordless = read(check(exercise));
            let marks = (marks, wordless);
            // Even with a matching settle digest, the reader rejects the interrupted start's owner record if
            // `owed` exceeds `acked` or `session` differs from the open record's `session`.
            word(true);
            let mut overdrawn = record.clone();
            overdrawn.owed = overdrawn.acked + 1;
            let mut estranged = record.clone();
            estranged.session += 1;
            let refused = [overdrawn, estranged].map(|owner| {
                put(1, &line(&owner));
                put(2, &stated(&owner));
                read(check(exercise))
            });
            // An armed record of another instant beside a settle record alone.
            put(
                0,
                &texts[0].replace("\"late\"", "\"payload-write-outstanding\""),
            );
            put(1, &line(&uncounted));
            put(2, &stated(&uncounted));
            let foreign = read(check(exercise));
            // An armed record of `streaming` beside the owner's record with its counts of late, over a ledger
            // that is short of a whole stream.
            let streaming = texts[0]
                .replace("\"late\"", "\"streaming\"")
                .replace("\"rounds\":null", "\"rounds\":20")
                .replace("\"pace_ms\":null", "\"pace_ms\":5");
            assert_ne!(streaming, texts[0], "the armed text names the stream");
            put(0, &streaming);
            put(1, &texts[1]);
            let conflicting = read(check(exercise));
            let foreign = [foreign, conflicting];
            for (at, text) in texts.iter().enumerate() {
                put(at, text);
            }
            let ends = (
                failed_publication(exercise, key),
                unsynced_publication(exercise, key),
                [false, true].map(|refused| overtaken_scan(exercise, (key, later), refused)),
                refused_record_scan(exercise, (key, later)),
                superseded_scans(exercise, (twice, &first_bytes), later),
            );
            let scans = (
                unfinished_scans(exercise, (key, later)),
                refused_scan(exercise, key),
            );
            let shapes = (refused_reports(exercise), swapped_reuse(exercise));
            let owed = owed_fill_scans(exercise, acts, later);
            (
                (whole, swapped, same),
                earlier,
                (marks, foreign, refused),
                scans,
                (shapes, owed),
                ends,
            )
        });
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    let (whole, swapped, same) = digests;
    assert_eq!(
        ok(&whole),
        (0, Some(true)),
        "a cycle with two clean rounds passes: {whole:?}"
    );
    assert!(
        no_result(&swapped, "is another than the one its settle took"),
        "an owner's record replaced behind the settle under the same ask: {swapped:?}"
    );
    assert_eq!(ok(&same), (0, Some(true)), "{same:?}");
    let (earlier, unread, (unread_changed, unread_cut)) = earlier;
    let judged = earlier.1.clone().unwrap_or(Value::Null);
    assert!(
        fails_on_bytes(earlier.0, &judged),
        "a hit with other bytes that the first round recorded fails the cycle: {earlier:?}"
    );
    assert!(
        no_result(&unread, "cell-reuse.1 is of another form"),
        "a first round's record that cannot be read: {unread:?}"
    );
    assert!(
        fails_on_bytes(unread_changed.0, &unread_changed.1),
        "a first round's record that cannot be read hides no hit with other bytes that the scan read: \
         {unread_changed:?}"
    );
    assert!(
        fails_on_bytes(unread_cut.0, &unread_cut.1),
        "nor one that a scan read ahead of the bare error it ended at: {unread_cut:?}"
    );
    // A settle record beside no armed record of late is read by no command, so its combination is judged as
    // the one with no mark; the case of the first tenure shows the refusal of `settle` that keeps one from
    // being written. A start with no armed record here left the record of a start that was given no instant.
    let (marks, wordless) = marks;
    assert!(
        no_result(
            &wordless,
            "start 1 left neither cell-armed.1 nor cell-given.1"
        ),
        "an interrupted start whose record on its instant is gone is no start that was given none: \
         {wordless:?}"
    );
    let reasons = [
        Some("no settle stated the cycle's form"),
        Some("no settle stated the cycle's form"),
        Some("kept no counts"),
        Some("left no armed record, and its owner kept the counts of late"),
        None,
        Some("left no armed record, and its owner kept the counts of late"),
        None,
    ];
    for (read, why) in marks.iter().zip(reasons) {
        match why {
            Some(why) => assert!(no_result(read, why), "{why}: {read:?}"),
            None => assert_eq!(
                (read.0, read.1.is_some(), &read.2["no_result"]),
                (0, true, &Value::Null),
                "an interrupted start with no armed record and no counts of late is judged as every \
                 unarmed start: {read:?}"
            ),
        }
    }
    let [foreign, conflicting] = foreign;
    assert!(
        no_result(&foreign, "held at no instant"),
        "an armed record of another instant is judged by that instant's rules: {foreign:?}"
    );
    assert!(
        no_result(
            &conflicting,
            "was armed with streaming, and its owner kept the counts of late"
        ),
        "an armed record of another instant beside the counts of late: {conflicting:?}"
    );
    let [overdrawn, estranged] = refused;
    assert!(
        no_result(&overdrawn, "counts more owed acts than acknowledged ones"),
        "the read of an owner's record that counts more acts owed than acknowledged refuses it, and the \
         cycle is no result: {overdrawn:?}"
    );
    assert!(
        no_result(
            &estranged,
            "names another session than the open of its start"
        ),
        "the read of the interrupted start refuses an owner's record of another session than its open \
         record's, and the cycle is no result: {estranged:?}"
    );
    let ((hit, scan, bare, [recorded_hit, refuted], (estranged, untouched), unconnected), refusal) =
        scans;
    let ((unpublished, left, begun, stands), unsynced, overtaken, unrecorded, stale) = ends;
    assert_eq!(
        unpublished,
        (1, Value::Null),
        "a check whose scan read a hit with other bytes and whose publication of its report failed exits 1, \
         with no RESULT"
    );
    assert!(
        left && stands,
        "the other writer's file stands at the staging name with its inode and its bytes, and the report \
         that stood ahead of the check stands as it was: {left}, {stands}"
    );
    assert_eq!(begun, 0, "no publication begins behind the one that failed");
    let (unsynced, completed, begun) = unsynced;
    assert_eq!(
        (unsynced, begun),
        ((1, Value::Null), 0),
        "a check whose report's publication fails behind its rename exits 1, with no RESULT and no further \
         publication"
    );
    assert_eq!(
        completed.get("scan"),
        None,
        "no report of a scan that did not finish replaced the report under the name: {completed}"
    );
    for (overtaken, by) in overtaken.into_iter().zip(["an accepted", "a refused"]) {
        assert_eq!(
            overtaken,
            ((1, Value::Null), true),
            "a scan of start 2 that read a hit with other bytes gives no RESULT and no report under start 3, \
             which opened behind it with {by} open: the check ends as the standing check did, and start 3's \
             report stands byte for byte"
        );
    }
    let (judged, report, refusal_of_the_record, (unentered, refusal_of_the_history)) = unrecorded;
    assert!(
        (refusal_of_the_history.as_deref())
            .is_some_and(|why| why.contains("stands with no tenure record of its start")),
        "premise: the cell's reading of a clean stop refuses the start history: {refusal_of_the_history:?}"
    );
    assert!(
        fails_on_bytes(unentered.0, &unentered.1),
        "a hit with other bytes that the scan read fails the cycle, whatever a record of the start history \
         beside the interrupted start's open, end and armed records reads: {unentered:?}"
    );
    assert!(
        (refusal_of_the_record.as_deref())
            .is_some_and(|why| why.contains("names another session than the open of its start")),
        "premise: the owner's record of the interrupted start is refused: {refusal_of_the_record:?}"
    );
    assert!(
        fails_on_bytes(judged.0, &judged.1),
        "a hit with other bytes that the scan read ahead of the bare error fails the cycle, whatever the \
         interrupted start's owner's record reads: {judged:?}"
    );
    assert_eq!(
        (&report["scan"], &report["other"], &report["scan_ended_at"]),
        (&json!("unfinished"), &json!([key]), &json!(later)),
        "the report names the hit and the read that got no answer: {report}"
    );
    let (cut, report, finished) = stale;
    assert!(
        fails_on_bytes(finished.0, &finished.1),
        "a scan that finishes fails the cycle at the hit of key {twice} with the intact bytes of its first \
         version, which the ledger's second fill superseded: {finished:?}"
    );
    assert!(
        fails_on_bytes(cut.0, &cut.1),
        "the same hit ahead of a bare error fails the cycle as well: {cut:?}"
    );
    assert_eq!(
        (&report["scan"], &report["other"], &report["scan_ended_at"]),
        (&json!("unfinished"), &json!([twice]), &json!(later)),
        "the report of the scan that did not finish names the superseded hit: {report}"
    );
    assert_eq!(
        (refusal.0, tagged(&refusal.1, "RESULT"), refusal.2),
        (2, None, false),
        "a standing exit of 2 stays a refusal beside a reuse record that names a key: no RESULT, the \
         standing exit, and no report written: {}",
        refusal.1
    );
    assert!(
        fails_on_bytes(hit.0, &hit.1),
        "a hit with other bytes ahead of the bare error fails the cycle: {hit:?}"
    );
    assert_eq!(
        (&scan["scan"], &scan["other"], &scan["result"]),
        (&json!("unfinished"), &json!([key]), &hit.1),
        "the report says the scan did not finish: {scan}"
    );
    assert_eq!(
        (&scan["scan_ended_at"], &scan["missed_fills"]),
        (&json!(later), &Value::Null),
        "the report names the key whose read got no answer and counts no missed fill: {scan}"
    );
    assert_eq!(
        bare,
        (1, Value::Null),
        "a bare error and no hit with other bytes is no result"
    );
    assert!(
        fails_on_bytes(recorded_hit.0, &recorded_hit.1),
        "a hit with other bytes in the last reuse record fails the cycle: {recorded_hit:?}"
    );
    let (recorded, report, unrecorded) = unconnected;
    assert!(
        fails_on_bytes(recorded.0, &recorded.1),
        "behind a connection that fails ahead of the first request, the hit with other bytes that the last \
         reuse record names fails the cycle: {recorded:?}"
    );
    assert_eq!(
        (
            &report["scan"],
            &report["other"],
            &report["reuse_other"],
            &report["scan_ended_at"]
        ),
        (&json!("unfinished"), &json!([]), &json!(true), &Value::Null),
        "the report says the scan did not finish, names the reuse record's hit and no read: {report}"
    );
    assert_eq!(
        unrecorded,
        (1, Value::Null),
        "a connection that fails ahead of the first request behind no such record is no result"
    );
    assert_eq!(
        (estranged, untouched),
        ((1, Value::Null), true),
        "behind the same reuse record, a scan whose reply came under another session than the last start's \
         accepted open gives no RESULT and no report: the check ends as the standing check did"
    );
    assert!(
        fails_on_bytes(refuted.0, &refuted.1),
        "a read that the owner refused at its integrity check, ahead of the bare error, fails the \
         cycle: {refuted:?}"
    );
    let (((refused, reread, another), moved), (owed_fill, unissued, owed)) = shapes;
    assert_eq!(
        owed_fill,
        (1, Value::Null),
        "a hit of key {owed} at the version of the pattern's first act that the ledger does not hold, a fill \
         whose acknowledgment took no row, is no hit with other bytes: the scan that did not finish is no \
         result"
    );
    assert!(
        fails_on_bytes(unissued.0, &unissued.1),
        "the same hit over a ledger whose first absent act is the key's invalidation holds a version that \
         the ledger did not issue, and fails the cycle: {unissued:?}"
    );
    assert_eq!(
        moved,
        (0, false, true),
        "a reuse publishes its tally in the directory it read its armed record in, and none in a \
         directory that took the path's place between the two"
    );
    for (shape, why, left) in refused {
        let named = |text: &str| why.as_deref().is_some_and(|why| why.contains(text));
        assert!(
            named("cell-check.2 is no object") || named("cell-check.2 is of another form"),
            "{shape}: {why:?}"
        );
        assert_eq!(
            left,
            Some(format!("{shape}\n")),
            "nothing is written through it"
        );
    }
    assert_eq!(reread, Ok(true), "the standing check's own report is read");
    // The standing report is read as the judged start's own, and its `result` is left to the judgment: over
    // a report that states another result than the standing check printed, the cycle is judged by the printed
    // one, which the report that the judgment returns states.
    assert_eq!(another.0, Ok(true), "{another:?}");
}

/// The exit of a check and its `RESULT` object, null where it printed none.
type Checked = (i32, Value);

/// A connection that answers the read of its key as the owner of a tenure given `late` answers a read that
/// failed its integrity check: a hit in the judged-error form, with no bytes.
struct Refuting<C>(C, u64);

impl<C: Call> Call for Refuting<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.0.call(request)?;
        if request.op == Op::Get && request.key == self.1 {
            reply.replied = Replied::Hit {
                version: 0,
                bytes: Vec::new(),
                at_us: None,
                judged_error: true,
            };
        }
        Ok(reply)
    }
}

/// A connection that answers every read with a bare error under the session it holds, as an owner of another
/// session than the last start's accepted open answers.
struct Estranged<C>(C, u64);

impl<C: Call> Call for Estranged<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if request.op == Op::Get {
            return Ok(Reply {
                session: self.1,
                replied: Replied::Error,
            });
        }
        self.0.call(request)
    }
}

/// What the two checks behind a connection that failed ahead of its first request left: the check behind a
/// reuse record that names a hit with other bytes, the report it left, and the check behind a record that
/// names none.
type Unconnected = (Checked, Value, Checked);

/// A connection that no case reaches: the type of a connection that failed ahead of its first request.
struct Unreached;

impl Call for Unreached {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        unreachable!("the connection of this case fails ahead of every request")
    }
}

/// `check` behind a connection that fails ahead of the first request, at which the standing check exits 1.
fn check_unconnected(exercise: &Exercise) -> Checked {
    let failing = |_: &Exercise, _: &Acts, _: &Opening| -> Result<Unreached, String> {
        Err("the connection of this case fails".to_owned())
    };
    check_through(exercise, failing)
}

/// Five checks whose standing scan ends at a bare error. Four end at the one in answer to the read of `later`:
/// one through a connection that hands back other bytes in the hit of `key`, with the report it left; one with
/// no such hit; one with no such hit behind a last reuse record that names `key` as a hit with other bytes; and
/// one through a connection that answers the read of `key` in the judged-error form. The fifth runs behind that
/// same reuse record and ends at its first read, whose bare error comes under another session than the last
/// start's accepted open: it is returned with whether the report under the start's name stands byte for byte.
/// Then two checks whose connection fails ahead of the first request: one behind that same reuse record, with
/// the report it left, and one behind the last round's own record, which names no such hit.
fn unfinished_scans(
    exercise: &Exercise,
    (key, later): (u64, u64),
) -> (
    Checked,
    Value,
    Checked,
    [Checked; 2],
    (Checked, bool),
    Unconnected,
) {
    let dir = exercise.base.state.as_path();
    let through = |other: Option<u64>| {
        check_through(exercise, |exercise, acts, opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(cut_short(call, opening, (other, later)))
        })
    };
    let hit = through(Some(key));
    let scan = check_report(dir, 2);
    let bare = through(None);
    let name = record_name("reuse", 2);
    let last = state::read(dir, &name).unwrap().expect("the last round");
    let ended: Reused = serde_json::from_str(last.trim_end()).unwrap();
    let ended = cut_at(ended, key);
    state::publish(dir, &name, line(&ended).as_bytes()).unwrap();
    let recorded_hit = through(None);
    let recorded = check_unconnected(exercise);
    let unconnected = check_report(dir, 2);
    let report = record_name("check", 2);
    let stood = state::read(dir, &report).unwrap();
    let estranged = check_through(exercise, |exercise, acts, opening| {
        let call = commands::remote(exercise, acts, opening)?;
        Ok(Estranged(call, opening.session.unwrap() + 1))
    });
    let untouched = stood.is_some() && state::read(dir, &report).unwrap() == stood;
    state::publish(dir, &name, last.as_bytes()).unwrap();
    let unrecorded = check_unconnected(exercise);
    let refuted = check_through(exercise, |exercise, acts, opening| {
        let call = Refuting(commands::remote(exercise, acts, opening)?, key);
        Ok(cut_short(call, opening, (None, later)))
    });
    (
        hit,
        scan,
        bare,
        [recorded_hit, refuted],
        (estranged, untouched),
        (recorded, unconnected, unrecorded),
    )
}

/// A check whose standing scan finishes behind a hit of `key` with other bytes and whose publication of its
/// report then fails: another writer takes the report's staging name between that publication's link at the
/// name and its rename. It returns the check's exit and `RESULT`, whether the other
/// writer's file stands at the staging name with its inode and its bytes, the count of publications begun
/// behind the one that failed, and whether the report that stood ahead of the check stands as it was.
fn failed_publication(exercise: &Exercise, key: u64) -> (Checked, bool, u32, bool) {
    use super::super::cell::binding::{RecordStep, SCRIPT, Script};
    use crate::bind::LINKED;
    use std::os::unix::fs::MetadataExt;
    const OTHER: &[u8] = b"another writer's report\n";
    /// The record writer syncs its file unnamed and links it at the staging name behind the sync. The first
    /// link that leaves `staging` standing is the report's: another writer replaces that entry with [`OTHER`].
    /// A link that leaves `staging` absent arms the next one.
    fn taken_behind_the_link(staging: std::path::PathBuf, planted: Rc<Cell<Option<(u64, u64)>>>) {
        LINKED.set(Some(Box::new(move || {
            if !staging.exists() {
                return taken_behind_the_link(staging, planted);
            }
            std::fs::remove_file(&staging).unwrap();
            std::fs::write(&staging, OTHER).unwrap();
            let meta = std::fs::metadata(&staging).unwrap();
            planted.set(Some((meta.dev(), meta.ino())));
        })));
    }
    let (dir, name) = (exercise.base.state.as_path(), record_name("check", 2));
    let staging = dir.join(format!("{name}.tmp"));
    let stood = state::read(dir, &name).unwrap();
    let planted = Rc::new(Cell::new(None));
    let begun = Rc::new(Cell::new(0));
    let checked = check_through(exercise, |exercise, acts, opening| {
        let call = commands::remote(exercise, acts, opening)?;
        taken_behind_the_link(staging.clone(), Rc::clone(&planted));
        let (planted, begun) = (Rc::clone(&planted), Rc::clone(&begun));
        let observe = move |step: RecordStep| {
            if planted.get().is_some() && step == RecordStep::Create {
                begun.set(begun.get() + 1);
            }
        };
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(observe),
        }));
        Ok(super::crash_tests::Changing {
            call,
            miss: None,
            other: Some(key),
            sent: None,
        })
    });
    drop(SCRIPT.take());
    drop(LINKED.take());
    let entry = std::fs::metadata(&staging).ok();
    let entry = entry.map(|meta| (meta.dev(), meta.ino()));
    let left = planted.get().is_some()
        && entry == planted.get()
        && std::fs::read(&staging).ok().as_deref() == Some(OTHER);
    let _ = std::fs::remove_file(&staging);
    let stands = state::read(dir, &name).unwrap() == stood;
    (checked, left, begun.get(), stands)
}

/// A check whose standing scan finishes behind a hit of `key` with other bytes and whose publication of its
/// report then fails behind the rename: the sync of the directory fails, so the completed
/// report stands under its name and the check exits 1. It returns the check's exit and `RESULT`, the
/// report that stands behind the check, and the count of publications begun behind the one that failed.
fn unsynced_publication(exercise: &Exercise, key: u64) -> (Checked, Value, u32) {
    use super::super::cell::binding::{RecordStep, SCRIPT, Script, Scripted};
    let dir = exercise.base.state.as_path();
    let failed = Rc::new(Cell::new(false));
    let begun = Rc::new(Cell::new(0));
    let checked = check_through(exercise, |exercise, acts, opening| {
        let call = commands::remote(exercise, acts, opening)?;
        let (failed, begun) = (Rc::clone(&failed), Rc::clone(&begun));
        // The first directory sync behind the connection is the one of the report's publication.
        let observe = move |step: RecordStep| match (step, failed.get()) {
            (RecordStep::DirectorySync, false) => failed.set(true),
            (RecordStep::Create, true) => begun.set(begun.get() + 1),
            _ => {}
        };
        SCRIPT.set(Some(Script {
            outcomes: vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))],
            reached: Vec::new(),
            observe: Box::new(observe),
        }));
        Ok(super::crash_tests::Changing {
            call,
            miss: None,
            other: Some(key),
            sent: None,
        })
    });
    drop(SCRIPT.take());
    assert!(
        failed.get(),
        "premise: the report's publication reached its directory sync"
    );
    (checked, check_report(dir, 2), begun.get())
}

/// A check whose scan reads a hit of `key` with other bytes and ends at the bare error in answer to the read
/// of `later`, and behind whose standing check start 3 opens with a report under its name: the connection
/// plants that start's records at its drop, as the standing check returns. Start 3 opens under a session of
/// its own, or, with `refused`, its open is a refused one that names no session. It returns the check's exit
/// and `RESULT`, and whether start 3's report stands byte for byte behind the check.
fn overtaken_scan(exercise: &Exercise, (key, later): (u64, u64), refused: bool) -> (Checked, bool) {
    use super::crash_tests::{Behind, later as opened_behind, refuse, second_session};
    let dir = exercise.base.state.as_path();
    let report = record_name("check", 3);
    let session = second_session(dir) + 2;
    let planted = RefCell::new((Vec::new(), None));
    let behind: Box<dyn FnOnce() + '_> = Box::new(|| {
        let names = opened_behind(exercise, (3, session), true);
        if refused {
            refuse(dir, 3);
        }
        *planted.borrow_mut() = (names, state::read(dir, &report).unwrap());
    });
    let checked = check_through(exercise, |exercise, acts, opening| {
        let call = commands::remote(exercise, acts, opening)?;
        Ok(Behind {
            call: cut_short(call, opening, (Some(key), later)),
            behind: Some(behind),
        })
    });
    let (names, seeded) = planted.into_inner();
    let stands = seeded.is_some() && state::read(dir, &report).unwrap() == seeded;
    for name in &names {
        std::fs::remove_file(dir.join(name)).unwrap();
    }
    (checked, stands)
}

/// The check of a scan that reads a hit of `key` with other bytes and ends at the bare error in answer to the
/// read of `later`, over an owner's record of the interrupted start that states another session than that
/// start's open record: the armed record of `late` stands as it was. It returns the check's exit and
/// `RESULT`, the report it left, and the refusal of the interrupted start's records as `Interrupted::all`
/// reads them. It puts the owner's record back. Then the same scan over a start history that the cell's
/// reading of a clean stop refuses: the connection removes the tenure record of start 1 at its drop, as the
/// standing check returns. It returns that check's exit and `RESULT` with the refusal, and puts the tenure
/// record back.
fn refused_record_scan(
    exercise: &Exercise,
    (key, later): (u64, u64),
) -> (Checked, Value, Option<String>, (Checked, Option<String>)) {
    use super::super::cell::exercise::clean;
    let (dir, name) = (exercise.base.state.as_path(), record_name("instant", 1));
    let stood = state::read(dir, &name).unwrap();
    let stood = stood.expect("the owner's record of start 1");
    let mut foreign: Record = serde_json::from_str(stood.trim_end()).unwrap();
    foreign.session += 1;
    state::publish(dir, &name, line(&foreign).as_bytes()).unwrap();
    let (last, opening) = last_open(exercise, WORKLOAD).unwrap();
    let refusal = Interrupted::all(dir, &exercise.base, (last, &opening)).err();
    let checked = check_through(exercise, |exercise, acts, opening| {
        let call = commands::remote(exercise, acts, opening)?;
        Ok(cut_short(call, opening, (Some(key), later)))
    });
    let report = check_report(dir, 2);
    state::publish(dir, &name, stood.as_bytes()).unwrap();
    let tenure = record_name("tenure", 1);
    let entered = state::read(dir, &tenure).unwrap();
    let entered = entered.expect("the tenure record of start 1");
    let unentered = RefCell::new(None);
    let behind: Box<dyn FnOnce() + '_> = Box::new(|| {
        std::fs::remove_file(dir.join(&tenure)).unwrap();
        *unentered.borrow_mut() = clean(dir, last, &opening, &exercise.base).err();
    });
    let unread = check_through(exercise, |exercise, acts, opening| {
        let call = commands::remote(exercise, acts, opening)?;
        Ok(super::crash_tests::Behind {
            call: cut_short(call, opening, (Some(key), later)),
            behind: Some(behind),
        })
    });
    state::publish(dir, &tenure, entered.as_bytes()).unwrap();
    (checked, report, refusal, (unread, unentered.into_inner()))
}

/// Two checks through a connection that answers the read of `twice` with `bytes` at version 0: the intact
/// bytes of the version of that key that the ledger's later fill of it superseded. The first check's scan
/// ends at the bare error in answer to the read of `later`, and the report it left is returned with it; the
/// second check's scan finishes.
fn superseded_scans(
    exercise: &Exercise,
    (twice, bytes): (u64, &[u8]),
    later: u64,
) -> (Checked, Value, Checked) {
    let through = |unread: Option<u64>| {
        check_through(exercise, |exercise, acts, opening| {
            let call = super::crash_tests::Stale {
                call: commands::remote(exercise, acts, opening)?,
                hit: Some((twice, bytes.to_vec())),
            };
            Ok(Erring {
                call,
                session: opening.session.unwrap(),
                unread,
                unfilled: Vec::new(),
                failing: None,
                foreign: None,
            })
        })
    };
    let cut = through(Some(later));
    let report = check_report(exercise.base.state.as_path(), 2);
    (cut, report, through(None))
}

/// Two checks whose standing scan ends at the bare error in answer to the read of `later` and reads no changed
/// byte, each over a ledger cut short, which is put back behind them. The first ledger ends ahead of the
/// pattern's last fill of a key below `later`, a key's second fill: that fill, whose acknowledgment took no
/// row, is the first act of the pattern that the ledger does not hold. The second ledger ends one row
/// earlier, ahead of that key's invalidation, so the first act it does not hold is no fill of the key. It
/// returns both checks and the key. Neither scan reaches a refill: each ends in its reads.
fn owed_fill_scans(exercise: &Exercise, acts: &Acts, later: u64) -> (Checked, Checked, u64) {
    use super::super::cell::ledger::LEDGER;
    let steps = acts.acts();
    let at = steps
        .iter()
        .rposition(|act| act.op == Op::Fill && act.key < later)
        .expect("a fill of a key below the last filled one");
    let owed = steps[at].key;
    assert!(
        steps[at - 1].op == Op::Invalidate && steps[at - 1].key == owed,
        "premise: the fill is the key's second, behind its invalidation"
    );
    assert!(
        (steps[at + 1..].iter()).all(|act| act.op == Op::Invalidate || act.key >= later),
        "premise: behind that fill the pattern holds no fill of a key that the scan reads"
    );
    let path = exercise.base.state.join(LEDGER);
    let kept = std::fs::read_to_string(&path).unwrap();
    // The file's first line is the ledger's header, and row `at` of the ledger is line `at + 1`.
    let cut_to = |rows: usize| {
        let held = kept.lines().take(rows + 1);
        let text: String = held.map(|row| format!("{row}\n")).collect();
        std::fs::write(&path, text).unwrap();
        check_through(exercise, |exercise, acts, opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(cut_short(call, opening, (None, later)))
        })
    };
    let owed_fill = cut_to(at);
    let unissued = cut_to(at - 1);
    std::fs::write(&path, kept).unwrap();
    (owed_fill, unissued, owed)
}

/// Two checks whose standing scan ends at a refill of its own: the read of `later` is answered as a miss, and
/// the refill that the standing check then sends for that key is answered with an error. The first check runs
/// through a connection that hands back other bytes in the hit of `key`, and the report it left is returned
/// with it; the second reads no such hit.
fn unfilled_scans(exercise: &Exercise, (key, later): (u64, u64)) -> (Checked, Value, Checked) {
    let through = |other: Option<u64>| {
        check_through(exercise, |exercise, acts, opening| {
            let call = super::crash_tests::Changing {
                call: commands::remote(exercise, acts, opening)?,
                miss: Some(later),
                other,
                sent: None,
            };
            Ok(Erring {
                call,
                session: opening.session.unwrap(),
                unread: None,
                unfilled: vec![(later, Replied::Error)],
                failing: None,
                foreign: None,
            })
        })
    };
    let hit = through(Some(key));
    let report = check_report(exercise.base.state.as_path(), 2);
    (hit, report, through(None))
}

#[test]
fn a_hit_with_other_bytes_ahead_of_a_refill_of_the_standing_check_that_ends_with_an_error_fails_the_cycle()
 {
    let given = late(SCALED_TIMEOUT_US);
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let dir = cycle.dir();
    // The interrupted start, by its records alone: start 1 was armed with `late`, opened under a session of
    // its own and left no end record. The tenure of this case is start 2, whose open is cold, so the standing
    // check refills a key whose read missed.
    cycle.started(1, &given);
    opened(&cycle, 1, SESSION);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(SCALED_LATENCY);
    let started = Started {
        ordinal: 2,
        given: &given,
        boot: None,
        counts: Some(Rc::clone(&counts)),
    };
    let (second, (sent, scans)) = tenure(&cycle, (&mut rig, &mut kept), started, &delay, |_| {
        let sent = fill(exercise, &given);
        let held = Book::open(dir, &exercise.header()).unwrap();
        let keys = filled(&held.expect("the fill's ledger").0);
        let (key, later) = (keys[0].0, keys[keys.len() - 1].0);
        assert!(key < later, "two filled keys");
        (sent.0, (key, unfilled_scans(exercise, (key, later))))
    });
    assert_eq!(
        (second.open, sent),
        (Opened::Cold, 0),
        "premise: the open is cold and the fill sent the pattern: {second:?}"
    );
    let (key, (hit, report, unanswered)) = scans;
    assert!(
        fails_on_bytes(hit.0, &hit.1),
        "a hit with other bytes read ahead of a refill of the standing check that the owner answered with \
         an error fails the cycle: {hit:?}"
    );
    assert_eq!(
        (&report["scan"], &report["other"], &report["scan_ended_at"]),
        (&json!("unfinished"), &json!([key]), &Value::Null),
        "the report says the scan did not finish and names no read as its end: {report}"
    );
    assert_eq!(
        unanswered,
        (1, Value::Null),
        "a scan that ends at such a refill behind no hit with other bytes is no result"
    );
}

/// A miss that a check read ahead of the cycle's `reuse` charges that `reuse` with nothing. Start 1 was armed
/// with `late` and stands by its start and open records alone, so no fill of it binds a key; start 2 opens
/// cold and fills the pattern. A check of start 2 misses one filled key, records it and refills it. The one
/// `reuse` then reads that key as an exact hit and has its refill acknowledged, so its record credits the
/// key. The last check reads a hit of it. It ends as the last check of the same cycle ends whose first check
/// missed no key: the same exit, the same verdict, no failing miss and no key under `missed_refilled`. Start
/// 1 left no owner's record, so the late order withholds the result of both cycles; a rule that charges each
/// recorded key that the pass credits counts a proven miss, which stands ahead of that refusal, fails the
/// first cycle with `check:missed-fill` and names the key.
#[test]
fn behind_late_a_miss_that_a_check_read_ahead_of_the_reuse_is_not_charged_to_that_reuse_s_refill() {
    let given = late(SCALED_TIMEOUT_US);
    // What the last check of such a cycle leaves, where the first check's connection misses the first
    // filled key or none: that key, the keys that the first check recorded with their rows, the round's
    // record, and the last check's exit, verdict and report.
    let cycle_with = |missing: bool| {
        let cycle = Cycle::new();
        let (exercise, dir, base) = (&cycle.exercise, cycle.dir(), cycle.base());
        cycle.started(1, &given);
        // Start 1 opened under a session of its own, another than the one that start 2 takes.
        opened(&cycle, 1, SESSION + 2);
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
        let mut kept = keeping(&counts);
        let delay = Delay::of(SCALED_LATENCY);
        let started = Started {
            ordinal: 2,
            given: &given,
            boot: None,
            counts: Some(Rc::clone(&counts)),
        };
        let (second, done) = tenure(&cycle, (&mut rig, &mut kept), started, &delay, |_| {
            let sent = fill(exercise, &given);
            let held = Book::open(dir, &exercise.header()).unwrap();
            let (key, _) = filled(&held.expect("the fill's ledger").0)[0];
            let first = check_changed(exercise, (missing.then_some(key), None));
            let noted = state::read(dir, &record_name("missed", 2)).unwrap();
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            let round: Option<Reused> = recorded(dir, "reuse", 2, base).unwrap();
            let (exit, out) = check(exercise);
            let verdict = tagged(&out, "RESULT")
                .map(|result| (result["ok"].clone(), result["reason_code"].clone()));
            let last = (exit, verdict, check_report(dir, 2));
            (sent.0, key, first.0, noted, (reused, round), last)
        });
        assert_eq!(
            (second.open, done.0, done.4.0),
            (Opened::Cold, 0, 0),
            "premise: the open is cold, the fill sent the pattern and the reuse ran: {second:?}"
        );
        let (_, key, _, noted, (_, round), last) = done;
        (key, noted, round.expect("the round's record"), last)
    };
    let (key, noted, round, (exit, verdict, report)) = cycle_with(true);
    let noted: Value =
        serde_json::from_str(noted.expect("the record of the missed keys").trim_end())
            .expect("a record");
    let rows = noted["keys"][key.to_string()].as_u64();
    assert!(
        rows.is_some_and(|rows| rows < round.pass[0]),
        "premise: the first check recorded the key at a count of rows below the pass's first: {noted}, \
         {round:?}"
    );
    assert!(
        round.keys.contains(&key) && !round.unacked.contains(&key) && round.missed.is_empty(),
        "premise: the round read the key as an exact hit and had its refill acknowledged: {round:?}"
    );
    let (_, unmissed, _, control) = cycle_with(false);
    assert_eq!(
        unmissed, None,
        "premise: the control's first check missed no key"
    );
    let counted = |report: &Value| {
        (
            report["missed_failing"].clone(),
            report.get("missed_refilled").cloned(),
        )
    };
    assert_eq!(
        (exit, &verdict, counted(&report)),
        (control.0, &control.1, counted(&control.2)),
        "the last check ends as that of the cycle whose first check missed no key: {report}"
    );
    assert_eq!(
        (
            report.get("missed_refilled"),
            verdict.map(|(_, reason)| reason)
        ),
        (None, control.1.map(|(_, reason)| reason)),
        "the report names no key whose refill the round had acknowledged and that a check then missed: \
         {report}"
    );
    assert_ne!(
        report["missed_failing"].as_u64(),
        Some(1),
        "the miss that the first check read fails nothing at the last check: {report}"
    );
}

#[test]
fn the_same_hit_ahead_of_such_a_refill_behind_a_start_armed_with_a_held_instant_stays_the_standing_exit()
 {
    let held = Given {
        instant: Some(Instant::PayloadWrite),
        ..Given::default()
    };
    let given = Given::default();
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let dir = cycle.dir();
    // The interrupted start, by its records alone: start 1 was armed with a held instant, opened under a
    // session of its own and left no end record. The tenure of this case is start 2, which was given no
    // instant and whose open is cold, so the standing check refills a key whose read missed.
    cycle.started(1, &held);
    opened(&cycle, 1, SESSION);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(SCALED_LATENCY);
    let started = Started {
        ordinal: 2,
        given: &given,
        boot: None,
        counts: None,
    };
    let (second, (sent, scans)) = tenure(&cycle, (&mut rig, &mut kept), started, &delay, |_| {
        let sent = fill(exercise, &given);
        let ledger = Book::open(dir, &exercise.header()).unwrap();
        let keys = filled(&ledger.expect("the fill's ledger").0);
        let (key, later) = (keys[0].0, keys[keys.len() - 1].0);
        assert!(key < later, "two filled keys");
        // The scan of the case above: other bytes in the hit of `key`, a miss of `later`, and the standing
        // check's refill of `later` answered with an error.
        let cut = check_through(exercise, |exercise, acts, opening| {
            let call = super::crash_tests::Changing {
                call: commands::remote(exercise, acts, opening)?,
                miss: Some(later),
                other: Some(key),
                sent: None,
            };
            Ok(Erring {
                call,
                session: opening.session.unwrap(),
                unread: None,
                unfilled: vec![(later, Replied::Error)],
                failing: None,
                foreign: None,
            })
        });
        let report = state::read(dir, &record_name("check", 2)).unwrap();
        // The same hit in a scan that finishes.
        let finished = check_changed(exercise, (None, Some(key)));
        (sent.0, (cut, report, finished))
    });
    assert_eq!(
        (second.open, sent),
        (Opened::Cold, 0),
        "premise: the open is cold and the fill sent the pattern: {second:?}"
    );
    let (cut, report, finished) = scans;
    assert_eq!(
        (cut, report),
        ((1, Value::Null), None),
        "behind an interrupted start that was armed with another instant than late, a scan that ends at \
         such a refill stays the standing check's exit of 1, with no RESULT and no report, whatever it read"
    );
    assert!(
        fails_on_bytes(finished.0, &finished.1),
        "premise: the scan reads the hit with other bytes, which fails the cycle where the scan finishes: \
         {finished:?}"
    );
}

/// How a connection of the case below ends the standing scan at the read of its key, ahead of that check's
/// report and at an answer that is no error, no refusal and no missing reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// The read's hit comes under another session than the open record's.
    Session,
    /// The read is answered as the owner of another run or cycle answers.
    Foreign,
    /// The read is answered with an acknowledgment.
    Acked,
    /// The read is answered as mismatched.
    Mismatched,
    /// The read misses, and another writer's row stands in the ledger behind the book that the standing check
    /// holds: the ledger refuses the room of the refill's row, ahead of the refill's request.
    Room,
    /// The read misses, and the sync of the refill's row fails: the owner acknowledged the refill, and the
    /// ledger holds no row of it.
    Append,
}

/// A connection that ends the standing scan at the read of `at` as `end` says.
struct Ending<'d, C> {
    call: C,
    at: u64,
    end: End,
    dir: &'d Path,
}

impl<C: Call> Call for Ending<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        use super::super::cell::ledger::{FAILED_SYNCS, LEDGER, Line};
        let mut reply = self.call.call(request)?;
        if request.op != Op::Get || request.key != self.at {
            return Ok(reply);
        }
        match self.end {
            End::Session => reply.session += 1,
            End::Foreign => reply.replied = Replied::Foreign,
            End::Acked => reply.replied = Replied::Acked,
            End::Mismatched => reply.replied = Replied::Mismatched,
            End::Room => {
                // The row of a refill of the key, as another writer appends it: the key's last fill under
                // the next sequence number and the session of the ledger's last row.
                let path = self.dir.join(LEDGER);
                let text = std::fs::read_to_string(&path).unwrap();
                let rows = text.lines().skip(1);
                let rows: Vec<Line> = rows.map(|row| serde_json::from_str(row).unwrap()).collect();
                let mut fills = rows.iter().filter(|row| row.key == self.at);
                let fill = fills.next_back().expect("a row of the key");
                assert_eq!(fill.op, Op::Fill, "premise: the key's last row is a fill");
                let row = Line {
                    seq: rows.len() as u64,
                    session: rows[rows.len() - 1].session,
                    ..*fill
                };
                let row = serde_json::to_string(&row).unwrap() + "\n";
                std::fs::write(&path, text + &row).unwrap();
                reply.replied = Replied::Miss;
            }
            End::Append => {
                FAILED_SYNCS.set(1);
                reply.replied = Replied::Miss;
            }
        }
        Ok(reply)
    }
}

#[test]
fn a_hit_with_other_bytes_ahead_of_any_end_of_the_standing_scan_fails_the_cycle_and_the_same_end_behind_no_such_hit_is_no_result()
 {
    use super::super::cell::ledger::FAILED_SYNCS;
    use super::super::cell::pattern::Fate;
    use super::crash_tests::{Changing, Stale, later as opened_behind, refuse, second_session};
    let given = late(SCALED_TIMEOUT_US);
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let dir = cycle.dir();
    // The interrupted start, by its records alone: start 1 was armed with `late`, opened under a session of
    // its own and left no end record. The tenure of this case is start 2, whose open is cold, so the standing
    // check refills a key whose read missed.
    cycle.started(1, &given);
    opened(&cycle, 1, SESSION);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(SCALED_LATENCY);
    let started = Started {
        ordinal: 2,
        given: &given,
        boot: None,
        counts: Some(Rc::clone(&counts)),
    };
    let ends = [
        End::Session,
        End::Foreign,
        End::Acked,
        End::Mismatched,
        End::Room,
        End::Append,
    ];
    let (second, (sent, key, scans, adopted)) =
        tenure(&cycle, (&mut rig, &mut kept), started, &delay, |_| {
            let sent = fill(exercise, &given);
            let held = Book::open(dir, &exercise.header()).unwrap();
            let keys = filled(&held.expect("the fill's ledger").0);
            let (key, later) = (keys[0].0, keys[keys.len() - 1].0);
            assert!(key < later, "two filled keys");
            // Each end twice: behind other bytes in the hit of `key`, with the report that check left and
            // the requests it sent, and behind no such hit.
            let through = |end: End, other: Option<u64>| {
                let requests = RefCell::new(Vec::new());
                let checked = check_through(exercise, |exercise, acts, opening| {
                    let call = Changing {
                        call: commands::remote(exercise, acts, opening)?,
                        miss: None,
                        other,
                        sent: Some(&requests),
                    };
                    let at = later;
                    Ok(Ending { call, at, end, dir })
                });
                let unspent = FAILED_SYNCS.replace(0);
                (checked, requests.into_inner(), unspent)
            };
            let scans = ends.map(|end| {
                let (hit, requests, unspent) = through(end, Some(key));
                let report = state::read(dir, &record_name("check", 2)).unwrap();
                let (bare, _, _) = through(end, None);
                (hit, report, bare, requests, unspent)
            });
            // Behind a refused open of the last start, start 3, the standing check adopts the owner of start 2
            // and holds its answers to no session. Each scan ends at the bare error in answer to the read of
            // `later`. Three run behind an open record that names no session: one behind other bytes in the
            // hit of `key`, one behind no such hit, and one behind a hit of `twice` with the intact bytes of
            // its first version, which the ledger's second fill of the key superseded. The fourth is the first
            // again behind an open record that names a session of its own, another than that owner's.
            let session = second_session(dir);
            let planted = opened_behind(exercise, (3, session), false);
            refuse(dir, 3);
            let twice = (0..later).find(|&key| cycle.acts.fate(key) == Fate::Twice);
            let twice =
                twice.expect("a key below the last filled one that the pattern fills twice");
            let first = cycle.acts.issued(twice) - 1;
            let behind_refused = |other: Option<u64>, hit: Option<(u64, Vec<u8>)>| {
                let requests = RefCell::new(Vec::new());
                let checked = check_through(exercise, |exercise, acts, opening| {
                    let call = Stale {
                        call: commands::remote(exercise, acts, opening)?,
                        hit,
                    };
                    let call = Changing {
                        call,
                        miss: None,
                        other,
                        sent: Some(&requests),
                    };
                    Ok(Erring {
                        call,
                        session,
                        unread: Some(later),
                        unfilled: Vec::new(),
                        failing: None,
                        foreign: None,
                    })
                });
                let name = record_name("check", 3);
                let report = state::read(dir, &name).unwrap();
                let _ = std::fs::remove_file(dir.join(&name));
                (checked, report, requests.into_inner())
            };
            let unnamed = behind_refused(Some(key), None);
            let bare = behind_refused(None, None);
            let stale = behind_refused(None, Some((twice, cycle.acts.content(twice, first))));
            let name = record_name("open", 3);
            let open = state::read(dir, &name).unwrap().expect("the open record");
            let mut open: Value = serde_json::from_str(open.trim_end()).unwrap();
            let own = session + 2;
            (open["generation"], open["session"]) = ((own >> 32).into(), own.into());
            state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
            let named = behind_refused(Some(key), None);
            for name in &planted {
                std::fs::remove_file(dir.join(name)).unwrap();
            }
            let adopted = (unnamed, bare, stale, named, twice);
            (sent.0, (key, later), scans, adopted)
        });
    assert_eq!(
        (second.open, sent),
        (Opened::Cold, 0),
        "premise: the open is cold and the fill sent the pattern: {second:?}"
    );
    let (key, later) = key;
    let mut unjudged = Vec::new();
    for (end, (hit, report, bare, requests, unspent)) in ends.into_iter().zip(scans) {
        let refills = requests.iter().filter(|(op, _)| *op == Op::Fill);
        // What the standing check sent last, and the refills it sent: it ended at the read of `later`; or,
        // behind every read, ahead of the request of that key's refill; or at that refill, whose row the
        // ledger did not take.
        let (last, sent) = match end {
            End::Room => ((Op::Get, exercise.keys - 1), Vec::new()),
            End::Append => ((Op::Fill, later), vec![(Op::Fill, later)]),
            _ => ((Op::Get, later), Vec::new()),
        };
        assert_eq!(
            (
                requests.last(),
                refills.copied().collect::<Vec<_>>(),
                unspent
            ),
            (Some(&last), sent, 0),
            "premise, {end:?}: where the standing check ended"
        );
        if !fails_on_bytes(hit.0, &hit.1) {
            unjudged.push((end, hit));
            continue;
        }
        let report = report.expect("the check report");
        let report: Value = serde_json::from_str(report.trim_end()).unwrap();
        assert_eq!(
            (&report["scan"], &report["other"], &report["scan_ended_at"]),
            (&json!("unfinished"), &json!([key]), &Value::Null),
            "{end:?}: the report says the scan did not finish and names no read as its end: {report}"
        );
        assert_eq!(
            bare,
            (1, Value::Null),
            "{end:?}: the same end behind no hit with other bytes is no result"
        );
    }
    assert!(
        unjudged.is_empty(),
        "a hit with other bytes read ahead of an end of the standing scan fails the cycle, and at these \
         ends the check printed no failing RESULT: {unjudged:?}"
    );
    let (unnamed, bare, stale, named, twice) = adopted;
    let (checked, report, requests) = unnamed;
    // The connection answers the read of `later` itself, with the bare error, and hands it on to no owner.
    let below = (0..later).map(|read| (Op::Get, read));
    assert!(
        key < later && requests == below.collect::<Vec<_>>(),
        "premise: behind the refused open the standing check read key {key} and ended at the read of key \
         {later}: {requests:?}"
    );
    // What the check of start 3 left behind such a scan: its exit and `RESULT`, which states the refused open,
    // and the hits with other bytes and the read with no answer that its report of the unfinished scan names.
    let left = |(checked, report, _): &(Checked, Option<String>, Vec<(Op, u64)>)| {
        let report = report.as_deref().map(|report| {
            let report: Value = serde_json::from_str(report.trim_end()).unwrap();
            assert_eq!(report["scan"], json!("unfinished"), "{report}");
            (report["other"].clone(), report["scan_ended_at"].clone())
        });
        let refused = checked.1["open"] == json!("refused");
        (fails_on_bytes(checked.0, &checked.1) && refused, report)
    };
    assert_eq!(
        left(&(checked, report, requests)),
        (true, Some((json!([key]), json!(later)))),
        "behind a refused open of the last start whose record names no session, a hit with other bytes that \
         the standing check read through the owner that still listens fails the cycle ahead of the bare \
         error, and the report says that the scan did not finish"
    );
    assert_eq!(
        (bare.0, bare.1),
        ((1, Value::Null), None),
        "the same scan behind no such hit ends as the standing check did, with no RESULT and no report"
    );
    assert_eq!(
        left(&stale),
        (true, Some((json!([twice]), json!(later)))),
        "behind the same open the tap keeps the version of a hit, so the intact bytes of the first version of \
         key {twice}, which the ledger's second fill superseded, fail the cycle as a hit with other bytes"
    );
    assert_eq!(
        left(&named),
        (true, Some((json!([key]), json!(later)))),
        "behind a refused open whose record names a session of its own, the hit with other bytes that came \
         under the adopted owner's session fails the cycle as well"
    );
}

/// The emptied row beside the cold one of the case above. Behind a warm open whose segment clock reads
/// untrusted, the standing check refills a missed key only where the key's last ledger row stands under another
/// session than the open's. In both rows the scan reads other bytes in one hit and one miss, and the ledger
/// refuses the room of that miss's refill, so every read was answered and no refill was sent. Where the ledger's
/// last row of the missed key stands under the interrupted start's session, the refill was owed: the cycle fails
/// with `check:1`, and the report says that the scan did not finish. Where that row stands under the open's own
/// session, no refill of the key was owed, and the exit is judged no further.
#[test]
fn behind_an_emptied_open_a_refused_room_of_an_owed_refill_fails_the_cycle_on_a_hit_with_other_bytes_and_a_key_of_the_open_s_session_owes_none()
 {
    use super::crash_tests::Changing;
    let given = late(SCALED_TIMEOUT_US);
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let dir = cycle.dir();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(SCALED_LATENCY);
    let started = |ordinal, boot| Started {
        ordinal,
        given: &given,
        boot,
        counts: Some(Rc::clone(&counts)),
    };
    // Start 1 writes the pattern under its own session and is killed.
    let first = started(1, None);
    let (first, sent) = tenure(&cycle, (&mut rig, &mut kept), first, &delay, |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!((first.open, sent.0), (Opened::Cold, 0), "{first:?}");
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let second = started(2, Some(NEXT_BOOT));
    let (second, rows) = tenure(&cycle, (&mut rig, &mut kept), second, &delay, |_| {
        let held = Book::open(dir, &exercise.header()).unwrap();
        let keys = filled(&held.expect("the fill's ledger").0);
        let (key, missed, later) = (keys[0].0, keys[1].0, keys[keys.len() - 1].0);
        assert!(key < missed && missed < later, "three filled keys");
        // The cycle's records as a cycle under the segment clock states them: the clock's mark, the cold open
        // of start 1 with a reading that was not taken, and the open of start 2 as a warm load under an
        // untrusted reading.
        let clocked = |ordinal: u64, reading: &str, reason: Option<&str>, load: Value| {
            let name = record_name("open", ordinal);
            let text = state::read(dir, &name).unwrap().expect("the open record");
            let mut open: Value = serde_json::from_str(text.trim_end()).unwrap();
            open["clock"] = json!({"provider": "segment", "reading": reading, "reason": reason});
            open["load"] = load;
            state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
        };
        let mark = super::super::cell::rules::Clock::mark();
        state::publish(dir, super::super::cell::rules::CLOCK_MARK, mark.as_bytes()).unwrap();
        clocked(1, "unread", None, Value::Null);
        let load = json!({"installed": 0, "omitted": keys.len(), "cause": null, "reason": null});
        clocked(2, "untrusted", Some("UnorderedWriter"), load);
        let (_, opening) = last_open(exercise, WORKLOAD).unwrap();
        // One check whose scan reads other bytes in the hit of `key` and a miss of `missed`, at which another
        // writer's row of that key's refill stands in the ledger behind the book that the check holds: the
        // ledger refuses the room of the refill's row. It returns the check, the report that the check left
        // and the session of the ledger's last row ahead of it, which the planted row takes.
        let refused = || {
            let _ = std::fs::remove_file(dir.join(record_name("check", 2)));
            let tail = Book::open(dir, &exercise.header()).unwrap();
            let tail = tail.and_then(|(ledger, _)| ledger.lines.last().map(|line| line.session));
            let requests = RefCell::new(Vec::new());
            let checked = check_through(exercise, |exercise, acts, opening| {
                let call = Changing {
                    call: commands::remote(exercise, acts, opening)?,
                    miss: None,
                    other: Some(key),
                    sent: Some(&requests),
                };
                let (at, end) = (missed, End::Room);
                Ok(Ending { call, at, end, dir })
            });
            let report = state::read(dir, &record_name("check", 2)).unwrap();
            let refills = requests.borrow().iter().any(|(op, _)| *op == Op::Fill);
            (checked, report, (tail, refills))
        };
        let owed = refused();
        // A check that refills `later` under the open's session, so that the ledger's last row stands under it.
        let refilled = check_changed(exercise, (Some(later), None));
        let own = refused();
        (opening, key, owed, refilled, own)
    });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let (opening, key, owed, refilled, own) = rows;
    assert!(
        opening.emptied() && opening.session.is_some(),
        "premise: the open of start 2 reads warm under an untrusted reading of the segment clock: \
         {opening:?}"
    );
    let (checked, report, placed) = owed;
    assert!(
        placed.0.is_some() && placed.0 != opening.session && !placed.1,
        "premise: the row planted at the first refusal stands under the interrupted start's session, and \
         the check sent no refill: {placed:?}"
    );
    assert!(
        fails_on_bytes(checked.0, &checked.1),
        "a refill that the emptied open owed and whose room the ledger refused leaves a scan that did not \
         finish: the hit with other bytes fails the cycle: {checked:?}"
    );
    let report = report.expect("the check report");
    let report: Value = serde_json::from_str(report.trim_end()).unwrap();
    assert_eq!(
        (&report["scan"], &report["other"]),
        (&json!("unfinished"), &json!([key])),
        "{report}"
    );
    let (checked, report, placed) = own;
    assert!(
        placed.0 == opening.session && !placed.1,
        "premise: the check between the rows refilled a key under the open's session, so the row planted \
         at the second refusal stands under that session, and the check sent no refill: {placed:?}, \
         {refilled:?}"
    );
    assert_eq!(
        (checked, report),
        ((1, Value::Null), None),
        "the one missed key's last row stands under the open's own session, so the standing check owed no \
         refill of it: the exit stays the standing check's, with no RESULT and no report"
    );
}

/// No row of the standing check backs a refill of a pass. Each of the two cycles is settled behind `late`, and
/// its start 2 opens warm under an untrusted reading of the segment clock, so its standing check refills a
/// missed key whose last ledger row stands under the interrupted session. The check of each misses the first
/// filled key, which the reuse record of start 2 credits. In the first cycle the pass of `reuse` ran: the
/// ledger holds its refill of the key under the session of start 2, the check owes no refill of it, and the
/// miss is charged to the refill that the pass acknowledged: the report names the key under
/// `missed_refilled`. In the second cycle the same record stands and no
/// pass ran: the one fill of the key under that session is the row of the check's own refill, which the
/// crash's rules leave out, so no row backs the record. The miss still fails that cycle, as the loss of a
/// fill that the interrupted session owes, and the report names no refill of the tenure as lost.
#[test]
fn behind_an_emptied_open_the_row_of_the_standing_check_s_own_refill_backs_no_refill_of_the_reuse_record()
 {
    // One cycle: the text of the reuse record of start 2, the check that missed `key`, its report, the fills
    // of `key` that the check appended, and `key`. With `stated` that text is published as the record and no
    // pass runs; with none the pass runs.
    fn judged_behind(stated: Option<&str>) -> (String, (i32, Value), Value, usize, u64) {
        let given = late(SCALED_TIMEOUT_US);
        let cycle = Cycle::new();
        let exercise = &cycle.exercise;
        let (dir, base) = (cycle.dir(), cycle.base());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
        let mut kept = keeping(&counts);
        let delay = Delay::of(SCALED_LATENCY);
        let started = |ordinal, boot| Started {
            ordinal,
            given: &given,
            boot,
            counts: Some(Rc::clone(&counts)),
        };
        let first = started(1, None);
        let (first, (sent, reused, settled)) =
            tenure(&cycle, (&mut rig, &mut kept), first, &delay, |kill| {
                let sent = fill(exercise, &given);
                let start_us = wall_us();
                delay.raise(true);
                let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
                delay.raise(false);
                delayed(dir, &Delayed::name(base), (start_us, wall_us()), 30);
                let settled =
                    waited(|waiting, out| settling(base, own_euid(), Form::Settled, waiting, out));
                kill.store(true, Ordering::Release);
                (sent, reused, settled)
            });
        assert_eq!(first.open, Opened::Cold, "{first:?}");
        assert_eq!((sent.0, reused, settled.0), (0, 0, 0), "{}", settled.1);
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let keys = filled(&cycle.ledger());
        let key = keys[0].0;
        let name = record_name("reuse", 2);
        let second = started(2, Some(NEXT_BOOT));
        let (second, (text, checked, appended)) =
            tenure(&cycle, (&mut rig, &mut kept), second, &delay, |_| {
                match stated {
                    Some(text) => state::publish(dir, &name, text.as_bytes()).unwrap(),
                    None => {
                        let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
                        assert_eq!(reused, 0, "premise: the pass of start 2");
                    }
                }
                let quiet = waited(|waiting, out| quieting(base, own_euid(), waiting, out));
                assert_eq!(quiet.0, 0, "{}", quiet.1);
                // The cycle's records as a cycle under the segment clock states them, as in the case above.
                let clocked = |ordinal: u64, reading: &str, reason: Option<&str>, load: Value| {
                    let name = record_name("open", ordinal);
                    let text = state::read(dir, &name).unwrap().expect("the open record");
                    let mut open: Value = serde_json::from_str(text.trim_end()).unwrap();
                    open["clock"] =
                        json!({"provider": "segment", "reading": reading, "reason": reason});
                    open["load"] = load;
                    state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
                };
                let mark = super::super::cell::rules::Clock::mark();
                state::publish(dir, super::super::cell::rules::CLOCK_MARK, mark.as_bytes())
                    .unwrap();
                clocked(1, "unread", None, Value::Null);
                let load =
                    json!({"installed": 0, "omitted": keys.len(), "cause": null, "reason": null});
                clocked(2, "untrusted", Some("UnorderedWriter"), load);
                let fills = || {
                    let held = Book::open(dir, &exercise.header()).unwrap();
                    let rows = held.expect("the cycle's ledger").0.lines;
                    let of_key = |line: &&super::super::cell::ledger::Line| {
                        line.key == key && line.op == Op::Fill
                    };
                    rows.iter().filter(of_key).count()
                };
                let before = fills();
                let text = state::read(dir, &name).unwrap().expect("the reuse record");
                let checked = check_changed(exercise, (Some(key), None));
                (text, checked, fills() - before)
            });
        assert_eq!(second.open, Opened::Warm, "{second:?}");
        (text, checked, check_report(dir, 2), appended, key)
    }
    let (record, checked, report, appended, key) = judged_behind(None);
    assert_eq!(
        appended, 0,
        "premise: the pass refilled the key under the session of start 2, so the check owes no refill"
    );
    assert_eq!(
        (
            checked.0,
            checked.1["ok"].as_bool(),
            &report["missed_failing"],
            report.get("missed_refilled")
        ),
        (0, Some(false), &json!(1), Some(&json!([key]))),
        "behind the row of the pass's own refill the miss is charged to it and fails the cycle: \
         {checked:?}, {report}"
    );
    let (_, checked, report, appended, _) = judged_behind(Some(&record));
    assert_eq!(
        appended, 1,
        "premise: with no row of a pass, the check refills the key that it missed"
    );
    assert_eq!(
        (
            checked.0,
            checked.1["ok"].as_bool(),
            &report["missed_failing"],
            report.get("missed_refilled")
        ),
        (0, Some(false), &json!(1), None),
        "the row of the check's own refill backs no refill of the record: the miss fails the cycle as a \
         fill that the interrupted session owes, and the report names no refill of the tenure as lost: \
         {checked:?}, {report}"
    );
}

/// One cycle that is settled behind `late` and killed, and its second tenure. Where `lacking[0]`, the `reuse`
/// of the first tenure reads the first filled key as a miss, and where `lacking[1]`, the pass of the second
/// tenure does. The second tenure runs its pass and `quiet`, and
/// then `commands` with the cycle's state directory, its exercise and the first and the last filled key. It
/// returns what `commands` returned.
fn behind_a_settled_late_cycle<T: Send>(
    lacking: [bool; 2],
    commands: impl FnOnce(&Path, &Exercise, (u64, u64)) -> T + Send,
) -> T {
    let given = late(SCALED_TIMEOUT_US);
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(SCALED_LATENCY);
    let started = |ordinal, boot| Started {
        ordinal,
        given: &given,
        boot,
        counts: Some(Rc::clone(&counts)),
    };
    let first = started(1, None);
    let (first, (sent, reused, settled)) =
        tenure(&cycle, (&mut rig, &mut kept), first, &delay, |kill| {
            let sent = fill(exercise, &given);
            let held = Book::open(dir, &exercise.header()).unwrap();
            let missed = filled(&held.expect("the cycle's ledger").0)[0].0;
            let reading = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(super::crash_tests::Changing {
                    call,
                    miss: lacking[0].then_some(missed),
                    other: None,
                    sent: None,
                })
            };
            let start_us = wall_us();
            delay.raise(true);
            let reused = reusing(exercise, own_euid(), reading, &mut clock_us);
            delay.raise(false);
            delayed(dir, &Delayed::name(base), (start_us, wall_us()), 30);
            let settled =
                waited(|waiting, out| settling(base, own_euid(), Form::Settled, waiting, out));
            kill.store(true, Ordering::Release);
            (sent, reused, settled)
        });
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!((sent.0, reused, settled.0), (0, 0, 0), "{}", settled.1);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let keys = filled(&cycle.ledger());
    let ends = (keys[0].0, keys[keys.len() - 1].0);
    let second = started(2, Some(NEXT_BOOT));
    let (second, done) = tenure(&cycle, (&mut rig, &mut kept), second, &delay, |_| {
        let reading = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(super::crash_tests::Changing {
                call,
                miss: lacking[1].then_some(ends.0),
                other: None,
                sent: None,
            })
        };
        let reused = reusing(exercise, own_euid(), reading, &mut clock_us);
        assert_eq!(reused, 0, "premise: the pass of start 2");
        let quiet = waited(|waiting, out| quieting(base, own_euid(), waiting, out));
        assert_eq!(quiet.0, 0, "{}", quiet.1);
        commands(dir, exercise, ends)
    });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    done
}

/// A settle record that does not read, and an armed record of the judged start that does not read, stand as
/// refusals beside a miss that the rules count. The cycle is settled behind `late`, and the check of start 2
/// misses the first filled key, whose refill the pass of start 2 had acknowledged: the miss fails the cycle.
/// With bytes that are no record under the settle record's name, and then under the name of the armed record
/// of start 2, the miss still fails the cycle, and the report names the record that did not read under
/// `refused`. Each of the two beside a check that misses nothing withholds the result.
#[test]
fn a_settle_record_and_an_armed_record_of_the_judged_start_that_do_not_read_stand_beside_a_counted_miss()
 {
    let (plain, unsettled, unarmed) =
        behind_a_settled_late_cycle([false, false], |dir, exercise, ends| {
            // One check that misses `miss`, with its report.
            let judged = |miss: Option<u64>| {
                let checked = check_changed(exercise, (miss, None));
                (checked, check_report(dir, 2))
            };
            let key = Some(ends.0);
            let plain = judged(key);
            let settle = record_name("settle", 1);
            let stated = state::read(dir, &settle).unwrap();
            let stated = stated.expect("the settle record");
            state::publish(dir, &settle, b"no record\n").unwrap();
            let unsettled = [judged(key), judged(None)];
            state::publish(dir, &settle, stated.as_bytes()).unwrap();
            let armed = dir.join(record_name("armed", 2));
            std::fs::write(&armed, b"no record\n").unwrap();
            let unarmed = [judged(key), judged(None)];
            std::fs::remove_file(&armed).unwrap();
            (plain, unsettled, unarmed)
        });
    let ((exit, result), report) = plain;
    assert_eq!(
        (
            exit,
            result["ok"].as_bool(),
            &report["missed_failing"],
            report.get("refused")
        ),
        (0, Some(false), &json!(1), None),
        "premise: the miss of a key whose refill the pass acknowledged fails the cycle: {report}"
    );
    for (record, [lost, whole]) in [("cell-settle.1", unsettled), ("cell-armed.2", unarmed)] {
        let ((exit, result), report) = lost;
        let named = report["refused"].as_str().unwrap_or_default();
        assert_eq!(
            (
                exit,
                result["ok"].as_bool(),
                &report["missed_failing"],
                &report["no_result"]
            ),
            (0, Some(false), &json!(1), &Value::Null),
            "{record} does not read: the miss that the rules counted still fails the cycle: {report}"
        );
        assert!(
            named.contains(record) && !named.contains("no settle stated"),
            "{record}: the report names the record that did not read under `refused`, and says of no \
             settle record that none was stated: {report}"
        );
        let ((exit, result), report) = whole;
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (exit, &result, &report["result"]),
            (1, &Value::Null, &Value::Null),
            "{record} does not read beside a check that misses nothing: the cycle is no result: {report}"
        );
        assert!(told.contains(record), "{record}: {report}");
    }
}

/// A scan behind `late` that ends on the channel keeps a carried miss, as it keeps a hit. The `reuse` of the
/// first tenure reads a miss of one filled key, which no interruption can account for; the cycle is settled
/// behind `late` and killed, and the pass of start 2 reads each key. A check whose scan finishes fails the
/// cycle on the miss that the record of start 1 names. A check whose scan ends at a bare error in answer to a
/// read prints no standing verdict: the miss that the records carry still fails the cycle, with
/// `check:missed-fill`, in a report whose scan reads unfinished. Where the reuse record of start 2 is gone
/// and its reservation stands, that report names the reservation under `refused` beside the failure.
#[test]
fn a_scan_behind_late_that_does_not_finish_keeps_a_miss_that_a_reuse_record_of_the_cycle_carries() {
    let (finished, cut, unrecorded) =
        behind_a_settled_late_cycle([true, false], |dir, exercise, (_, later)| {
            let finished = (check_changed(exercise, (None, None)), check_report(dir, 2));
            let unfinished = || {
                let cut = check_through(exercise, |exercise, acts, opening| {
                    let call = commands::remote(exercise, acts, opening)?;
                    Ok(cut_short(call, opening, (None, later)))
                });
                (cut, check_report(dir, 2))
            };
            let cut = unfinished();
            std::fs::remove_file(dir.join(record_name("reuse", 2))).unwrap();
            (finished, cut, unfinished())
        });
    let ((exit, result), report) = finished;
    assert_eq!(
        (
            exit,
            result["reason_code"].as_str(),
            report.get("missed_carried"),
            report.get("scan")
        ),
        (0, Some("check:missed-fill"), Some(&json!(1)), None),
        "premise: behind a scan that finished the miss of the first tenure's reuse fails the cycle: {report}"
    );
    let ((exit, result), report) = cut;
    assert_eq!(
        (
            exit,
            result["ok"].as_bool(),
            result["reason_code"].as_str(),
            report.get("missed_carried"),
            &report["scan"],
            &report["reuse_other"]
        ),
        (
            0,
            Some(false),
            Some("check:missed-fill"),
            Some(&json!(1)),
            &json!("unfinished"),
            &json!(false)
        ),
        "a scan that ended at a read with no answer keeps the carried miss: {report}"
    );
    assert_eq!(report.get("refused"), None, "{report}");
    let ((exit, result), report) = unrecorded;
    let named = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, result["reason_code"].as_str(), &report["scan"]),
        (0, Some("check:missed-fill"), &json!("unfinished")),
        "the carried miss stands beside a reservation that no reuse record follows: {report}"
    );
    assert!(
        named.contains("start 2 holds the reservation of a reuse and no reuse record"),
        "the report names the reservation beside the failure: {report}"
    );
}

/// A scan behind `late` that ends on the channel judges the judged start's own record by its own debt. The
/// cycle is settled behind `late` and killed, and the pass of start 2 reads a miss of one filled key, whose
/// fill the interrupted session owes. A check whose scan finishes fails the cycle on that miss, by the rules
/// of the start's own check. A check whose scan ends at a bare error in answer to a read prints no standing
/// verdict, and none of those rules follows it: the miss that the start's own record names still fails the
/// cycle, with `check:missed-fill`, in a report whose scan reads unfinished.
#[test]
fn a_scan_behind_late_that_does_not_finish_keeps_a_miss_of_an_owed_fill_in_the_judged_start_s_own_record()
 {
    let (finished, cut) =
        behind_a_settled_late_cycle([false, true], |dir, exercise, (_, later)| {
            let finished = (check_changed(exercise, (None, None)), check_report(dir, 2));
            let cut = check_through(exercise, |exercise, acts, opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(cut_short(call, opening, (None, later)))
            });
            (finished, (cut, check_report(dir, 2)))
        });
    let ((exit, result), report) = finished;
    assert_eq!(
        (
            exit,
            result["reason_code"].as_str(),
            &report["missed_failing"],
            report.get("scan")
        ),
        (0, Some("check:missed-fill"), &json!(1), None),
        "premise: behind a scan that finished the miss of the pass of start 2 fails the cycle: {report}"
    );
    let ((exit, result), report) = cut;
    assert_eq!(
        (
            exit,
            result["ok"].as_bool(),
            result["reason_code"].as_str(),
            report.get("missed_carried"),
            &report["scan"]
        ),
        (
            0,
            Some(false),
            Some("check:missed-fill"),
            Some(&json!(1)),
            &json!("unfinished")
        ),
        "a scan that ended at a read with no answer keeps the miss that the start's own record names: \
         {report}"
    );
}

#[test]
fn an_unfinished_scan_fails_a_hit_at_the_version_that_its_key_s_last_invalidation_covers_with_check_2()
 {
    use super::crash_tests::{Stale, later as opened_behind, refuse, second_session};
    let given = late(SCALED_TIMEOUT_US);
    let cycle = Cycle::of(12);
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let dir = cycle.dir();
    // The interrupted start, by its records alone, as in the case above; the tenure of this case is start 2.
    cycle.started(1, &given);
    opened(&cycle, 1, SESSION);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(SCALED_LATENCY);
    let started = Started {
        ordinal: 2,
        given: &given,
        boot: None,
        counts: Some(Rc::clone(&counts)),
    };
    let (second, (sent, scans)) = tenure(&cycle, (&mut rig, &mut kept), started, &delay, |_| {
        let sent = fill(exercise, &given);
        let held = Book::open(dir, &exercise.header()).unwrap();
        let ledger = held.expect("the fill's ledger").0;
        let rows = |key: u64| -> Vec<(Op, u64)> {
            let own = ledger.lines.iter().filter(|line| line.key == key);
            own.map(|line| (line.op, line.version)).collect()
        };
        // The scan ends at the bare error in answer to the read of the pattern's last key. Below it: a key
        // whose rows end at the invalidation of its one fill, and a key that the ledger fills again behind
        // its invalidation.
        let last = exercise.keys - 1;
        let gone = (0..last).find_map(|key| match rows(key)[..] {
            [(Op::Fill, filled), (Op::Invalidate, covered)] if filled == covered => {
                Some((key, filled))
            }
            _ => None,
        });
        let twice = (0..last).find(|&key| {
            matches!(
                rows(key)[..],
                [(Op::Fill, first), (Op::Invalidate, covered), (Op::Fill, second)]
                    if covered == first && second == first + 1
            )
        });
        let (Some((gone, version)), Some(twice)) = (gone, twice) else {
            return (sent.0, None);
        };
        let served = superseded_scans(exercise, (gone, &acts.content(gone, version)), last);
        let own = check_through(exercise, |exercise, acts, opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(cut_short(call, opening, (None, last)))
        });
        // The served removal behind a refused open of the last start: start 3, whose open record names no
        // session, so the standing check reads the same hit through the owner of start 2 and ends at the
        // same bare error.
        let session = second_session(dir);
        let planted = opened_behind(exercise, (3, session), false);
        refuse(dir, 3);
        let hit = Some((gone, acts.content(gone, version)));
        let adopted = check_through(exercise, |exercise, acts, opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(Erring {
                call: Stale { call, hit },
                session,
                unread: Some(last),
                unfilled: Vec::new(),
                failing: None,
                foreign: None,
            })
        });
        let name = record_name("check", 3);
        let report = state::read(dir, &name).unwrap();
        let _ = std::fs::remove_file(dir.join(&name));
        for name in &planted {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        (sent.0, Some((gone, twice, served, own, (adopted, report))))
    });
    assert_eq!(sent, 0, "premise: the fill sent the pattern: {second:?}");
    let (gone, twice, (cut, report, finished), own, adopted) =
        scans.expect("an invalidated key and a key filled twice below the pattern's last key");
    let removal = |(exit, result): &Checked| {
        (*exit, result["ok"].as_bool(), &result["reason_code"])
            == (0, Some(false), &json!("check:2"))
    };
    assert!(
        removal(&finished),
        "a scan that finishes fails the cycle with check:2 at the hit of key {gone} with the bytes of the \
         version that its last ledger row invalidated: {finished:?}"
    );
    assert!(
        removal(&cut),
        "the same hit ahead of a bare error is a served removal and fails the cycle with check:2 as well: \
         {cut:?}"
    );
    assert_eq!(
        (&report["scan"], &report["other"], &report["invalidated"]),
        (&json!("unfinished"), &json!([]), &json!([gone])),
        "the report of the scan that did not finish names the hit at the invalidated version: {report}"
    );
    assert_eq!(
        own,
        (1, Value::Null),
        "the owner's own hit of key {twice}, at the version that the ledger filled behind the key's \
         invalidation, ahead of the same bare error fails neither rule"
    );
    let (adopted, report) = adopted;
    assert!(
        removal(&adopted) && adopted.1["open"] == json!("refused"),
        "behind a refused open of the last start whose record names no session, the tap keeps the version \
         of the hit that the standing check read through the owner that still listens, so the same served \
         removal ahead of the bare error fails the cycle with check:2: {adopted:?}"
    );
    let report = report.expect("the check report of start 3");
    let report: Value = serde_json::from_str(report.trim_end()).unwrap();
    assert_eq!(
        (&report["scan"], &report["other"], &report["invalidated"]),
        (&json!("unfinished"), &json!([]), &json!([gone])),
        "the report of start 3 names the hit at the invalidated version: {report}"
    );
}

/// The rows of a scan that finishes behind a refused open, beside the two cases above, whose scans there end at
/// a read. Start 3's open is refused and names no session, so the standing check reads through the owner of
/// start 2, which still listens, and its verdict names the open ahead of its rules on a hit's bytes. Starts 1
/// and 2 were armed with `late`, and each holds its owner's record with the settle record over it, so no rule
/// on the records cuts and the verdict that the scan leaves is read.
#[test]
fn behind_a_refused_open_a_scan_that_finishes_fails_the_cycle_on_a_hit_with_other_bytes_or_at_an_invalidated_version()
 {
    use super::super::cell::pattern::Fate;
    use super::crash_tests::{Changing, Stale, later as opened_behind, refuse, second_session};
    let given = late(SCALED_TIMEOUT_US);
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(SCALED_LATENCY);
    let started = |ordinal, boot| Started {
        ordinal,
        given: &given,
        boot,
        counts: Some(Rc::clone(&counts)),
    };
    // The records of a start as a settled cycle holds them: the delay's record, whose end has passed, the
    // owner's record that answers the settle's ask, and the settle record over it.
    let settle = || {
        let start_us = wall_us();
        delayed(dir, &Delayed::name(base), (start_us, wall_us()), 30);
        waited(|waiting, out| settling(base, own_euid(), Form::Settled, waiting, out))
    };
    // Start 1 writes the pattern under its own session, is settled and is killed.
    let first = started(1, None);
    let (first, (sent, settled)) = tenure(&cycle, (&mut rig, &mut kept), first, &delay, |kill| {
        let sent = fill(exercise, &given);
        let settled = settle();
        kill.store(true, Ordering::Release);
        (sent.0, settled)
    });
    assert_eq!(
        (first.open, sent, settled.0),
        (Opened::Cold, 0, 0),
        "premise: start 1 opened cold, its fill sent the pattern and its settle took the owner's record: \
         {first:?} {}",
        settled.1
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let second = started(2, Some(NEXT_BOOT));
    let (second, (settled, keys, rows)) =
        tenure(&cycle, (&mut rig, &mut kept), second, &delay, |_| {
            let held = Book::open(dir, &exercise.header()).unwrap();
            let (key, _) = filled(&held.expect("the fill's ledger").0)[0];
            // A key that the pattern fills twice, with the version that its second fill superseded, and a key
            // whose one fill the pattern invalidates, with that version.
            let fated = |fate: Fate| (0..exercise.keys).find(|&key| acts.fate(key) == fate);
            let twice = fated(Fate::Twice).expect("a key that the pattern fills twice");
            let gone = fated(Fate::Invalidated).expect("a key that the pattern invalidates");
            let (first, covered) = (acts.issued(twice) - 1, acts.issued(gone));
            // A check with its report: its exit, its `RESULT`, and the keys that the report names as hit with
            // other bytes and as hit at an invalidated version.
            let left = |checked: Checked, ordinal: u64| {
                let report = check_report(dir, ordinal);
                (
                    checked,
                    report["other"].clone(),
                    report["invalidated"].clone(),
                )
            };
            // Behind the accepted open of start 2: the hit of `key` with other bytes.
            let accepted = left(check_changed(exercise, (None, Some(key))), 2);
            let settled = settle();
            let planted = opened_behind(exercise, (3, second_session(dir)), false);
            refuse(dir, 3);
            // One scan that finishes behind the refused open: other bytes in each hit of `other`, and the hit
            // of `hit`'s key with the stated bytes.
            let behind_refused = |other: Option<u64>, hit: Option<(u64, Vec<u8>)>| {
                let checked = check_through(exercise, |exercise, acts, opening| {
                    let call = Stale {
                        call: commands::remote(exercise, acts, opening)?,
                        hit,
                    };
                    Ok(Changing {
                        call,
                        miss: None,
                        other,
                        sent: None,
                    })
                });
                left(checked, 3)
            };
            let rows = [
                behind_refused(Some(key), None),
                behind_refused(None, Some((twice, acts.content(twice, first)))),
                behind_refused(None, Some((gone, acts.content(gone, covered)))),
                behind_refused(None, None),
                accepted,
            ];
            for name in planted.iter().chain([&record_name("check", 3)]) {
                std::fs::remove_file(dir.join(name)).unwrap();
            }
            (settled, (key, twice, gone), rows)
        });
    assert_eq!(
        (second.open, settled.0),
        (Opened::Warm, 0),
        "premise: start 2 opened warm and its settle took the owner's record: {second:?} {}",
        settled.1
    );
    let (key, twice, gone) = keys;
    let [changed, superseded, removed, exact, accepted] = rows;
    // A row as the ruling states it: exit 0 behind a `RESULT` that fails with the rule's code under the open's
    // word, and the keys that the report names.
    let failing = |open: &str, rule: &str, other: Value, invalidated: Value| {
        let result = json!({"ok": false, "open": open, "reason_code": rule});
        ((0, result), other, invalidated)
    };
    let stated = |((exit, result), other, invalidated): (Checked, Value, Value)| {
        let members = ["ok", "open", "reason_code"].map(|member| result[member].clone());
        let [ok, open, reason_code] = members;
        let result = json!({"ok": ok, "open": open, "reason_code": reason_code});
        ((exit, result), other, invalidated)
    };
    assert_eq!(
        stated(changed),
        failing("refused", "check:1", json!([key]), json!([])),
        "a hit with other bytes in a scan that finishes behind a refused open fails the cycle with check:1, \
         and the report names the key"
    );
    // The pattern invalidates the first version of key `twice` ahead of its second fill, so that hit stands at
    // an invalidated version as well, and the report names the key under both.
    assert_eq!(
        stated(superseded),
        failing("refused", "check:1", json!([twice]), json!([twice])),
        "the intact bytes of the first version of key {twice}, which the ledger's second fill superseded, \
         fail the cycle with check:1"
    );
    assert_eq!(
        stated(removed),
        failing("refused", "check:2", json!([]), json!([gone])),
        "a hit of key {gone} at the version that the ledger's last invalidation of the key covers fails \
         the cycle with check:2 where no hit fails on its bytes"
    );
    assert_eq!(
        stated(exact),
        failing("refused", "check:open", Value::Null, Value::Null),
        "the same scan with the exact bytes of each key's current version reads the refused open, and its \
         report names no key"
    );
    assert_eq!(
        stated(accepted),
        failing("warm", "check:1", Value::Null, Value::Null),
        "behind the accepted open of start 2 the standing check's own rule fails the hit with other bytes, \
         and the report is that check's: it names no key"
    );
}

/// The rows of a scan that finishes behind a refused open where the lookup of the start behind it is refused.
/// Start 1 was armed with `late`, filled the pattern, ran a `reuse` that met a hit with other bytes and was
/// killed. Start 2 opened warm and its owner still listens; its armed record is a file that does not parse.
/// Start 3's open is refused. The judgment cannot read whether start 3 stands behind a start that was armed
/// with `late`, so it holds the hits of the scan to no rule and says so, and the same record refuses the
/// history of the cycle. A failure that the cycle read stands ahead of that refusal as behind an accepted
/// open: a hit with other bytes that a reuse record carries, and a standing failure of rule 2. Where the scan
/// does not finish, the same refusal ends the command with no report, and the words that name it name the key
/// of a hit with other bytes that the scan read too. The child writes
/// the cell's lines to its own descriptors, so its standard error holds what was told.
#[test]
fn behind_a_refused_open_a_refused_lookup_of_the_start_behind_it_hides_no_failure_that_the_cycle_read()
 {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::late_completion_tests::behind_a_refused_open_a_refused_lookup_of_the_start_behind_it_hides_no_failure_that_the_cycle_read",
        Duration::from_secs(120),
        || {
            let refusal = "cell-armed.2 is no record";
            let unruled = format!(
                "cell: the hits that the standing check read behind the refused open of start 3 are held to \
                 no rule on a hit's bytes: {refusal}"
            );
            let (carried, covered, tapped, (key, cut)) = behind_a_refused_lookup();
            // Row 1: the reuse record of start 1 carries a hit with other bytes.
            let ((exit, result), report, told) = carried;
            let read = ["ok", "open", "reason_code"].map(|member| result[member].clone());
            assert_eq!(
                (exit, read),
                (0, [json!(false), json!("refused"), json!("check:1")]),
                "the carried hit fails the cycle with check:1 ahead of the refusal: {result}"
            );
            assert_eq!(
                (&report["result"], &report["refused"], report.get("other")),
                (&result, &json!(refusal), None),
                "the report holds the failure with the refusal beside it and names no key of the scan"
            );
            assert_eq!(
                told,
                std::slice::from_ref(&unruled),
                "the lookup's refusal is told once"
            );
            // Row 2: no carried hit, and a standing failure of rule 2 as the standing check printed it.
            let (report, verdict) = covered.unwrap().expect("a judgment");
            let verdict =
                verdict.map(|(result, _)| (result["ok"].clone(), result["reason_code"].clone()));
            assert_eq!(
                (verdict, &report["refused"]),
                (Ok((json!(false), json!("check:2"))), &json!(refusal)),
                "a standing check:2 stands ahead of the refusal"
            );
            // Row 3: no carried hit, no standing failure of rule 1 or 2, and a hit with other bytes that the
            // scan read. No rule keeps the standing verdict ahead of the refused history, and the hit is held
            // to none, so the cycle is no result and its report names no key.
            let ((exit, result), report, told) = tapped;
            assert_eq!((exit, result), (1, Value::Null), "no RESULT");
            assert_eq!(
                (&report["result"], &report["no_result"], report.get("other")),
                (&Value::Null, &json!(refusal), None),
                "the report states the refusal and names no key under `other`: {report}"
            );
            assert_eq!(told, [unruled], "the lookup's refusal is told once");
            // Row 4: the scan reads the same hit and ends at a read with no answer. The command publishes no
            // report, and its words name the key beside the refusal, so the hit is not lost to the cycle.
            let ((exit, result), report, told) = cut;
            assert_eq!(
                (exit, &result, &report),
                (1, &Value::Null, &Value::Null),
                "no RESULT and no report"
            );
            assert_eq!(
                told,
                [
                    format!("cell: {refusal}"),
                    format!("cell: the scan read keys {{{key}}} with other bytes"),
                ],
                "the words name the refusal and the key that the scan read with other bytes"
            );
        },
    );
}

/// A check behind the refused open of the rows above: its exit and `RESULT`, the report it left, null where it
/// left none, and each line it told of hits that it held to no rule.
type Unruled = (Checked, Value, Vec<String>);

/// What `judged` returns: the report beside its verdict, none for a cycle that it passes through, or the
/// refusal of the judgment.
type Judged = Result<Option<(Value, Verdict)>, String>;

/// The rows of the case above, each behind the refused open of start 3 with start 2's armed record
/// unreadable: a check behind the reuse record of start 1 that names a hit with other bytes; with that record
/// out of the directory, the judgment of a standing failure of rule 2, handed to `judged` as the standing
/// check prints one; a check whose scan reads a hit with other bytes; and, with the key of that hit, a check
/// whose scan reads it and ends ahead of its last read, with the lines it told of the refusal and of the hit.
fn behind_a_refused_lookup() -> (Unruled, Judged, Unruled, (u64, Unruled)) {
    use super::crash_tests::{Changing, later as opened_behind, refuse, second_session};
    let given = late(SCALED_TIMEOUT_US);
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let (dir, base) = (cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let counts = Rc::new(Counts::against(SCALED_TIMEOUT_US));
    let mut kept = keeping(&counts);
    let delay = Delay::of(SCALED_LATENCY);
    let started = |ordinal, boot| Started {
        ordinal,
        given: &given,
        boot,
        counts: Some(Rc::clone(&counts)),
    };
    let changing = |other: Option<u64>| {
        move |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            let (miss, sent) = (None, None);
            Ok(Changing {
                call,
                miss,
                other,
                sent,
            })
        }
    };
    // Start 1 writes the pattern, and its `reuse` ends at the hit of the first filled key with other bytes.
    let first = started(1, None);
    let (first, (sent, reused, key)) =
        tenure(&cycle, (&mut rig, &mut kept), first, &delay, |kill| {
            let sent = fill(exercise, &given);
            let held = Book::open(dir, &exercise.header()).unwrap();
            let (key, _) = filled(&held.expect("the fill's ledger").0)[0];
            let reused = reusing(exercise, own_euid(), changing(Some(key)), &mut clock_us);
            kill.store(true, Ordering::Release);
            (sent.0, reused, key)
        });
    assert_eq!(
        (first.open, sent, reused),
        (Opened::Cold, 0, 0),
        "premise: start 1 opened cold, its fill sent the pattern and its reuse ended at the hit: {first:?}"
    );
    let carried: Reused = recorded(dir, "reuse", 1, base).unwrap().unwrap();
    assert_eq!(carried.other, vec![key], "premise: the carried hit");
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let second = started(2, Some(NEXT_BOOT));
    let (second, rows) = tenure(&cycle, (&mut rig, &mut kept), second, &delay, |_| {
        let planted = opened_behind(exercise, (3, second_session(dir)), false);
        refuse(dir, 3);
        let armed = record_name("armed", 2);
        let stood = state::read(dir, &armed).unwrap().expect("the armed record");
        state::publish(dir, &armed, b"no record\n").unwrap();
        let checked = |other: Option<u64>| -> Unruled {
            let (checked, told) = heard(|| check_through(exercise, changing(other)));
            let report = state::read(dir, &record_name("check", 3)).unwrap();
            let report = report.map_or(Value::Null, |report| {
                serde_json::from_str(report.trim_end()).unwrap()
            });
            let unruled = told.lines().filter(|line| line.contains("held to no rule"));
            let unruled = unruled.map(str::to_owned).collect();
            (checked.expect("the check returned"), report, unruled)
        };
        let carried = checked(None);
        // The same history with no carried hit: the reuse record of start 1 is out of the directory, and
        // with it the reservation of its pass, which beside no record reads as a pass that was cut.
        let (reuse, attempt) = (record_name("reuse", 1), record_name("reuse-attempt", 1));
        let named = state::read(dir, &reuse).unwrap().expect("the reuse record");
        let reserved = state::read(dir, &attempt).unwrap();
        let reserved = reserved.expect("the reservation of the reuse of start 1");
        std::fs::remove_file(dir.join(&reuse)).unwrap();
        std::fs::remove_file(dir.join(&attempt)).unwrap();
        let result = json!({"ok": false, "open": "refused", "reason_code": "check:2"});
        let handed = Handed {
            name: record_name("check", 3),
            text: commands::check_report(exercise, 3, &result, 0),
        };
        let printed = format!("RESULT {result}\nCLOCK {}\n", json!({"source": "none"}));
        let (ledger, held) = Book::open(dir, &exercise.header()).unwrap().unwrap();
        let covered = judged(
            exercise,
            (3, &launched(dir, 3).unwrap()),
            &Reads::default(),
            (&handed, &printed),
            (&ledger, ledger.lines.len()),
        )
        .map_err(|unjudged| unjudged.why);
        drop(held);
        let tapped = checked(Some(key));
        // The same hit in a scan that ends at a bare error in answer to the read of the last filled key.
        std::fs::remove_file(dir.join(record_name("check", 3))).unwrap();
        let unread = filled(&ledger).last().map(|(key, _)| *key);
        let session = second_session(dir);
        let (ended, told) = heard(|| {
            check_through(exercise, |exercise, acts, opening| {
                let call = changing(Some(key))(exercise, acts, opening)?;
                let (unfilled, failing, foreign) = (Vec::new(), None, None);
                Ok(Erring {
                    call,
                    session,
                    unread,
                    unfilled,
                    failing,
                    foreign,
                })
            })
        });
        let report = state::read(dir, &record_name("check", 3)).unwrap();
        let report = report.map_or(Value::Null, |report| {
            serde_json::from_str(report.trim_end()).unwrap()
        });
        let spoken = |line: &&str| line.contains("cell-armed.2") || line.contains("other bytes");
        let told = told.lines().filter(spoken).map(str::to_owned).collect();
        let cut = (ended.expect("the check returned"), report, told);
        state::publish(dir, &reuse, named.as_bytes()).unwrap();
        state::publish(dir, &attempt, reserved.as_bytes()).unwrap();
        state::publish(dir, &armed, stood.as_bytes()).unwrap();
        for name in &planted {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        (carried, covered, tapped, (key, cut))
    });
    assert_eq!(second.open, Opened::Warm, "premise: {second:?}");
    rows
}

/// A check whose standing check refuses the state directory, which the case gives another mode than 0700 for
/// the check's length, behind a last reuse record that names `key` as a hit with other bytes and with no check
/// report in the directory. It returns the exit, the lines, and whether a report stands behind the check.
fn refused_scan(exercise: &Exercise, key: u64) -> (i32, String, bool) {
    use std::os::unix::fs::PermissionsExt;
    let dir = exercise.base.state.as_path();
    let (name, report) = (record_name("reuse", 2), record_name("check", 2));
    let last = state::read(dir, &name).unwrap().expect("the last round");
    let ended: Reused = serde_json::from_str(last.trim_end()).unwrap();
    let ended = cut_at(ended, key);
    state::publish(dir, &name, line(&ended).as_bytes()).unwrap();
    std::fs::remove_file(dir.join(&report)).unwrap();
    let mode = |mode| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o750);
    let (exit, out) = check(exercise);
    mode(0o700);
    let written = dir.join(&report).exists();
    state::publish(dir, &name, last.as_bytes()).unwrap();
    (exit, out, written)
}

/// A `reuse` behind start 2 whose connection moves the state directory away and puts an empty one in its
/// place. `reuse` makes that connection behind its read of the armed record and ahead of its tally. It returns
/// the exit, whether a tally stands in the directory that took the path's place, and whether one stands in the
/// cycle's own directory, which the case puts back.
fn swapped_reuse(exercise: &Exercise) -> (i32, bool, bool) {
    let dir = exercise.base.state.as_path();
    let (moved, name) = (dir.with_extension("moved"), record_name("reuse", 2));
    std::fs::remove_file(dir.join(&name)).unwrap();
    unreserved(dir, 2);
    let swapping = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        assert_eq!(displaced(dir), moved);
        commands::remote(exercise, acts, opening)
    };
    let exit = reusing(exercise, own_euid(), swapping, &mut clock_us);
    let stray = dir.join(&name).exists();
    std::fs::remove_dir(dir).expect("reuse left no entry in the directory that took the path");
    std::fs::rename(&moved, dir).unwrap();
    (exit, stray, dir.join(&name).exists())
}

/// A shape that is no report of the standing check, the refusal of `judged` at it, and the text that stands
/// behind that refusal and behind `voided`.
type Refused = (&'static str, Option<String>, Option<String>);

/// Whether `judged` judged over a standing report that states another result than the standing check printed,
/// and the result that the report it returns then states.
type Rejudged = (Result<bool, String>, Value);

/// The verdict beside a report that `judged` returns: the `RESULT` object with the `CLOCK` text, or the reason
/// the cycle is no result.
type Verdict = Result<(Value, String), String>;

/// A standing report of each shape that is no report of the judged start; whether `judged` reads the standing
/// check's own report once it is back; and whether it judges over that report with another result than the
/// standing check printed, with the result that the report it returns then states.
fn refused_reports(exercise: &Exercise) -> (Vec<Refused>, Result<bool, String>, Rejudged) {
    let (dir, name) = (exercise.base.state.as_path(), record_name("check", 2));
    assert_eq!(check(exercise).0, 0, "a judged cycle leaves its report");
    let standing = state::read(dir, &name).unwrap().expect("the report");
    let report: Value = serde_json::from_str(standing.trim_end()).unwrap();
    let clock = json!({"source": "none"});
    let printed = format!("RESULT {}\nCLOCK {clock}\n", report["result"]);
    let none = Reads::default();
    let ledger = Book::open(dir, &exercise.header()).unwrap();
    let (ledger, _) = ledger.expect("the cycle's ledger");
    let handed = |text: &str| Handed {
        name: name.clone(),
        text: text.to_owned(),
    };
    let shapes = ["[]", "7", "null", "{\"result\":null,\"missed_fills\":0}"];
    let refused = shapes.map(|shape| {
        let text = format!("{shape}\n");
        state::publish(dir, &name, text.as_bytes()).unwrap();
        let stood = handed(&text);
        let refused = judged(
            exercise,
            (2, &launched(dir, 2).unwrap()),
            &none,
            (&stood, &printed),
            (&ledger, ledger.lines.len()),
        )
        .map_err(|unjudged| unjudged.why)
        .err();
        if let Ok(report) = voided(exercise, 2, &stood, "the case voids the report") {
            state::publish(dir, &name, format!("{report}\n").as_bytes()).unwrap();
        }
        (shape, refused, state::read(dir, &name).unwrap())
    });
    state::publish(dir, &name, standing.as_bytes()).unwrap();
    let judges =
        |judged: Option<(Value, Verdict)>| judged.is_some_and(|(_, verdict)| verdict.is_ok());
    let stood = handed(&standing);
    let reread = judged(
        exercise,
        (2, &launched(dir, 2).unwrap()),
        &none,
        (&stood, &printed),
        (&ledger, ledger.lines.len()),
    )
    .map_err(|unjudged| unjudged.why)
    .map(judges);
    let mut altered = report.clone();
    altered["result"]["reason_code"] = "another".into();
    let text = format!("{altered}\n");
    state::publish(dir, &name, text.as_bytes()).unwrap();
    let stood = handed(&text);
    let another = judged(
        exercise,
        (2, &launched(dir, 2).unwrap()),
        &none,
        (&stood, &printed),
        (&ledger, ledger.lines.len()),
    )
    .map_err(|unjudged| unjudged.why);
    // The judgment publishes nothing: the entry under the report's name holds the text that the case put
    // there, and the report that the judgment returns states the result that the standing check printed.
    assert_eq!(
        state::read(dir, &name).unwrap().as_deref(),
        Some(text.as_str()),
        "the judgment writes no report"
    );
    let rewritten = match &another {
        Ok(Some((returned, _))) => returned["result"].clone(),
        _ => Value::Null,
    };
    assert_eq!(rewritten, report["result"], "the printed result");
    let another = another.map(judges);
    state::publish(dir, &name, standing.as_bytes()).unwrap();
    (refused.to_vec(), reread, (another, rewritten))
}

/// The session of a second start in the scripted cases: the next session above [`SESSION`] that a tenure
/// activates, since an activated epoch is even.
const NEXT_SESSION: u64 = SESSION + 2;

/// The keys that one pass of `reuse` reads over the pattern of five keys, each with its last filled version, in
/// the order of their last rows: the keys 0 and 2, which the pattern fills once, and the keys 1, 3 and 4, which
/// it fills a second time behind their invalidation.
const ROUND: [(u64, u64); 5] = [(0, 1), (2, 1), (1, 2), (3, 2), (4, 2)];

/// A cycle of five keys with no owner, as a fill that ended whole leaves it: start 1, which was given `given`,
/// opened under [`SESSION`], and the pattern record stands beside a ledger of the pattern's acts under that
/// session. A scripted connection and a scripted owner's record stand in for the owner from there.
fn filled_by_no_owner(given: &Given) -> Cycle {
    let cycle = Cycle::of(5);
    cycle.started(1, given);
    opened(&cycle, 1, SESSION);
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (pattern, _) = commands::patterned(exercise, WORKLOAD).unwrap();
    state::publish(dir, commands::PATTERN, pattern.as_bytes()).unwrap();
    let mut book = Book::create(dir, &exercise.header()).unwrap();
    for act in cycle.acts.steps() {
        book.append(act.op, act.key, act.version, SESSION).unwrap();
    }
    drop(book);
    assert_eq!(
        filled(&cycle.ledger()),
        ROUND,
        "premise: the keys of a pass"
    );
    cycle
}

/// The record that the owner of start `ordinal`, which opened under `session`, states in answer to ask `ask`
/// with the triple `held` outstanding: its payload writes, its metadata commands and its table's commands.
fn held_record((ordinal, session): (u64, u64), ask: u64, held: (u64, u64, u64)) -> Record {
    let stated = asked_record(Some(ask), 0, Some(counted_late(0, 0, false)));
    let mut record = serde_json::to_value(stated).unwrap();
    (record["ordinal"], record["session"]) = (ordinal.into(), session.into());
    let (payload_writes, metadata_commands, table_commands) = held;
    record["outstanding"] = json!({
        "payload_writes": payload_writes, "metadata_commands": metadata_commands,
        "table_commands": table_commands,
    });
    serde_json::from_value(record).unwrap()
}

/// The reuse record of a pass behind start `ordinal`, which stands behind the interrupted start `earlier`, as
/// a case states one by hand: the keys it read, in order, the count of its exact hits, the count of the
/// refills that the owner acknowledged, `None` behind a start that was not armed with `late`, and the keys
/// whose refill the owner left with no acknowledgment.
fn round_record(
    (ordinal, earlier): (u64, Option<u64>),
    keys: &[u64],
    (exact, acked): (u64, Option<u64>),
    unacked: &[u64],
) -> Reused {
    let mut record = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": ordinal, "earlier": earlier,
        "read": keys.len(), "keys": keys, "exact": exact, "other": [], "missed": [], "ranges": 0,
        "covered": 0, "unacked": unacked, "pass": [11, 11 + acked.unwrap_or(exact)],
    });
    if let Some(acked) = acked {
        record["acked"] = acked.into();
    }
    serde_json::from_value(record).unwrap()
}

/// The judge over the records of a cycle in the form `killed` whose first tenure's `reuse` took the
/// owner's record inside its pass, as rows of `ruled`. The pattern is four fills, of the keys 0 to 3, which
/// the owner's record counts as acknowledged and owed at its ask. The pass took that record at its first
/// refill, had three refills acknowledged behind it and was cut at the fourth, so the ledger holds three rows
/// of the first session above the record's count of acknowledged acts. The judged start's pass then refilled
/// each of the four keys under its own session.
#[test]
fn the_judge_reads_a_writer_s_cycle_by_the_record_that_its_settle_record_names_and_by_the_writes_that_record_holds()
 {
    use super::super::cell::ledger::{Ledger, Line};
    let mut cut = round_record((1, None), &[0, 1, 2, 3], (4, Some(3)), &[]);
    // The first pass began behind the pattern's four rows and had three refills acknowledged.
    cut.pass = [4, 7];
    let lined = |rows: &[(u64, u64)]| {
        let lines = (0..).zip(rows).map(|(seq, &(key, session))| Line {
            seq,
            op: Op::Fill,
            key,
            version: 1,
            session,
        });
        Ledger {
            lines: lines.collect(),
            ..no_rows()
        }
    };
    let acknowledged = cut.keys[..3].iter().map(|key| (*key, SESSION));
    let first: Vec<(u64, u64)> = (0..4)
        .map(|key| (key, SESSION))
        .chain(acknowledged)
        .collect();
    // The recovery's pass reads the keys in the order of their last rows. The first pass's three refills
    // stand behind the row of key 3, whose refill the kill cut, so that key is read first.
    let order: Vec<u64> = (filled(&lined(&first)).into_iter())
        .map(|(key, _)| key)
        .collect();
    assert_eq!(
        order,
        [3, 0, 1, 2],
        "premise: the order of the recovery's pass behind the first pass's three refills"
    );
    let mut judged = round_record((2, Some(1)), &order, (4, Some(4)), &[]);
    // The recovery's pass began behind those seven rows and had each of its four refills acknowledged.
    judged.pass = [7, 11];
    let recovered = judged.keys.iter().map(|key| (*key, NEXT_SESSION));
    let rows: Vec<(u64, u64)> = first.iter().copied().chain(recovered).collect();
    let ledger = lined(&rows);
    assert_eq!(
        ledger.lines.len(),
        11,
        "premise: four acts and seven refills"
    );
    let opens = [(1, SESSION), (2, NEXT_SESSION)];
    let stream = Stream {
        acts: 4,
        refilled: 4,
        written: 4,
    };
    // The owner's record that the pass took, which answers ask 2 with a payload write outstanding; the same
    // answer with a command of the table alone; and the answer to a third ask, behind the taken one.
    let taken = held_record((1, SESSION), 2, (1, 0, 1));
    let idle = held_record((1, SESSION), 2, (0, 0, 1));
    let later = held_record((1, SESSION), 3, (1, 0, 1));
    // The settle record of the form `killed` over ask 2 and the digest of the record that answered it.
    let over = |record: &Record| interrupted(Some(record.clone()), Some((Form::Killed, 2))).settled;
    let rule = |record: &Record, settled: Option<Settled>| {
        let cycle = Interrupted {
            settled,
            ..interrupted(Some(record.clone()), None)
        };
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let missed = std::collections::BTreeSet::new();
        let (report, verdict) = ruled(
            (std::slice::from_ref(&cycle), &opens),
            Some(&judged),
            (&ledger, stream, None),
            (&missed, &std::collections::BTreeMap::new()),
            (result, report),
        );
        let verdict = verdict.map(|result| result["ok"].clone());
        let members = ["settle", "held_payload_writes", "held_metadata_commands"];
        (verdict, members.map(|member| report[member].clone()))
    };
    assert_eq!(
        rule(&taken, over(&taken)),
        (Ok(json!(true)), [json!("killed"), json!(1), json!(0)]),
        "the taken record with its settle record: the cycle passes, and the report states the form and the \
         one payload write that the record holds"
    );
    let unstated = "start 1 was armed with late and no settle stated the cycle's form";
    assert_eq!(
        rule(&taken, None).0,
        Err(unstated.to_owned()),
        "the same records with no settle record, as a pass that no kill cut leaves them"
    );
    let unheld = "the record of start 1 counts 0 payload writes and 0 metadata commands outstanding at the \
                  settle's ask, ahead of the kill";
    assert_eq!(
        rule(&idle, over(&idle)).0,
        Err(unheld.to_owned()),
        "a record that names a command of the table alone"
    );
    let replaced = "the record of start 1 answers ask Some(3), and its settle took ask 2";
    assert_eq!(
        rule(&later, over(&taken)).0,
        Err(replaced.to_owned()),
        "a second ask answered behind the taken one replaces the record that the settle record names"
    );
}

/// The row of a pass that ended at a hit with other bytes, through `judged` over the records of such a
/// cycle. The first tenure's pass took the owner's record at its first refill, had two refills acknowledged
/// and ended at the hit of its third key, key 1, with other bytes: it left its reuse record with the key under
/// `other` and no settle record, since no kill cut it. The second start opened and its pass refilled each of
/// the five keys. The standing check of that start passes. The hit fails the cycle with `check:1`, ahead of
/// the rule on a start that no settle record states.
#[test]
fn a_hit_with_other_bytes_in_the_first_start_s_reuse_record_fails_a_cycle_that_no_settle_record_states()
 {
    let given = late(TIMEOUT_US);
    let cycle = filled_by_no_owner(&given);
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let publish = |kind: &str, ordinal: u64, text: String| {
        state::publish(dir, &record_name(kind, ordinal), text.as_bytes()).unwrap();
    };
    // The eleven acts of the pattern are acknowledged and owed at the first refill's ask.
    let mut taken = held_record((1, SESSION), 1, (1, 0, 1));
    (taken.acked, taken.owed) = (11, 11);
    publish("instant", 1, line(&taken));
    let mut first = round_record((1, None), &[0, 2, 1], (2, Some(2)), &[]);
    first.other = vec![1];
    publish("reuse", 1, line(&first));
    // A row behind each acknowledged refill of the first pass, of the first session.
    let (_, mut book) = Book::open(dir, &exercise.header()).unwrap().unwrap();
    for (key, version) in [(0, 1), (2, 1)] {
        book.append(Op::Fill, key, version, SESSION).unwrap();
    }
    drop(book);
    cycle.started(2, &given);
    opened(&cycle, 2, NEXT_SESSION);
    // The second start's pass reads the keys in the order of their last rows. The first pass's two refills
    // stand behind the rows of the three keys that it refilled none of, so those three are read first.
    let order = filled(&cycle.ledger());
    assert_eq!(
        order,
        [(1, 2), (3, 2), (4, 2), (0, 1), (2, 1)],
        "premise: the order of the second start's pass behind the first pass's two refills"
    );
    let keys: Vec<u64> = order.iter().map(|(key, _)| *key).collect();
    let second = round_record((2, Some(1)), &keys, (5, Some(5)), &[]);
    publish("reuse", 2, line(&second));
    // A row behind each of the second pass's five acknowledged refills, of the second session.
    let (_, mut book) = Book::open(dir, &exercise.header()).unwrap().unwrap();
    for (key, version) in order {
        book.append(Op::Fill, key, version, NEXT_SESSION).unwrap();
    }
    drop(book);
    let result = json!({"ok": true, "reason_code": "opened warm"});
    let handed = Handed {
        name: record_name("check", 2),
        text: commands::check_report(exercise, 2, &result, 0),
    };
    let printed = format!("RESULT {result}\nCLOCK {}\n", json!({"source": "none"}));
    let (ledger, _held) = Book::open(dir, &exercise.header()).unwrap().unwrap();
    let none = Reads::default();
    let ruling = judged(
        exercise,
        (2, &launched(dir, 2).unwrap()),
        &none,
        (&handed, &printed),
        (&ledger, ledger.lines.len()),
    )
    .map_err(|unjudged| unjudged.why);
    let (report, verdict) = ruling
        .unwrap()
        .expect("a judgment behind an interrupted start");
    let failed = verdict.map(|(result, _)| (result["ok"].clone(), result["reason_code"].clone()));
    assert_eq!(
        (failed, &report["no_result"], report.get("settle")),
        (Ok((json!(false), json!("check:1"))), &Value::Null, None),
        "the hit that the first start's reuse record names fails the cycle, and no rule on the settle \
         record withholds the result: {report}"
    );
}

/// The triples that the records of a scripted owner name outstanding, ask by ask: each the payload writes, the
/// metadata commands and the table's commands.
type Triples<'t> = &'t [(u64, u64, u64)];

/// What a case changes of each record of a scripted owner ahead of its publication.
type Changed<'c> = &'c dyn Fn(&mut Record);

/// A stand-in for the owner of one start beside a scripted pass. At each turn it answers the ask that stands
/// unanswered with [`held_record`] of the next triple of its script, and of the last triple again once the
/// others are spent; with no triple it answers nothing.
struct Holding<'h> {
    dir: &'h Path,
    start: (u64, u64),
    script: RefCell<VecDeque<(u64, u64, u64)>>,
    answered: Cell<u64>,
    changed: Changed<'h>,
}

impl<'h> Holding<'h> {
    fn of(dir: &'h Path, start: (u64, u64), script: Triples<'_>) -> Self {
        Self {
            dir,
            start,
            script: RefCell::new(script.iter().copied().collect()),
            answered: Cell::new(0),
            changed: &|_| {},
        }
    }

    fn turn(&self) {
        let (ordinal, _) = self.start;
        let Some(text) = state::read(self.dir, &record_name("ask", ordinal)).unwrap() else {
            return;
        };
        let ask: Value = serde_json::from_str(text.trim_end()).unwrap();
        let number = ask["ask"].as_u64().unwrap();
        let mut script = self.script.borrow_mut();
        let held = match script.len() {
            _ if number <= self.answered.get() => return,
            0 => return,
            1 => script[0],
            _ => script.pop_front().expect("a scripted triple"),
        };
        let mut record = held_record(self.start, number, held);
        (self.changed)(&mut record);
        let name = record_name("instant", ordinal);
        state::publish(self.dir, &name, line(&record).as_bytes()).unwrap();
        self.answered.set(number);
    }
}

/// The stream that a scripted command writes its lines to, which the case's connection reads beside it.
struct Lines<'l>(&'l RefCell<Vec<u8>>);

impl std::io::Write for Lines<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What a scripted round answers one call with, in the place of its own answer.
#[derive(Clone)]
enum Answer {
    /// The call ends with this report of the channel.
    Ends(&'static str),
    /// The owner's answer, under the open record's session.
    Says(Replied),
    /// The round's own answer, under another session than the open record's.
    Strays,
}

/// One call that a scripted round took: its act and key, and whether the line `INSTANT` and a settle record of
/// the start stood by then.
type Took = (Op, u64, bool, bool);

/// A connection of one round to no owner. It answers each read with the hit of the pattern's bytes at the
/// key's last filled version and each refill with an acknowledgment, under the start's session, and lets
/// `owner` take its turn inside each refill, as an owner answers an ask while a refill's write is outstanding.
/// `twists` name the calls that it answers otherwise. Once it has taken as many calls as `ended` counts, its
/// channel has ended: each later call ends with the report beside that count, and the round takes none of it.
struct Round<'r> {
    acts: &'r Acts,
    owner: &'r Holding<'r>,
    twists: &'r [((Op, u64), Answer)],
    ended: Option<(usize, &'static str)>,
    lines: &'r RefCell<Vec<u8>>,
    took: &'r RefCell<Vec<Took>>,
}

impl Call for Round<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let (ordinal, session) = self.owner.start;
        if let Some((behind, report)) = self.ended
            && self.took.borrow().len() >= behind
        {
            return Err(report.to_owned());
        }
        let instant = String::from_utf8_lossy(&self.lines.borrow()).contains("\nINSTANT ");
        let settled = (self.owner.dir)
            .join(record_name("settle", ordinal))
            .exists();
        let call = (request.op, request.key);
        self.took
            .borrow_mut()
            .push((call.0, call.1, instant, settled));
        if request.op == Op::Fill {
            self.owner.turn();
        }
        let own = || match request.op {
            Op::Get => {
                let filled = ROUND.iter().find(|(key, _)| *key == request.key);
                let (key, version) = *filled.expect("a read of a filled key");
                Replied::Hit {
                    version,
                    bytes: self.acts.content(key, version),
                    at_us: None,
                    judged_error: false,
                }
            }
            Op::Fill => Replied::Acked,
            Op::Invalidate => unreachable!("a round sends no invalidation"),
        };
        let twist = self.twists.iter().find(|(twisted, _)| *twisted == call);
        let (session, replied) = match twist.map(|(_, answer)| answer.clone()) {
            Some(Answer::Ends(report)) => return Err(report.to_owned()),
            Some(Answer::Says(replied)) => (session, replied),
            Some(Answer::Strays) => (session + 1, own()),
            None => (session, own()),
        };
        Ok(Reply { session, replied })
    }
}

/// What a scripted `reuse` left: its exit, its lines, the calls that its round took, the number of the ask
/// that stands for the start, 0 with none, and the start's owner's record, settle record and reuse record.
struct Left {
    exit: i32,
    out: String,
    took: Vec<Took>,
    asked: u64,
    record: Option<Record>,
    settled: Option<Settled>,
    tally: Option<Reused>,
}

/// How a scripted round departs from its own answers: the calls it answers otherwise, and the count of calls
/// behind which its channel has ended, with the channel's report from then on.
type Twists<'t> = (&'t [((Op, u64), Answer)], Option<(usize, &'static str)>);

/// `reused_by` runs the `reuse` that was given the word `form` behind the start of `owner`, the last start of
/// `cycle`, over a [`Round`] that departs by `twists`, with its limits read from `clock`.
fn reused_by(
    cycle: &Cycle,
    owner: &Holding<'_>,
    form: Option<Form>,
    twists: Twists<'_>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Left {
    let (dir, base) = (cycle.dir(), cycle.base());
    let (exit, out, took) = passed_by(cycle, owner, form, twists, clock);
    let (ordinal, _) = owner.start;
    let ask = state::read(dir, &record_name("ask", ordinal)).unwrap();
    let asked = ask.map_or(0, |ask| {
        let ask: Value = serde_json::from_str(ask.trim_end()).unwrap();
        ask["ask"].as_u64().expect("an ask's number")
    });
    Left {
        exit,
        out,
        took,
        asked,
        record: Record::read(dir, base, ordinal).unwrap(),
        settled: Settled::read(dir, base, ordinal).unwrap(),
        tally: recorded(dir, "reuse", ordinal, base).unwrap(),
    }
}

/// `passed_by` is the run of [`reused_by`] with none of the records read behind it: the command's exit, its
/// lines and the calls that its round took.
fn passed_by(
    cycle: &Cycle,
    owner: &Holding<'_>,
    form: Option<Form>,
    (twists, ended): Twists<'_>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> (i32, String, Vec<Took>) {
    let exercise = &cycle.exercise;
    let (lines, took) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let connect = |_: &Exercise, _: &Acts, _: &Opening| -> Result<Round<'_>, String> {
        Ok(Round {
            acts: &cycle.acts,
            owner,
            twists,
            ended,
            lines: &lines,
            took: &took,
        })
    };
    let stream = (form, &mut Lines(&lines));
    let exit = reusing_with(exercise, own_euid(), connect, clock, stream);
    let out = String::from_utf8(lines.into_inner()).unwrap();
    (exit, out, took.into_inner())
}

/// Whether the judge's rule on a reuse record's counts and lists admits `record`, the record of a first
/// start's pass. The rule reads nothing of the start that a record names, and `admitted` reaches it for a
/// record behind an interrupted start, so the case holds the same counts and lists to it as the record of a
/// recovery behind start 1, over the filled keys of [`ROUND`].
fn written_admits(record: &Reused) -> Result<(), String> {
    let mut recovery = record.clone();
    recovery.earlier = Some(1);
    let late = Some(counted_late(0, 0, false));
    let behind = interrupted(Some(asked_record(Some(1), 0, late)), None);
    let filled = ROUND.iter().map(|(key, _)| *key).collect();
    admitted(&behind, Some(&recovery), Some(&filled)).map(drop)
}

/// The two lines of a first tenure's `reuse` in the form `killed` over `record`, the record it took: `ASKED`
/// with the record, and `INSTANT late` behind it.
fn two_lines(record: &Record) -> String {
    format!("\nASKED {}\n\nINSTANT late\n", line(record).trim_end())
}

/// The owner of start 1 beside a pass in the form `killed`, with the triples that its records name
/// outstanding, ask by ask.
fn first_owner<'h>(cycle: &'h Cycle, script: Triples<'_>) -> Holding<'h> {
    Holding::of(cycle.dir(), (1, SESSION), script)
}

/// The form `killed` of a first tenure's `reuse`: the take. The pass takes the first record that names
/// a payload write or a metadata command outstanding and prints its two lines behind the refill whose ask that
/// record answers. A round of five keys sends ten calls, a read and a refill for each key.
#[test]
fn a_first_tenure_s_reuse_in_the_form_killed_takes_the_first_record_that_names_a_write_outstanding_and_prints_its_two_lines_behind_that_refill()
 {
    // Each row: the triples of the owner's records, ask by ask, and the refill, counted from 1, behind which
    // the pass takes its record. A record that names a command of the table alone is passed over.
    let rows: [(Triples<'_>, u64); 3] = [
        (&[(1, 0, 1)], 1),
        (&[(0, 1, 0)], 1),
        (&[(0, 0, 1), (1, 0, 0)], 2),
    ];
    for (script, refill) in rows {
        let cycle = filled_by_no_owner(&late(TIMEOUT_US));
        let owner = first_owner(&cycle, script);
        let form = Some(Form::Killed);
        let left = reused_by(&cycle, &owner, form, (&[], None), &mut clock_us);
        let held = *script.last().expect("a triple");
        let taken = held_record((1, SESSION), refill, held);
        assert_eq!(
            left.out,
            two_lines(&taken),
            "{script:?}: ASKED with the record that answers ask {refill} and INSTANT late, once each"
        );
        let stood: Vec<bool> = left.took.iter().map(|(.., instant, _)| *instant).collect();
        let behind: Vec<bool> = (0..10).map(|call| call >= 2 * refill).collect();
        assert_eq!(
            stood, behind,
            "{script:?}: the line INSTANT stands at no call up to refill {refill} and at each call behind \
             it, so it is printed behind that refill's reply and ahead of the next read"
        );
        assert_eq!(
            (left.asked, owner.answered.get(), left.record),
            (refill, refill, Some(taken)),
            "{script:?}: one ask ahead of each refill up to the one that is taken"
        );
    }
}

/// One ask is taken and none stands behind it. The take comes at the second refill of five, so three
/// refills follow it.
#[test]
fn the_pass_asks_no_more_behind_the_ask_it_took_so_the_owner_s_last_record_is_the_taken_one() {
    let cycle = filled_by_no_owner(&late(TIMEOUT_US));
    let owner = first_owner(&cycle, &[(0, 0, 1), (1, 0, 1)]);
    let form = Some(Form::Killed);
    let left = reused_by(&cycle, &owner, form, (&[], None), &mut clock_us);
    let refills = left.took.iter().filter(|(op, ..)| *op == Op::Fill);
    assert_eq!(refills.count(), 5, "premise: the round sent five refills");
    assert_eq!(
        (left.asked, owner.answered.get()),
        (2, 2),
        "two asks were published, one ahead of each of the first two refills, and none ahead of the three \
         refills behind the take"
    );
    let taken = held_record((1, SESSION), 2, (1, 0, 1));
    assert_eq!(
        left.record.as_ref(),
        Some(&taken),
        "the owner's record at the pass's end is the one that answers ask 2, which the pass took"
    );
    assert_eq!(left.out, two_lines(&taken));
}

/// The cut. The pass takes the record of its first ask, and the channel then ends as a kill ends it: at
/// a refill, at a read, between two calls, and with a reset in the place of an end. Each pass states the form
/// `killed` over the taken ask at its end and at no call ahead of it, and leaves a reuse record that lists the
/// cut key last and names it in no list.
#[test]
fn a_pass_that_the_kill_cut_states_the_form_killed_over_the_taken_ask_and_leaves_the_reuse_record_of_one_pass()
 {
    let ended = |call: (Op, u64)| vec![(call, Answer::Ends("the channel ended"))];
    let reset = vec![((Op::Fill, 3), Answer::Ends("the channel: ConnectionReset"))];
    // Each row: where the channel ends, the calls that the round took, and the reuse record of the cut pass:
    // the keys it read, its exact hits and its acknowledged refills. Key 3 is the fourth key of the round.
    type Row = (
        &'static str,
        Vec<((Op, u64), Answer)>,
        Option<(usize, &'static str)>,
        (usize, &'static [u64], u64, u64),
    );
    let rows: [Row; 4] = [
        (
            "at the refill of the fourth key",
            ended((Op::Fill, 3)),
            None,
            (8, &[0, 2, 1, 3], 4, 3),
        ),
        (
            "at the read of the fourth key",
            ended((Op::Get, 3)),
            None,
            (7, &[0, 2, 1, 3], 3, 3),
        ),
        (
            "between the reply to the second refill and the third read",
            Vec::new(),
            Some((4, "the channel ended")),
            (4, &[0, 2, 1], 2, 2),
        ),
        (
            "at the refill of the fourth key, with a reset",
            reset,
            None,
            (8, &[0, 2, 1, 3], 4, 3),
        ),
    ];
    for (what, twists, ends, (calls, keys, exact, acked)) in rows {
        let cycle = filled_by_no_owner(&late(TIMEOUT_US));
        let owner = first_owner(&cycle, &[(1, 0, 1)]);
        let form = Some(Form::Killed);
        let left = reused_by(&cycle, &owner, form, (&twists, ends), &mut clock_us);
        let taken = held_record((1, SESSION), 1, (1, 0, 1));
        let stated = Settled {
            form: 1,
            run: RUN.to_owned(),
            cycle: CYCLE,
            ordinal: 1,
            settle: Form::Killed,
            ask: 1,
            record_sha256: sha256_of(line(&taken).as_bytes()),
        };
        assert_eq!(
            (left.exit, left.settled, left.out.as_str()),
            (0, Some(stated), two_lines(&taken).as_str()),
            "{what}: exit 0 behind a settle record of the form killed, the taken ask and its digest"
        );
        assert_eq!(
            (
                left.took.len(),
                left.took.iter().any(|(.., settled)| *settled)
            ),
            (calls, false),
            "{what}: the round took {calls} calls, and no settle record stood at one of them"
        );
        let tally = left.tally.expect("the reuse record");
        assert_eq!(
            tally,
            round_record((1, None), keys, (exact, Some(acked)), &[]),
            "{what}: the cut key is listed once, last, and stands in no list"
        );
        assert_eq!(written_admits(&tally), Ok(()), "{what}");
        assert_eq!(
            (left.asked, left.record),
            (1, Some(taken)),
            "{what}: the settle record names the owner's last record"
        );
    }
}

/// A cut pass whose reuse record cannot be published. The pass takes the record of its first ask, a directory
/// takes the reuse record's name inside that refill, and the channel ends at the refill of the fourth key, so
/// the publication of the reuse record is refused at the pass's end. The pass exits 1 and leaves no settle
/// record. The case shows the failed publication. The false pass that the order guards against needs the
/// reuse record absent, as a fault between the two publications would leave it if the settle record were
/// published first: `check` reads only the reuse
/// records that stand, and a settle record that states the form `killed` beside none would let it pass the
/// cycle without what the first pass read. The case's clock is scripted, so a stall of the host between the
/// ask's window and the read of its answer fails no sound tree.
#[test]
fn a_cut_pass_whose_reuse_record_cannot_be_published_exits_1_and_leaves_no_settle_record() {
    let cycle = filled_by_no_owner(&late(TIMEOUT_US));
    let (dir, base) = (cycle.dir(), cycle.base());
    let reuse = dir.join(record_name("reuse", 1));
    let taken_name = |_: &mut Record| {
        let made = std::fs::create_dir(&reuse).map_err(|error| error.kind());
        assert!(
            matches!(made, Ok(()) | Err(std::io::ErrorKind::AlreadyExists)),
            "premise: a directory takes the reuse record's name: {made:?}"
        );
    };
    let owner = Holding {
        changed: &taken_name,
        ..first_owner(&cycle, &[(1, 0, 1)])
    };
    let cut = [((Op::Fill, 3), Answer::Ends("the channel ended"))];
    let form = Some(Form::Killed);
    // A clock that steps 100 s a reading. The pass reads it twice, for the window of its one ask and at the
    // read that finds that ask's answer, which lies inside the ask's limit of 160 s; a reading behind those
    // two lies past the limit, so a retry that the case does not expect ends the pass.
    let stepped = Cell::new(0u64);
    let mut steps = || {
        stepped.set(stepped.get() + 100_000_000);
        Some(stepped.get())
    };
    let (exit, out, took) = passed_by(&cycle, &owner, form, (&cut, None), &mut steps);
    let taken = held_record((1, SESSION), 1, (1, 0, 1));
    assert_eq!(
        (
            out.as_str(),
            took.len(),
            Record::read(dir, base, 1).unwrap(),
            stepped.get()
        ),
        (two_lines(&taken).as_str(), 8, Some(taken), 200_000_000),
        "premise: the pass took the record of its first ask behind two readings of its clock, and the \
         channel's end cut it at its eighth call"
    );
    assert!(
        reuse.is_dir(),
        "premise: the reuse record's name holds the directory that took it"
    );
    assert_eq!(
        (exit, Settled::read(dir, base, 1).unwrap()),
        (1, None),
        "a cut pass with no reuse record exits 1 and states no form"
    );
}

/// No cut. The pass takes the record of its first ask, prints its two lines and then ends with the
/// channel standing: whole, on a reply under another session, behind a refill that the owner refused, which a
/// pass behind `late` goes on past, and at a call that ended at its limit. Each states no form and exits 1.
#[test]
fn a_pass_that_ends_with_its_channel_standing_states_no_form_and_exits_1_behind_its_reuse_record() {
    let limit = Answer::Ends("the owner did not answer inside the limit");
    // Each row: the one call that the round answers otherwise, the calls that the round took, and the reuse
    // record: the keys read, the exact hits, the acknowledged refills and the keys left unacknowledged.
    type Row = (
        &'static str,
        Vec<((Op, u64), Answer)>,
        (usize, &'static [u64], u64, u64, &'static [u64]),
    );
    let rows: [Row; 4] = [
        (
            "a pass that ends whole",
            Vec::new(),
            (10, &[0, 2, 1, 3, 4], 5, 5, &[]),
        ),
        (
            "a read answered under another session",
            vec![((Op::Get, 3), Answer::Strays)],
            (7, &[0, 2, 1, 3], 3, 3, &[]),
        ),
        (
            "a refill that the owner refused",
            vec![((Op::Fill, 3), Answer::Says(Replied::Refused))],
            (10, &[0, 2, 1, 3, 4], 5, 4, &[3]),
        ),
        (
            "a read that ended at its limit",
            vec![((Op::Get, 3), limit)],
            (7, &[0, 2, 1, 3], 3, 3, &[]),
        ),
    ];
    for (what, twists, (calls, keys, exact, acked, unacked)) in rows {
        let cycle = filled_by_no_owner(&late(TIMEOUT_US));
        let owner = first_owner(&cycle, &[(1, 0, 1)]);
        let form = Some(Form::Killed);
        let left = reused_by(&cycle, &owner, form, (&twists, None), &mut clock_us);
        let taken = held_record((1, SESSION), 1, (1, 0, 1));
        assert_eq!(
            (left.exit, left.settled, left.out.as_str()),
            (1, None, two_lines(&taken).as_str()),
            "{what}: the kill cut nothing, so no settle record states the form behind the two lines"
        );
        assert_eq!(
            (left.took.len(), left.tally),
            (
                calls,
                Some(round_record((1, None), keys, (exact, Some(acked)), unacked))
            ),
            "{what}: the reuse record of the pass as it ended"
        );
    }
}

/// No take. A pass whose every answer names commands of the table alone, one that the channel's end
/// cuts with no record taken, and one whose ask no record answers inside its limit each print no line, state
/// no form and exit 1.
#[test]
fn a_pass_that_takes_no_record_prints_no_line_states_no_form_and_exits_1() {
    let table: Triples<'_> = &[(0, 0, 1), (0, 0, 2), (0, 0, 3)];
    let ended = vec![((Op::Fill, 1), Answer::Ends("the channel ended"))];
    // A clock that steps 100 s a reading: the second reading behind an ask's limit of 160 s lies past it.
    let stepped = Cell::new(0u64);
    let mut steps = || {
        stepped.set(stepped.get() + 100_000_000);
        Some(stepped.get())
    };
    // Each row: the owner's triples, the round's one twist, the clock, the asks that were published, and the
    // reuse record: the keys read, the exact hits and the acknowledged refills. Key 1 is the third key.
    type Row<'r> = (
        &'static str,
        Triples<'r>,
        Vec<((Op, u64), Answer)>,
        &'r mut dyn FnMut() -> Option<u64>,
        (u64, &'static [u64], u64, u64),
    );
    let rows: [Row<'_>; 3] = [
        (
            "each record names commands of the table alone",
            table,
            Vec::new(),
            &mut clock_us,
            (5, &[0, 2, 1, 3, 4], 5, 5),
        ),
        (
            "the channel ends at the third refill with no record taken",
            table,
            ended,
            &mut clock_us,
            (3, &[0, 2, 1], 3, 2),
        ),
        (
            "no record answers the first ask inside its limit",
            &[],
            Vec::new(),
            &mut steps,
            (1, &[0], 1, 1),
        ),
    ];
    for (what, script, twists, clock, (asks, keys, exact, acked)) in rows {
        let cycle = filled_by_no_owner(&late(TIMEOUT_US));
        let owner = first_owner(&cycle, script);
        let left = reused_by(&cycle, &owner, Some(Form::Killed), (&twists, None), clock);
        assert_eq!(
            (left.exit, left.out.as_str(), left.settled),
            (1, "", None),
            "{what}: no line, no settle record, exit 1"
        );
        assert_eq!(
            (left.asked, left.tally),
            (
                asks,
                Some(round_record((1, None), keys, (exact, Some(acked)), &[]))
            ),
            "{what}: an ask ahead of each refill, and the reuse record of the pass as it ended"
        );
    }
}

/// The take holds its record to the rules that `settle` holds the record it takes to. A record that names a
/// payload write outstanding and keeps no counts of `late`, one that names a range, and one that answers under
/// another session than the open record's are each taken by no pass: it ends there with no line and exit 1.
#[test]
fn the_pass_takes_no_record_that_settle_refuses_or_that_answers_under_another_session() {
    let rows: [(&str, Changed<'_>); 3] = [
        ("no counts of late", &|record| record.late = None),
        ("a range", &|record| record.ranges = vec![[0, 4096]]),
        ("another session", &|record| record.session += 1),
    ];
    for (what, changed) in rows {
        let cycle = filled_by_no_owner(&late(TIMEOUT_US));
        let owner = Holding {
            changed,
            ..first_owner(&cycle, &[(1, 0, 1)])
        };
        let form = Some(Form::Killed);
        let left = reused_by(&cycle, &owner, form, (&[], None), &mut clock_us);
        assert_eq!(
            (left.exit, left.out.as_str(), left.settled),
            (1, "", None),
            "a record with {what}: no line, no settle record, exit 1"
        );
        assert_eq!(
            (left.asked, left.took.len(), left.tally),
            (1, 2, Some(round_record((1, None), &[0], (1, Some(1)), &[]))),
            "a record with {what}: the pass ends behind its first refill, which its record counts"
        );
    }
}

/// A pass in the form `killed` that meets a hit with other bytes ends there as every `reuse` does: exit 0, the
/// key under `other` in its record, and no settle record, since no kill cut it. The hit is the third key's,
/// behind the take at the first refill.
#[test]
fn a_pass_in_the_form_killed_that_meets_other_bytes_names_the_key_exits_0_and_states_no_form() {
    let cycle = filled_by_no_owner(&late(TIMEOUT_US));
    let owner = first_owner(&cycle, &[(1, 0, 1)]);
    let mut bytes = cycle.acts.content(1, 2);
    bytes[0] ^= 0xff;
    let other = Replied::Hit {
        version: 2,
        bytes,
        at_us: None,
        judged_error: false,
    };
    let twists = [((Op::Get, 1), Answer::Says(other))];
    let form = Some(Form::Killed);
    let left = reused_by(&cycle, &owner, form, (&twists, None), &mut clock_us);
    let mut named = round_record((1, None), &[0, 2, 1], (2, Some(2)), &[]);
    named.other = vec![1];
    assert_eq!(
        (left.exit, left.settled, left.tally),
        (0, None, Some(named)),
        "the pass ends at the hit of key 1 with other bytes, names it and states no form"
    );
    assert_eq!(
        left.out,
        two_lines(&held_record((1, SESSION), 1, (1, 0, 1)))
    );
}

/// What a pass in the form `killed` tells on its error stream at its three ends: behind a cut, the channel's
/// report with the ask that the settle record names; behind a whole pass, that the kill cut nothing; and with
/// no record taken, that it took none. The child writes the cell's lines to its own descriptors, so its
/// standard error holds what was told.
#[test]
fn a_pass_in_the_form_killed_tells_in_one_line_why_it_states_the_form_or_none() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::late_completion_tests::a_pass_in_the_form_killed_tells_in_one_line_why_it_states_the_form_or_none",
        Duration::from_secs(120),
        || {
            let ended = [((Op::Fill, 3), Answer::Ends("the channel ended"))];
            type Row<'r> = (Triples<'r>, &'r [((Op, u64), Answer)], (i32, &'static str));
            let rows: [Row<'_>; 3] = [
                (
                    &[(1, 0, 1)],
                    &ended,
                    (
                        0,
                        "cell: the channel ended: a call of the pass behind ask 1 ended with an error of the \
                         channel, and the settle record states the form killed",
                    ),
                ),
                (
                    &[(1, 0, 1)],
                    &[],
                    (
                        1,
                        "cell: the pass ended whole behind ask 1: the kill cut no call of it, and the reuse \
                         states no form",
                    ),
                ),
                (
                    &[(0, 0, 1)],
                    &[],
                    (
                        1,
                        "cell: no record of the owner named a payload write or a metadata command \
                         outstanding behind a refill of the pass: the reuse took none and states no form",
                    ),
                ),
            ];
            for (script, twists, (exit, line)) in rows {
                let cycle = filled_by_no_owner(&late(TIMEOUT_US));
                let owner = first_owner(&cycle, script);
                let form = Some(Form::Killed);
                let (left, told) =
                    heard(|| reused_by(&cycle, &owner, form, (twists, None), &mut clock_us));
                let left = left.expect("the reuse returned");
                assert_eq!(
                    (left.exit, told.lines().collect::<Vec<_>>()),
                    (exit, vec![line]),
                    "{script:?}"
                );
            }
        },
    );
}

/// The mode's guard. The word `killed` changes the `reuse` of a first tenure whose start was armed with
/// `late`, and no other. With the word unset, with the word `settled`, behind a start that was armed with no
/// instant and in the second tenure behind the interrupted start, the pass publishes no ask, prints no line,
/// writes no settle record, leaves the reuse record of every `reuse` there and exits 0. The owner of each row
/// would answer an ask with a payload write outstanding, so a pass that asked would take that record.
#[test]
fn every_other_reuse_asks_nothing_prints_nothing_and_states_no_form_whatever_the_word_reads() {
    let killed = Some(Form::Killed);
    let settled = Some(Form::Settled);
    let rows = [
        ("the word unset", None, late(TIMEOUT_US), false),
        ("the word settled", settled, late(TIMEOUT_US), false),
        (
            "a start armed with no instant",
            killed,
            Given::default(),
            false,
        ),
        ("the second tenure", killed, late(TIMEOUT_US), true),
    ];
    for (what, form, given, second) in rows {
        let cycle = filled_by_no_owner(&given);
        if second {
            cycle.started(2, &given);
            opened(&cycle, 2, NEXT_SESSION);
        }
        let start = if second {
            (2, NEXT_SESSION)
        } else {
            (1, SESSION)
        };
        let owner = Holding::of(cycle.dir(), start, &[(1, 0, 1)]);
        let left = reused_by(&cycle, &owner, form, (&[], None), &mut clock_us);
        assert_eq!(
            (left.exit, left.out.as_str(), left.settled),
            (0, "", None),
            "{what}: exit 0, no line and no settle record"
        );
        assert_eq!(
            (left.asked, owner.answered.get(), left.record),
            (0, 0, None),
            "{what}: no ask is published, so the owner states no record"
        );
        // The record of every `reuse` there: each of the five keys an exact hit; the count of acknowledged
        // refills behind a start that was armed with `late` alone; the interrupted start behind start 2.
        let acked = given.instant.map(|_| 5);
        let earlier = second.then_some(1);
        let whole = round_record((start.0, earlier), &[0, 2, 1, 3, 4], (5, acked), &[]);
        assert_eq!(left.tally, Some(whole), "{what}: the reuse record");
        let rows = cycle.ledger().lines;
        let refills = rows.iter().filter(|line| line.seq >= 11);
        assert_eq!(
            refills
                .map(|line| (line.key, line.session))
                .collect::<Vec<_>>(),
            [0, 2, 1, 3, 4].map(|key| (key, start.1)),
            "{what}: a row behind each acknowledged refill, under the start's session"
        );
    }
}

/// One attempt of `reuse` for each start, in the form `killed`. The first tenure's `reuse` takes the owner's
/// record, is cut at a refill as a kill cuts it, and states the form; a second `reuse` behind start 1 exits 2,
/// its round takes no call and no entry of the state directory changes. The `reuse` of the second tenure,
/// behind the next start, runs its pass whole, and a second `reuse` behind that start is refused the same
/// way. So each tenure's `reuse` runs once.
#[test]
fn in_the_form_killed_the_reuse_of_each_tenure_runs_once_and_a_second_one_behind_either_start_sends_nothing()
 {
    let given = late(TIMEOUT_US);
    let cycle = filled_by_no_owner(&given);
    let dir = cycle.dir();
    let killed = Some(Form::Killed);
    let cut = vec![((Op::Fill, 3), Answer::Ends("the channel ended"))];
    let first = first_owner(&cycle, &[(1, 0, 1)]);
    let left = reused_by(&cycle, &first, killed, (&cut, None), &mut clock_us);
    assert_eq!(
        (
            left.exit,
            left.took.len(),
            left.settled.map(|settled| settled.settle)
        ),
        (0, 8, Some(Form::Killed)),
        "the first tenure's reuse runs, is cut at the refill of its fourth key and states the form"
    );
    let stood = entries(dir);
    assert!(
        stood.contains_key(&record_name("reuse-attempt", 1)),
        "the pass left its reservation: {:?}",
        stood.keys()
    );
    let again = reused_by(&cycle, &first, killed, (&[], None), &mut clock_us);
    assert_eq!(
        (again.exit, again.took.len(), again.out.as_str()),
        (2, 0, ""),
        "a second reuse behind start 1 exits 2, and its round takes no call"
    );
    assert_eq!(entries(dir), stood, "and it changes no entry");
    cycle.started(2, &given);
    opened(&cycle, 2, NEXT_SESSION);
    let second = Holding::of(dir, (2, NEXT_SESSION), &[(1, 0, 1)]);
    let left = reused_by(&cycle, &second, killed, (&[], None), &mut clock_us);
    assert_eq!(
        (left.exit, left.took.len(), left.out.as_str()),
        (0, 10, ""),
        "the reuse behind the next start runs its pass whole: a read and a refill of each of five keys"
    );
    let stood = entries(dir);
    assert!(
        stood.contains_key(&record_name("reuse-attempt", 2)),
        "{:?}",
        stood.keys()
    );
    let again = reused_by(&cycle, &second, killed, (&[], None), &mut clock_us);
    assert_eq!(
        (again.exit, again.took.len(), again.out.as_str()),
        (2, 0, ""),
        "a second reuse behind start 2 exits 2, and its round takes no call"
    );
    assert_eq!(entries(dir), stood, "and it changes no entry");
}

/// The command `reuse` reads the late form's word behind the takeover's and ahead of the exercise's variables,
/// and hands it to the pass with the standard output. The command reads the host, and the one case that runs
/// it whole is ignored outside a cell, so its source holds that it hands the word on.
#[test]
fn the_reuse_command_reads_the_late_form_s_word_behind_the_takeover_s_and_hands_it_to_the_pass() {
    let reads = RefCell::new(Vec::new());
    let exit = super::crash::reuse_command(&|name: &str| {
        reads.borrow_mut().push(name.to_owned());
        None
    });
    let reads = reads.into_inner();
    assert_eq!(
        (exit, &reads[..2]),
        (
            2,
            &["KESTRIKE_CELL_TAKEOVER", "KESTRIKE_CELL_SETTLE"].map(str::to_owned)[..]
        ),
        "with no variable set the command ends at the exercise's own, behind its read of the two words"
    );
    // A word that is neither `settled` nor `killed`: the command ends with its usage ahead of the exercise's
    // variables, and so ahead of its connection.
    let reads = RefCell::new(Vec::new());
    let exit = super::crash::reuse_command(&|name: &str| {
        reads.borrow_mut().push(name.to_owned());
        (name == "KESTRIKE_CELL_SETTLE").then(|| "kiled".into())
    });
    let reads = reads.into_inner();
    let words = ["KESTRIKE_CELL_TAKEOVER", "KESTRIKE_CELL_SETTLE"];
    assert_eq!(exit, 2, "a misspelled form's word is refused: {reads:?}");
    assert!(
        reads.iter().all(|name| words.contains(&name.as_str())),
        "the command reads no variable of the exercise behind the refused word: {reads:?}"
    );
    let source = include_str!("crash.rs");
    let from = source.find("\npub(crate) fn reuse_command(").unwrap();
    let body = &source[from..source.find("\npub(crate) fn reuse_in(").unwrap()];
    let handed = [
        "let form = match late_completion::Form::given(var) {",
        "Err(why) => return usage(&why),",
        "(StateDir::Of(0), (form, &mut Printed));",
        "reusing_with(&exercise, state, commands::remote, &mut clock_us, taking)",
    ];
    for text in handed {
        assert_eq!(body.matches(text).count(), 1, "{text}");
    }
}
