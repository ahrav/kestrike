//! The tests run `owner_body::body` in a two-owner loop. Tenures that reach `incarnate` use the range's
//! simulated device and store with the frame's storage and arena.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use super::*;
use crate::bind::OwnerLock;
use crate::host::link::StatusCell;
use crate::host::owner_body::{self, End, Entry, Kept, Step, Tenure};
use crate::host::owners::tests::clocked::{Clocked, Paused};
use crate::host::owners::{self, Holding, Over, Owned, Owners};
use crate::host::range_tenure::{Devices, Place as At, Stuck};
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};
use crate::native::{
    ArenaRegistration, DeviceLease, DeviceStopped, Environment, RangeTenure, Watchdog,
    registration_tests,
};
use crate::net::owner_tests::{PRINCIPALS, entries};
use crate::storage::test_platform::Log;
use crate::storage::warm_sim::log_of;
use crate::storage::{FormatId, Turn};

const MODULE: &str = "host::incarnation::tests::owner_body";
const DEADLINE: Duration = Duration::from_secs(600);
const S: u64 = 1_000_000;
const STEP_US: u64 = S / 10;
const OWNERS: usize = 2;
/// What `Range::read` holds for a range whose owner has read no value of the clock since the lend of its seat.
/// The clock begins at 0 and steps by `STEP_US`, so every value it takes differs from this one.
const UNREAD: u64 = u64::MAX;
const STALL: Duration = Duration::from_millis(5);
const GAP: Duration = Duration::from_millis(100);
const FORMAT: FormatId = FormatId([0x44; 16]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Serve,
    StrikeInTurn(u32),
    StrikeBeforeIncarnate,
    SilentFromTurn(u32),
    LeakReader,
    Refuse(Step),
    StrikeInRegister,
    LoseLease,
    LosePort,
    LosePortAlone,
    LoseWatchdog,
    Stick(Fault, Comes),
    /// The range holds both roots of a layout with another block length, as a drive that was split otherwise before.
    OtherSplit,
    /// Ahead of its incarnation the tenure reads the clock until the sibling's range was lent this many times, and
    /// unwinds there.
    StrikeBesideStart(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Close,
    Release,
    Teardown,
    Shutdown,
    Drain,
    Table,
    PortStop,
    PortGone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comes {
    Never,
    Behind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    Placed {
        owner: usize,
        kept: Kept,
    },
    Opened {
        owner: usize,
        warm: bool,
        attempts: u32,
        hit: bool,
    },
    Told(usize),
    Served(usize),
    /// The incarnation ended with no serving turn.
    Unserved {
        owner: usize,
        open: String,
    },
    ClientDropped {
        owner: usize,
        storage: usize,
    },
    Returned {
        owner: usize,
        storage: usize,
        arena: usize,
        locked: bool,
    },
    Unplaced {
        owner: usize,
        locked: bool,
    },
    Refused {
        owner: usize,
        step: Step,
    },
    Ended {
        owner: usize,
        kept: Kept,
        unwound: bool,
        noted: bool,
        unproven: bool,
        undone: bool,
    },
}

struct Carried(World);

// SAFETY: one thread at a time holds a range's world and every handle made of it. `Lent` takes the world on
// the incarnation's thread and returns it before that thread ends, and the loop joins that thread before
// it starts the range's next incarnation.
unsafe impl Send for Carried {}

#[derive(Default)]
struct Range {
    lent: AtomicBool,
    tenures: AtomicU64,
    left: Mutex<Option<(DeviceLease, RangeTenure)>>,
    world: Mutex<Option<Carried>>,
    /// The clock value that the range's owner read last, and `UNREAD` from the lend of its seat to its first read.
    read: AtomicU64,
    /// The thread of the range's last body, from `Rig::place` to the `park` that first reads the thread's end.
    /// The thread lives while the value lives that `Rig::place` put into its `BODY`.
    thread: Mutex<Option<Weak<()>>>,
    /// While set, `Rig::ended` does not return: the body's thread stands between its end and its return, as a
    /// thread does that the host's scheduler took off its core there. `Rig::ended` fails where it has stood so
    /// for 240 s of the wall clock, the bound of one run of the loop.
    stays: AtomicBool,
    turns: AtomicU32,
    window_ends: AtomicU64,
    reported: AtomicU64,
    ends: AtomicU32,
    served: Mutex<Vec<Instant>>,
    acts: Mutex<VecDeque<Act>>,
    word: AtomicBool,
    cell: StatusCell,
}

impl Range {
    /// Whether the loop has yet to join the thread of the range's last body. The thread's locals drop behind the
    /// release of its result, so the turn of the loop that follows their drop finds the thread finished and joins
    /// it: the `park` that first reads the drop counts the thread as unjoined once more and forgets it.
    fn unjoined(&self) -> bool {
        let mut thread = self.thread.lock().unwrap();
        let ended = thread.take_if(|lives| lives.strong_count() == 0);
        ended.is_some() || thread.is_some()
    }
}

type StuckEnd = (usize, Vec<Stuck>, Option<String>);

struct Sim {
    ranges: [Range; OWNERS],
    /// The fixture's clock and, under its lock, whether each range runs, which it does from the lend of its seat
    /// to `Rig::ended`. `Rig::ended` tells a range's end under this lock, and `park` holds it from its reading of
    /// the ranges to its step, which is an act of that hold.
    runs: Clocked<[bool; OWNERS]>,
    closing: AtomicBool,
    rooted: AtomicBool,
    stop: AtomicBool,
    lines: Mutex<Vec<Line>>,
    logs: Mutex<Vec<Log>>,
    places: AtomicU32,
    room: AtomicU64,
    serial: Mutex<()>,
    unserial: AtomicU32,
    unproven: AtomicBool,
    unwatched: AtomicBool,
    renews: AtomicBool,
    stuck: Mutex<Vec<StuckEnd>>,
    dir: PathBuf,
}

struct Turned(Rc<Cell<u64>>);

impl ServingClock for Turned {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get())
    }
}

pub(super) struct LeftBehind {
    pub(super) port: bool,
    pub(super) proof: Option<DeviceStopped>,
    pub(super) stuck: Vec<Stuck>,
}

pub(super) struct Hands<'d> {
    sim: &'d Sim,
    fault: Option<Fault>,
    at: RangeTenure,
    lease: Cell<Option<DeviceLease>>,
}

impl<'a> Devices<Reserving, Mux<'a>> for Hands<'_> {
    type Port = ();
    type Serial<'g>
        = std::sync::MutexGuard<'g, ()>
    where
        Self: 'g;

    fn serial(&self) -> std::sync::MutexGuard<'_, ()> {
        let serial = self.sim.serial.lock();
        serial.unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn now_us(&self) -> u64 {
        self.sim.now()
    }

    fn pause(&self) {
        self.sim.read(self.at.range);
    }

    fn driver(&self, disk: Reserving) -> Result<DeviceStopped, String> {
        drop(disk);
        if self.fault == Some(Fault::Drain) {
            return Err("planted at the drain".to_owned());
        }
        let lease = self.lease.take().ok_or("the range's lease is out")?;
        Ok(lease.drained(self.at))
    }

    fn unconnected(&self) -> Option<Reserving> {
        None
    }

    fn port(&self, transport: Mux<'a>) -> (Option<()>, Result<(), String>) {
        self.sim.held_serial();
        drop(transport);
        match self.fault {
            Some(Fault::PortStop) => (Some(()), Err("planted at the port's stop".to_owned())),
            Some(Fault::PortGone) => (None, Ok(())),
            _ => (Some(()), Ok(())),
        }
    }
}

thread_local! {
    static FRAME: RefCell<(Option<Log>, Option<Log>)> = const { RefCell::new((None, None)) };
    /// What `Rig::place` gives the thread of a body to own, so that the thread's end drops it.
    static BODY: RefCell<Option<Arc<()>>> = const { RefCell::new(None) };
}

fn live() -> (usize, usize) {
    FRAME.with_borrow(|(storage, arena)| {
        let live = |log: &Option<Log>| log.as_ref().map_or(0, Log::live);
        (live(storage), live(arena))
    })
}

impl Sim {
    fn new(room: u64) -> Self {
        let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "owner-body", 0o700);
        for owner in 0..OWNERS {
            let mut made = std::fs::DirBuilder::new();
            std::os::unix::fs::DirBuilderExt::mode(&mut made, 0o700);
            made.create(dir.join(format!("owner.{owner}")))
                .expect("the owner's state directory");
        }
        Self {
            ranges: Default::default(),
            runs: Clocked::default(),
            closing: AtomicBool::new(false),
            rooted: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            lines: Mutex::default(),
            logs: Mutex::default(),
            places: AtomicU32::new(0),
            room: AtomicU64::new(room),
            serial: Mutex::default(),
            unserial: AtomicU32::new(0),
            unproven: AtomicBool::new(false),
            unwatched: AtomicBool::new(false),
            renews: AtomicBool::new(false),
            stuck: Mutex::default(),
            dir,
        }
    }

    fn state(&self, owner: usize) -> PathBuf {
        self.dir.join(format!("owner.{owner}"))
    }

    fn now(&self) -> u64 {
        self.runs.now()
    }

    fn locked(&self, owner: usize) -> bool {
        OwnerLock::acquire(&self.state(owner)).is_err()
    }

    fn log(&self, line: Line) {
        self.lines.lock().unwrap().push(line);
    }

    fn lines(&self) -> Vec<Line> {
        self.lines.lock().unwrap().clone()
    }

    fn act(&self, owner: usize, acts: &[Act]) {
        self.ranges[owner].acts.lock().unwrap().extend(acts);
    }

    fn turns(&self, owner: usize) -> u32 {
        self.ranges[owner].turns.load(Ordering::Acquire)
    }

    fn began(&self, owner: usize) -> usize {
        let placed = |line: &&Line| matches!(line, Line::Placed { owner: of, .. } if *of == owner);
        self.lines.lock().unwrap().iter().filter(placed).count()
    }

    /// Reads the clock for `owner` and waits for its next step, `STALL` of the wall clock at the longest.
    fn read(&self, owner: usize) {
        let (from, began) = (self.now(), Instant::now());
        self.ranges[owner].read.store(from, Ordering::Release);
        while self.now() == from && began.elapsed() < STALL {
            std::thread::yield_now();
        }
    }

    /// Steps the clock by `STEP_US` where no range is behind. A range that runs is behind while the value it read
    /// last is not the clock's, and `park` leaves every read in place: the reads of one value count until the clock
    /// steps. A range that ended is behind while the loop has yet to join the thread of its body, which
    /// `Range::unjoined` reads. The clock stands from a range's end to that join: `park` reads the ranges and
    /// steps under one hold of the lock of `runs`, so a step lands ahead of an end or behind its join. The
    /// reading, the pause of a case and the step are one act of that lock (`clocked::Clocked::park`), and the
    /// fixture has no other writer of its clock and no step of its own to make. `park` takes `runs` ahead of a
    /// range's `thread`, and the fixture holds no lock where it takes `runs`.
    fn park(&self) {
        self.park_pausing(&mut |_| {});
    }

    /// `park`, with `pause` called where `Clocked::park` pauses: ahead of the hold, and between the reading of
    /// the ranges and the step.
    fn park_pausing(&self, pause: &mut dyn FnMut(Paused)) {
        self.runs.park(STEP_US, pause, |runs, now| {
            let behind = |(range, runs): &(&Range, bool)| match runs {
                true => range.read.load(Ordering::Acquire) != now,
                false => range.unjoined(),
            };
            self.ranges.iter().zip(*runs).filter(behind).count() == 0
        });
        std::thread::yield_now();
    }

    fn gap(&self, owner: usize) -> Duration {
        let served = self.ranges[owner].served.lock().unwrap();
        let gaps = served.windows(2).map(|pair| pair[1] - pair[0]);
        gaps.max().unwrap_or_default()
    }
}

struct Seat<'s> {
    sim: &'s Sim,
    range: usize,
    tenure: u64,
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        let (storage, arena) = live();
        self.sim.log(Line::Returned {
            owner: self.range,
            storage,
            arena,
            locked: self.sim.locked(self.range),
        });
        self.sim.ranges[self.range]
            .lent
            .store(false, Ordering::Release);
    }
}

struct Holder<'s>(&'s Sim);

impl<'s> Holding for Holder<'s> {
    type Seat = Seat<'s>;

    fn lend(&mut self, range: usize) -> Option<Seat<'s>> {
        let sim = self.0;
        let held = &sim.ranges[range];
        let closing = sim.closing.load(Ordering::Acquire);
        let free = !closing && !held.lent.swap(true, Ordering::AcqRel);
        free.then(|| {
            held.read.store(UNREAD, Ordering::Release);
            sim.runs.hold()[range] = true;
            Seat {
                sim,
                range,
                tenure: held.tenures.fetch_add(1, Ordering::AcqRel) + 1,
            }
        })
    }

    fn waits(&self, range: usize) -> bool {
        range > 0 && !self.0.rooted.load(Ordering::Acquire)
    }

    fn turn(&mut self, _: u64) -> Turn {
        let lent = |range: &Range| range.lent.load(Ordering::Acquire);
        match (
            self.0.closing.load(Ordering::Acquire),
            self.0.ranges.iter().any(lent),
        ) {
            (false, _) => Turn::Lending,
            (true, true) => Turn::Closing,
            (true, false) => Turn::Stopped,
        }
    }

    fn turn_beside(&mut self, now_us: u64) -> Turn {
        self.turn(now_us)
    }

    fn close(&mut self, _: u64) {
        self.0.closing.store(true, Ordering::Release);
    }

    fn ended_proof(&mut self, range: usize) -> Option<DeviceStopped> {
        let left = self.0.ranges[range].left.lock().unwrap().take();
        left.map(|(lease, tenure)| lease.drained(tenure))
    }
}

struct Leased<'s> {
    sim: &'s Sim,
    at: RangeTenure,
    lease: Option<DeviceLease>,
}

impl Drop for Leased<'_> {
    fn drop(&mut self) {
        if let Some(lease) = self.lease.take() {
            *self.sim.ranges[self.at.range].left.lock().unwrap() = Some((lease, self.at));
        }
    }
}

struct Lent<'s> {
    sim: &'s Sim,
    range: usize,
    world: Option<Carried>,
}

impl<'s> Lent<'s> {
    fn take(sim: &'s Sim, range: usize) -> Self {
        let kept = sim.ranges[range].world.lock().unwrap().take();
        Self {
            sim,
            range,
            world: Some(kept.unwrap_or_else(|| Carried(World::warm(false)))),
        }
    }

    fn world(&self) -> &World {
        &self.world.as_ref().expect("the range's world").0
    }
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        *self.sim.ranges[self.range].world.lock().unwrap() = self.world.take();
    }
}

struct Place<'s> {
    sim: &'s Sim,
    owner: usize,
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.sim.places.fetch_sub(1, Ordering::AcqRel);
        self.sim.log(Line::Unplaced {
            owner: self.owner,
            locked: self.sim.locked(self.owner),
        });
    }
}

struct Probe<'s> {
    sim: &'s Sim,
    owner: usize,
    _client: Option<Client<Recorder, MemLog>>,
}

impl Drop for Probe<'_> {
    fn drop(&mut self) {
        self.sim.log(Line::ClientDropped {
            owner: self.owner,
            storage: live().0,
        });
    }
}

struct Rig<'s>(&'s Sim);

impl Rig<'_> {
    fn refuses(&self, owner: usize, step: Step) -> Result<(), String> {
        let mut acts = self.0.ranges[owner].acts.lock().unwrap();
        match acts.front() {
            Some(Act::Refuse(refused)) if *refused == step => {
                acts.pop_front();
                Err(format!("planted at {step:?}"))
            }
            _ => Ok(()),
        }
    }
}

impl<'s> owner_body::Owner for Rig<'s> {
    type Platform = TestPlatform;
    type Seat = Seat<'s>;
    type Place = Place<'s>;
    type Env = Environment;
    type Client = Probe<'s>;
    type Returned<'l>
        = Seat<'s>
    where
        Self: 'l;
    type Serial<'g>
        = std::sync::MutexGuard<'g, ()>
    where
        Self: 'g;
    type Refusal = String;

    fn place(&self, owner: usize, kept: Kept) -> Result<Place<'s>, String> {
        // The first call of a body, on the body's thread.
        let lives = Arc::new(());
        *self.0.ranges[owner].thread.lock().unwrap() = Some(Arc::downgrade(&lives));
        BODY.set(Some(lives));
        self.refuses(owner, Step::Place)?;
        self.0.places.fetch_add(1, Ordering::AcqRel);
        self.0.log(Line::Placed { owner, kept });
        Ok(Place { sim: self.0, owner })
    }

    fn lock(&self, owner: usize) -> Result<OwnerLock, String> {
        self.refuses(owner, Step::Lock)?;
        OwnerLock::acquire(&self.0.state(owner)).map_err(|error| error.to_string())
    }

    fn storage(&self, owner: usize) -> Result<Storage<TestPlatform>, String> {
        self.refuses(owner, Step::Storage)?;
        let storage = storage(1);
        let log = log_of(&storage);
        self.0.logs.lock().unwrap().push(log.clone());
        FRAME.set((Some(log), None));
        Ok(storage)
    }

    fn serial(&self) -> std::sync::MutexGuard<'_, ()> {
        let serial = self.0.serial.lock();
        serial.unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn env(&self) -> Environment {
        Environment::detached()
    }

    fn arena(&self, owner: usize) -> Result<BufferArena<TestPlatform>, String> {
        self.refuses(owner, Step::Arena)?;
        let arena = arena_with(16, 9);
        let log = arena.platform().log();
        self.0.logs.lock().unwrap().push(log.clone());
        FRAME.with_borrow_mut(|frame| frame.1 = Some(log));
        Ok(arena)
    }

    fn register<'a>(
        &self,
        owner: usize,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        self.0.held_serial();
        let strikes = {
            let mut acts = self.0.ranges[owner].acts.lock().unwrap();
            let strikes = acts.front() == Some(&Act::StrikeInRegister);
            if strikes {
                acts.pop_front();
            }
            strikes
        };
        assert!(!strikes, "planted in a maker of owner {owner}");
        self.refuses(owner, Step::Registration)?;
        Ok(registration_tests::ready(env, arena))
    }

    fn watchdog(&self) -> Result<Watchdog, String> {
        self.0.held_serial();
        if self.0.unwatched.swap(false, Ordering::AcqRel) {
            return Err("planted at the undo's watchdog".to_owned());
        }
        Ok(registration_tests::watchdog())
    }

    fn patience(&self) -> Duration {
        let lost = self.0.unproven.load(Ordering::Acquire);
        Duration::from_millis(if lost { 300 } else { 20_000 })
    }

    fn room(&self, _: &mut Place<'s>, kept: Kept) -> bool {
        let bytes = kept.storage.saturating_add(kept.arena);
        let taken = |room: u64| room.checked_sub(bytes);
        let room = &self.0.room;
        room.try_update(Ordering::AcqRel, Ordering::Acquire, taken)
            .is_ok()
    }

    fn refused(&self, owner: usize, step: Step, _: String) {
        self.0.log(Line::Refused { owner, step });
    }

    fn holds(&self, owner: usize) -> Option<String> {
        let stuck = self.0.stuck.lock().unwrap();
        let last = stuck.iter().rev().find(|(of, ..)| *of == owner)?;
        last.2.clone()
    }

    /// Tells the end of `owner`'s body once: the `Ended` line, the count of the range's ends and the end of its
    /// running stand inside one hold of the lock that `Sim::park` takes, so what a script reads of the end and
    /// what the clock reads of it are one event, and a step lands ahead of both or behind the loop's join.
    fn ended(&self, owner: usize, end: End) {
        let holds = end.holds();
        let stuck = (owner, end.stuck, holds);
        self.0.stuck.lock().unwrap().push(stuck);
        let mut runs = self.0.runs.hold();
        self.0.log(Line::Ended {
            owner,
            kept: end.kept,
            unwound: end.unwound,
            noted: end.note.is_some(),
            unproven: end.unproven,
            undone: end.undo.is_none(),
        });
        self.0.ranges[owner].ends.fetch_add(1, Ordering::AcqRel);
        // The body reads the clock no more, and `Sim::park` holds the clock from here to the loop's join of the
        // body's thread.
        runs[owner] = false;
        drop(runs);
        // The wait is bounded as one run of the loop is, so a case that fails beside a held thread ends.
        let began = Instant::now();
        while self.0.ranges[owner].stays.load(Ordering::Acquire) {
            let stands = began.elapsed() > Duration::from_secs(240);
            assert!(
                !stands,
                "the case stands still: the thread of owner {owner}'s body is held behind its end"
            );
            std::thread::yield_now();
        }
    }

    fn tenure<'l>(&self, held: owner_body::Held<'l, '_, '_, Self>) -> Tenure<Probe<'s>, Seat<'s>> {
        tenure(self.0, held)
    }
}

fn tenure<'s>(
    sim: &'s Sim,
    held: owner_body::Held<'_, '_, '_, Rig<'s>>,
) -> Tenure<Probe<'s>, Seat<'s>> {
    let owner_body::Held {
        owner,
        incarnation,
        ended,
        storage,
        arena,
        registration,
        seat,
        stop,
        report,
        ..
    } = held;
    let range = &sim.ranges[owner];
    let act = range.acts.lock().unwrap().pop_front();
    let act = act.unwrap_or(Act::Serve);
    let at = RangeTenure {
        range: owner,
        tenure: seat.tenure,
    };
    let mut leased = Leased {
        sim,
        at,
        lease: Some(registration.range_attached(at)),
    };
    if let Act::StrikeBesideStart(starts) = act {
        let beside = &sim.ranges[(owner + 1) % OWNERS].tenures;
        while beside.load(Ordering::Acquire) < starts {
            sim.read(owner);
        }
    }
    assert!(
        !matches!(act, Act::StrikeBeforeIncarnate | Act::StrikeBesideStart(_)),
        "planted ahead of the incarnation of owner {owner}"
    );
    if act == Act::LeakReader {
        std::mem::forget(storage.register().expect("a reader registration"));
    }
    if matches!(act, Act::LosePort | Act::LosePortAlone) {
        std::mem::forget(registration.device_attached());
    }
    if act == Act::LoseWatchdog {
        sim.unwatched.store(true, Ordering::Release);
    }
    if act == Act::OtherSplit {
        *range.world.lock().unwrap() = Some(Carried(split_before()));
    }
    let lent = Lent::take(sim, owner);
    let (fault, comes) = match act {
        Act::Stick(fault, comes) => (Some(fault), comes),
        _ => (None, Comes::Behind),
    };
    let port = fault.map(|_| registration.device_attached());
    let hands = Hands {
        sim,
        fault,
        at,
        lease: Cell::new(fault.and_then(|_| leased.lease.take())),
    };
    if fault == Some(Fault::Table) {
        lent.world().registry.borrow_mut().budget = Some(0);
    }
    let link = Link::default();
    let (turn, last) = (Cell::new(0_u32), Cell::new(None::<Status>));
    let asked = Cell::new(false);
    let hooked = |_: Open| -> Option<Exit> {
        turn.set(turn.get() + 1);
        if turn.get() == 1 {
            sim.log(Line::Served(owner));
        }
        range.turns.fetch_add(1, Ordering::AcqRel);
        range.served.lock().unwrap().push(Instant::now());
        report.rooted(Some(FORMAT), |_| sim.rooted.store(true, Ordering::Release));
        let beside = sim.turns((owner + 1) % OWNERS) >= 3;
        if fault.is_some() && turn.get() >= 3 && beside {
            stop.store(true, Ordering::Release);
            asked.set(true);
        }
        let strikes = matches!(act, Act::StrikeInTurn(from) if turn.get() >= from && beside);
        assert!(!strikes, "planted in a turn of owner {owner}");
        let silent = matches!(act, Act::SilentFromTurn(from) if turn.get() >= from && beside);
        if let Some(status) = last.get().filter(|_| !silent) {
            // The loop dates a status by the turn that first reads it, which is no earlier than this reading.
            let now = sim.now();
            range.reported.store(now, Ordering::Release);
            report.status(&status);
        }
        None
    };
    let (stopping, turned) = (Cell::new(false), Rc::new(Cell::new(0_u64)));
    let serving: Box<dyn ServingClock> = match sim.renews.load(Ordering::Acquire) {
        true => Box::new(Turned(Rc::clone(&turned))),
        false => Box::new(ZeroClock),
    };
    let reading = |readings: u32, control: &SimControl, _: &AtomicBool| {
        if let Some(status) = link.status.take() {
            last.set(Some(status));
        }
        turned.set(u64::from(readings) * 100);
        sim.read(owner);
        if !asked.get() || stopping.replace(true) {
            return;
        }
        match fault {
            Some(Fault::Teardown) => panic!("planted in the teardown of owner {owner}"),
            Some(Fault::Shutdown) => control.unwind_after(1, Some(Unwind::Pick)),
            _ => {}
        }
    };
    let drain = move |control: &SimControl, reading: u32| match (fault, reading) {
        (Some(Fault::Close), 1) => control.unwind_next(Some(Unwind::Pick)),
        (Some(Fault::Release), 1) => control.unwind_after(1, Some(Unwind::Pick)),
        _ => {}
    };
    let principals = entries();
    let keys = Keys {
        principals: &PRINCIPALS[..1],
        entries: &principals[..1],
        epoch: 1,
        put: &[],
    };
    let mut key = [0; KEY_LEN];
    key.copy_from_slice(principals[0].key);
    let drive = Drive {
        word: Some(stop),
        arena: Some(arena),
        hooked: Some(Box::new(hooked)),
        reading: Box::new(reading),
        clock: serving,
        crowded: matches!(fault, Some(Fault::Close | Fault::Release)),
        drain: Box::new(drain),
        range: fault.map(|_| &hands),
        window_ends: Some(&range.window_ends),
        run: (std::process::id(), incarnation),
        ended,
        keyed: Some((keys, key)),
        ..Drive::plain()
    };
    let mut ran = incarnation_over(lent.world(), &link, drive, storage);
    let ending = ran.ending.expect("the incarnation's end");
    if fault == Some(Fault::Table) {
        lent.world().registry.borrow_mut().budget = None;
    }
    let left = ran.left.take();
    let (stuck, proof) = left.map_or_else(Default::default, |left| (left.stuck, left.proof));
    let out = [At::Port, At::Unported];
    match port {
        Some(port) if stuck.iter().any(|stuck| out.contains(&stuck.place)) => {
            std::mem::forget(port);
        }
        Some(port) => registration
            .device_stopped(port.stopped())
            .expect("the port's own proof"),
        None => {}
    }
    match (hands.lease.take(), comes) {
        (Some(lease), Comes::Never) => {
            sim.unproven.store(true, Ordering::Release);
            std::mem::forget(lease);
        }
        (lease, _) if fault.is_some() => drop(Leased { sim, at, lease }),
        _ => {}
    }
    let stopped = ran.custody == Some(Handed::Driver) && ending.stopped == Stopped::Custody(Ok(()));
    let lease = stopped.then(|| leased.lease.take()).flatten();
    let lease = match act {
        Act::LoseLease => {
            sim.unproven.store(true, Ordering::Release);
            std::mem::forget(lease);
            None
        }
        Act::LosePortAlone => {
            let proof = lease.map(|lease| lease.drained(at));
            let retired = proof.map(|proof| registration.device_stopped(proof));
            assert_eq!(
                retired,
                Some(Ok(())),
                "the range's lease comes back in the tenure"
            );
            None
        }
        _ => lease,
    };
    sim.log(Line::Opened {
        owner,
        warm: matches!(ending.open, Opening::Warm(..)),
        attempts: shard_now(&lent.world().store).attempts,
        hit: ran.client == Some((SessionState::Active, Some(Fetched::Complete))),
    });
    if turn.get() == 0 {
        sim.log(Line::Unserved {
            owner,
            open: format!("{:?}", ending.open),
        });
    }
    let planned = ending.exit == Exit::Stopped;
    Tenure {
        label: Some(if planned {
            Label::Stopped
        } else {
            Label::Rerun
        }),
        planned,
        done: false,
        unpublished: ending.unpublished,
        client: Some(Probe {
            sim,
            owner,
            _client: ending.client,
        }),
        returned: Some(seat),
        proof: lease.map(|lease| lease.drained(at)).or(proof),
        stuck,
        cause: None,
    }
}

/// A range that awaits its first format over the two roots of another layout.
fn split_before() -> World {
    use crate::storage::{Slot, volume_fixture as volume};
    let media = crate::storage::device::sim::media(volume::MEDIA);
    for (slot, at) in [(Slot::A, 0), (Slot::B, 8192)] {
        let root = volume::root_of_unit(8192, FormatId([0x5a; 16]), 9, slot);
        media.borrow_mut()[at..at + 8192].copy_from_slice(&root);
    }
    World {
        unformatted: Some(media),
        ..World::fresh()
    }
}

fn policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 42 * S,
        start_us: 10 * S,
        tries: PUBLISH_TRIES,
    };
    Policy::new(terms, None).unwrap()
}

fn ran<'s>(sim: &'s Sim, script: &mut dyn FnMut()) -> (Over, Vec<usize>) {
    let rig = Rig(sim);
    let body = |start: owners::Start<'_, Seat<'s>, Entry>| owner_body::body(&rig, start, &|| false);
    let ran = looped(sim, script, |owners| {
        owners::run(owners, &body).expect("a time namespace the cores admit")
    });
    (ran.over, ran.held)
}

fn looped<'s>(
    sim: &'s Sim,
    script: &mut dyn FnMut(),
    run: impl FnOnce(Owners<'_, Holder<'s>>) -> owners::Ran<Holder<'s>>,
) -> owners::Ran<Holder<'s>> {
    let owned = |range: &'s Range| Owned {
        stop: &range.word,
        cell: &range.cell,
    };
    let ranges: Vec<Owned<'_>> = sim.ranges.iter().map(owned).collect();
    let began = Instant::now();
    let mut now_us = || sim.now();
    let mut park = || {
        let stands = began.elapsed() > Duration::from_secs(240);
        assert!(!stands, "the case stands still: {:?}", sim.lines());
        script();
        sim.park();
    };
    let owners = Owners {
        holder: Holder(sim),
        ranges: &ranges,
        policy: policy(),
        ended: None,
        time: &Source::INITIAL,
        stop: &sim.stop,
        now_us: &mut now_us,
        park: &mut park,
    };
    run(owners)
}

impl Sim {
    fn count(&self, wanted: &Line) -> usize {
        let lines = self.lines.lock().unwrap();
        lines.iter().filter(|line| *line == wanted).count()
    }

    fn mapped(&self) -> u64 {
        let logs = self.logs.lock().unwrap();
        let left = |log: &Log| {
            let mapped: usize = log.mapped().iter().map(|(_, len)| len).sum();
            let unmapped: usize = log.ranges(Op::Unmap).iter().map(|(_, len)| len).sum();
            (mapped - unmapped) as u64
        };
        logs.iter().map(left).sum()
    }

    fn live(&self) -> u64 {
        let logs = self.logs.lock().unwrap();
        logs.iter().map(|log| log.live_bytes() as u64).sum()
    }
}

fn position(lines: &[Line], from: usize, wanted: impl Fn(&Line) -> bool) -> usize {
    let found = lines[from..].iter().position(wanted);
    from + found.unwrap_or_else(|| panic!("no such line from {from} on: {lines:?}"))
}

fn ends(lines: &[Line], of: usize) -> Vec<(Kept, bool, bool, bool, bool)> {
    let ended = |line: &Line| match line {
        Line::Ended {
            owner,
            kept,
            unwound,
            noted,
            unproven,
            undone,
        } if *owner == of => Some((*kept, *unwound, *noted, *unproven, *undone)),
        _ => None,
    };
    lines.iter().filter_map(ended).collect()
}

fn opens(lines: &[Line], of: usize) -> Vec<(bool, u32, bool)> {
    let opened = |line: &Line| match line {
        Line::Opened {
            owner,
            warm,
            attempts,
            hit,
        } if *owner == of => Some((*warm, *attempts, *hit)),
        _ => None,
    };
    lines.iter().filter_map(opened).collect()
}

fn settled(sim: &Sim, lines: &[Line]) {
    let counted = |line: &Line| match line {
        Line::Ended { kept, .. } => kept.storage.saturating_add(kept.arena),
        _ => 0,
    };
    let kept: u64 = lines.iter().map(counted).sum();
    assert_eq!(
        sim.mapped(),
        kept,
        "the bytes that stay mapped are the bytes the ends counted: {lines:?}"
    );
    assert_eq!(
        sim.places.load(Ordering::Acquire),
        0,
        "every place is given back"
    );
    assert_eq!(
        sim.unserial.load(Ordering::Acquire),
        0,
        "each register and each watchdog runs under the serial guard"
    );
    for owner in 0..OWNERS {
        assert!(!sim.locked(owner), "the lock of owner.{owner} is free");
    }
}

struct Played {
    sim: Sim,
    over: Over,
    lines: Vec<Line>,
    asked: Option<(u64, u64)>,
    beside: (u32, u32),
}

fn played(acts: &[Act], tell: bool, serves: usize, room: u64) -> Played {
    let sim = Sim::new(room);
    sim.act(0, acts);
    let (mut told, mut asked, mut again, mut ended) = (false, None, None, None);
    let mut script = || {
        let word = sim.ranges[0].word.load(Ordering::Acquire);
        let stops = sim.stop.load(Ordering::Acquire);
        if tell && !told && sim.turns(0) >= 3 && sim.turns(1) >= 3 {
            told = true;
            sim.log(Line::Told(0));
            sim.ranges[0].word.store(true, Ordering::Release);
        } else if word && !told && !stops && asked.is_none() {
            let reported = sim.ranges[0].reported.load(Ordering::Acquire);
            asked = Some((reported, sim.now()));
            told = true;
        }
        if ended.is_none() && sim.ranges[0].ends.load(Ordering::Acquire) > 0 {
            ended = Some(sim.turns(1));
        }
        if again.is_none() && sim.count(&Line::Served(0)) == serves {
            again = Some(sim.turns(1));
        }
        if again.is_some_and(|again| sim.turns(1) >= again + 3) {
            sim.stop.store(true, Ordering::Release);
        }
    };
    let (over, held) = ran(&sim, &mut script);
    assert!(
        held.is_empty(),
        "no owner of these cases ends held: {held:?}"
    );
    let lines = sim.lines();
    let beside = (ended.unwrap_or(u32::MAX), again.unwrap_or(0));
    Played {
        sim,
        over,
        lines,
        asked,
        beside,
    }
}

fn sibling_served(played: &Played) {
    let Played {
        sim, lines, beside, ..
    } = played;
    assert_eq!(
        sim.began(1),
        1,
        "the sibling keeps its one incarnation: {lines:?}"
    );
    assert_eq!(
        sim.ranges[1].word.load(Ordering::Acquire),
        sim.stop.load(Ordering::Acquire),
        "the sibling's word is set by the process's stop alone"
    );
    assert!(
        beside.1 > beside.0,
        "the sibling served turns across the act and the restart: {beside:?}"
    );
    let gap = sim.gap(1);
    assert!(
        gap <= GAP,
        "the sibling serves without a gap above {GAP:?}: {gap:?}"
    );
}

#[test]
fn a_stopped_owner_ends_in_order_and_opens_warm_beside_a_serving_sibling() {
    let id =
        format!("{MODULE}::a_stopped_owner_ends_in_order_and_opens_warm_beside_a_serving_sibling");
    crate::exact_child::run(&id, DEADLINE, || {
        let played = played(&[], true, 2, 0);
        let lines = &played.lines;
        assert_eq!(played.over, Over::Requested, "{lines:?}");
        let told = position(lines, 0, |line| *line == Line::Told(0));
        let own = |wanted: fn(&Line) -> bool, from: usize| position(lines, from, wanted);
        let dropped = own(
            |line| matches!(line, Line::ClientDropped { owner: 0, .. }),
            told,
        );
        let returned = own(
            |line| matches!(line, Line::Returned { owner: 0, .. }),
            dropped,
        );
        let unplaced = own(
            |line| matches!(line, Line::Unplaced { owner: 0, .. }),
            returned,
        );
        let ended = own(
            |line| matches!(line, Line::Ended { owner: 0, .. }),
            unplaced,
        );
        let placed = own(|line| matches!(line, Line::Placed { owner: 0, .. }), ended);
        assert!(
            matches!(lines[dropped], Line::ClientDropped { storage, .. } if storage > 0),
            "the store client drops while the storage is mapped: {lines:?}"
        );
        let whole = Line::Returned {
            owner: 0,
            storage: 0,
            arena: 0,
            locked: true,
        };
        assert_eq!(
            lines[returned], whole,
            "the seat returns behind the storage's and the arena's last unmap, under the lock"
        );
        let unlocked = Line::Unplaced {
            owner: 0,
            locked: false,
        };
        assert_eq!(
            lines[unplaced], unlocked,
            "the place returns behind the lock"
        );
        let none = Kept::default();
        assert_eq!(
            ends(lines, 0)[0],
            (none, false, false, false, true),
            "{lines:?}"
        );
        let again = Line::Placed {
            owner: 0,
            kept: none,
        };
        assert_eq!(lines[placed], again, "the next start stands behind the end");
        let opened = opens(lines, 0);
        assert_eq!(opened.len(), 2, "{lines:?}");
        assert!(
            opened.iter().all(|(warm, _, hit)| *warm && *hit),
            "each incarnation opens warm and its client's GET completes: {opened:?}"
        );
        assert_eq!(
            opened[1].1,
            opened[0].1 + 1,
            "the second open bumps the record the first one left: {opened:?}"
        );
        sibling_served(&played);
        settled(&played.sim, lines);
    });
}

#[test]
fn a_panic_in_a_turn_and_one_ahead_of_the_incarnation_each_end_at_the_frame_and_the_range_serves_again()
 {
    let id = format!(
        "{MODULE}::a_panic_in_a_turn_and_one_ahead_of_the_incarnation_each_end_at_the_frame_and_the_range_serves_again"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        let room = 1 << 40;
        let turn = played(&[Act::StrikeInTurn(2)], false, 2, room);
        let early = played(&[Act::Serve, Act::StrikeBeforeIncarnate], true, 2, room);
        for (played, struck, unwinds) in [(&turn, 0, false), (&early, 1, true)] {
            let lines = &played.lines;
            assert_eq!(played.over, Over::Requested, "{lines:?}");
            let ended = ends(lines, 0);
            let (kept, unwound, noted, unproven, _) = ended[struck];
            assert!(
                unwound == unwinds && noted && !unproven,
                "the struck tenure ends at the frame with its note and the holder's proof: {lines:?}"
            );
            let carried = ended[..=struck]
                .iter()
                .fold(Kept::default(), |sum, end| Kept {
                    storage: sum.storage + end.0.storage,
                    arena: sum.arena + end.0.arena,
                });
            let entered = |line: &Line| match line {
                Line::Placed { owner: 0, kept } => Some(*kept),
                _ => None,
            };
            let entered: Vec<Kept> = lines.iter().filter_map(entered).collect();
            assert_eq!(
                entered[struck + 1],
                carried,
                "the next start enters with the {kept:?} the struck end kept: {lines:?}"
            );
            assert_eq!(played.sim.count(&Line::Served(0)), 2, "{lines:?}");
            sibling_served(played);
            settled(&played.sim, lines);
        }
    });
}

#[test]
fn a_silent_owner_is_asked_at_the_restart_grace_ends_by_its_word_and_serves_again() {
    let id = format!(
        "{MODULE}::a_silent_owner_is_asked_at_the_restart_grace_ends_by_its_word_and_serves_again"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        let played = played(&[Act::SilentFromTurn(2)], false, 2, 0);
        let lines = &played.lines;
        assert_eq!(played.over, Over::Requested, "{lines:?}");
        let (reported, asked) = played.asked.expect("the loop sets the silent owner's word");
        let grace = crate::host::agent::RESTART_GRACE_US;
        assert!(
            (grace..=grace + 5 * STEP_US).contains(&(asked - reported)),
            "the word is set one restart grace behind the last status: {} us",
            asked - reported
        );
        assert_eq!(
            ends(lines, 0)[0],
            (Kept::default(), false, false, false, true),
            "the asked owner ends whole: {lines:?}"
        );
        assert_eq!(played.sim.count(&Line::Served(0)), 2, "{lines:?}");
        sibling_served(&played);
        settled(&played.sim, lines);
    });
}

#[test]
fn a_refused_finalize_keeps_its_bytes_counted_and_a_full_table_ends_the_process_by_plan() {
    let id = format!(
        "{MODULE}::a_refused_finalize_keeps_its_bytes_counted_and_a_full_table_ends_the_process_by_plan"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        let sim = Sim::new(1 << 40);
        sim.act(0, &[Act::LeakReader, Act::LeakReader]);
        let mut told = 0;
        let mut script = || {
            let served = sim.count(&Line::Served(0));
            let clear = !sim.ranges[0].word.load(Ordering::Acquire);
            if told < 2 && served == told + 1 && clear && sim.turns(1) >= 3 {
                told += 1;
                sim.ranges[0].word.store(true, Ordering::Release);
            }
            if !ends(&sim.lines(), 0).is_empty() {
                sim.room.store(0, Ordering::Release);
            }
        };
        let (over, held) = ran(&sim, &mut script);
        assert!(held.is_empty(), "{held:?}");
        let lines = sim.lines();
        assert_eq!(
            over,
            Over::Full,
            "the second end's bytes find no room: {lines:?}"
        );
        let ended = ends(&lines, 0);
        let held = ended[0].0;
        assert!(
            held.storage > 0 && held.arena == 0,
            "a refused finalize keeps the storage and returns the arena: {lines:?}"
        );
        let kept = (held, false, false, false, true);
        assert_eq!(ended, [kept, kept], "{lines:?}");
        let entered = |line: &Line| match line {
            Line::Placed { owner: 0, kept } => Some(*kept),
            _ => None,
        };
        let entered: Vec<Kept> = lines.iter().filter_map(entered).collect();
        assert_eq!(
            entered,
            [Kept::default(), held],
            "the second start enters with the first end's bytes: {lines:?}"
        );
        assert_eq!(
            ends(&lines, 1),
            [(Kept::default(), false, false, false, true)],
            "the sibling ends whole at the process's planned end: {lines:?}"
        );
        settled(&sim, &lines);
    });
}

#[test]
fn an_end_whose_registration_still_counts_a_device_keeps_its_arena_and_its_owner_starts_no_more() {
    let id = format!(
        "{MODULE}::an_end_whose_registration_still_counts_a_device_keeps_its_arena_and_its_owner_starts_no_more"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        for act in [Act::LoseLease, Act::LosePort, Act::LosePortAlone] {
            let sim = Sim::new(1 << 40);
            sim.act(0, &[act]);
            let (mut told, mut ended) = (None, None);
            let (mut asked, mut beside) = (false, None);
            let mut script = || {
                let now = sim.now();
                if told.is_none() && sim.turns(0) >= 3 && sim.turns(1) >= 3 {
                    told = Some(Instant::now());
                    sim.ranges[0].word.store(true, Ordering::Release);
                }
                if ended.is_none() && sim.ranges[0].ends.load(Ordering::Acquire) > 0 {
                    let took = told.map(|told| told.elapsed());
                    ended = Some((now, sim.turns(1), took));
                }
                if !asked && ended.is_some_and(|(_, turns, _)| sim.turns(1) > turns + 10) {
                    asked = true;
                    sim.ranges[1].word.store(true, Ordering::Release);
                }
                if beside.is_none() && sim.ranges[1].ends.load(Ordering::Acquire) > 0 {
                    beside = Some(now);
                }
                if beside.is_some_and(|at| now >= at + 10 * BACKOFF_US) {
                    sim.stop.store(true, Ordering::Release);
                }
            };
            let (over, held) = ran(&sim, &mut script);
            let siblings = if act == Act::LoseLease { 2 } else { 1 };
            let lines = sim.lines();
            let ends_as = match act {
                Act::LoseLease => Over::Requested,
                _ => Over::Done,
            };
            assert_eq!(
                (over, held),
                (ends_as, vec![0]),
                "{act:?}: the loop names the owner, and behind a lost port it returns once both owners ended: {lines:?}"
            );
            let (kept, unwound, noted, unproven, undone) = ends(&lines, 0)[0];
            assert!(
                kept.storage == 0 && kept.arena > 0,
                "{act:?}: the storage is finalized and the arena stays registered and mapped: {lines:?}"
            );
            assert_eq!(
                sim.live(),
                kept.arena,
                "{act:?}: a thread that the owner left behind can still read the arena: {lines:?}"
            );
            assert_eq!(
                (unwound, noted, unproven, undone),
                (false, false, true, false),
                "{act:?}: the end reads unproven and its undo refused: {lines:?}"
            );
            assert_eq!(
                (sim.began(0), sim.began(1)),
                (1, siblings),
                "{act:?}: ten backoffs behind the sibling's end the owner has not started again, and the sibling has where no port is lost: {lines:?}"
            );
            let took = ended.and_then(|(.., took)| took);
            assert!(
                took.is_some_and(|took| took < Duration::from_secs(10)),
                "{act:?}: the end waits its twenty seconds for no proof that the holder has none of: {took:?}"
            );
            let beside = ended.map(|(_, turns, _)| turns);
            assert!(
                beside.is_some_and(|turns| sim.turns(1) > turns + 10),
                "{act:?}: the sibling serves on: {beside:?} to {}",
                sim.turns(1)
            );
            settled(&sim, &lines);
        }
    });
}

#[test]
fn a_proven_stop_with_no_undo_keeps_its_arena_counted_and_the_next_start_enters_with_it() {
    let id = format!(
        "{MODULE}::a_proven_stop_with_no_undo_keeps_its_arena_counted_and_the_next_start_enters_with_it"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        let played = played(&[Act::LoseWatchdog], true, 2, 1 << 40);
        let lines = &played.lines;
        assert_eq!(played.over, Over::Requested, "{lines:?}");
        let refused = Line::Refused {
            owner: 0,
            step: Step::Watchdog,
        };
        assert_eq!(played.sim.count(&refused), 1, "{lines:?}");
        let (kept, unwound, noted, unproven, _) = ends(lines, 0)[0];
        assert!(
            kept.storage == 0 && kept.arena > 0,
            "the storage is finalized and the arena stays registered and mapped: {lines:?}"
        );
        assert_eq!(
            (unwound, noted, unproven),
            (false, false, false),
            "each leased device proved its stop: {lines:?}"
        );
        let entered = |line: &Line| match line {
            Line::Placed { owner: 0, kept } => Some(*kept),
            _ => None,
        };
        let entered: Vec<Kept> = lines.iter().filter_map(entered).collect();
        assert_eq!(
            entered,
            [Kept::default(), kept],
            "the next start enters with the arena's bytes: {lines:?}"
        );
        assert_eq!(played.sim.count(&Line::Served(0)), 2, "{lines:?}");
        sibling_served(&played);
        settled(&played.sim, lines);
    });
}

#[test]
fn a_start_that_a_part_refuses_runs_the_end_from_that_part_and_the_range_starts_again() {
    let id = format!(
        "{MODULE}::a_start_that_a_part_refuses_runs_the_end_from_that_part_and_the_range_starts_again"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        let steps = [
            Step::Place,
            Step::Lock,
            Step::Storage,
            Step::Arena,
            Step::Registration,
        ];
        let acts = steps.map(Act::Refuse);
        let played = played(&acts, false, 1, 0);
        let lines = &played.lines;
        assert_eq!(played.over, Over::Requested, "{lines:?}");
        let refused = |line: &Line| match line {
            Line::Refused { owner: 0, step } => Some(*step),
            _ => None,
        };
        let refused: Vec<Step> = lines.iter().filter_map(refused).collect();
        assert_eq!(refused, steps, "{lines:?}");
        let whole = (Kept::default(), false, false, false, true);
        assert_eq!(
            ends(lines, 0)[..steps.len()],
            [whole; 5],
            "each refused start ends with nothing mapped: {lines:?}"
        );
        let placed = Line::Placed {
            owner: 0,
            kept: Kept::default(),
        };
        assert_eq!(
            played.sim.count(&placed),
            steps.len(),
            "a start refused at its place takes none: {lines:?}"
        );
        assert_eq!(played.sim.count(&Line::Served(0)), 1, "{lines:?}");
        settled(&played.sim, lines);
    });
}

/// The second range of a drive that was split otherwise before holds the roots of the earlier layout. Its owner's
/// first start is refused by its format ahead of the first serving turn. An owner that took the process's end with it
/// would end a neighbour whose range is sound.
#[test]
fn an_owner_whose_range_holds_another_split_s_roots_ends_ahead_of_live_and_its_sibling_serves_on() {
    let id = format!(
        "{MODULE}::an_owner_whose_range_holds_another_split_s_roots_ends_ahead_of_live_and_its_sibling_serves_on"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        let sim = Sim::new(0);
        sim.act(1, &[Act::OtherSplit]);
        let mut from = None;
        let mut script = || {
            if from.is_none() && sim.ranges[1].ends.load(Ordering::Acquire) > 0 {
                from = Some(sim.turns(0));
            }
            if from.is_some_and(|from| sim.turns(0) >= from + 3) {
                sim.stop.store(true, Ordering::Release);
            }
        };
        let (over, held) = ran(&sim, &mut script);
        let lines = sim.lines();
        assert_eq!((over, held), (Over::Requested, Vec::new()), "{lines:?}");
        let refused = Line::Unserved {
            owner: 1,
            open: "Refused(Fresh(Activation(Held(Roots(FormatMismatch)))))".to_owned(),
        };
        let short = position(&lines, 0, |line| *line == refused);
        let ended =
            |of| move |line: &Line| matches!(line, Line::Ended { owner, .. } if *owner == of);
        let own = position(&lines, short, ended(1));
        let sibling = position(&lines, 0, ended(0));
        assert!(
            own < sibling,
            "the sibling serves on behind the refused owner's end: {lines:?}"
        );
        assert_eq!(sim.count(&Line::Served(1)), 0, "{lines:?}");
        let (began, unsettled) = (sim.began(0), opens(&lines, 0).len());
        assert_eq!(
            (began, unsettled),
            (1, 1),
            "one incarnation, to the process's stop: {lines:?}"
        );
        settled(&sim, &lines);
    });
}

#[test]
fn a_panic_of_a_maker_leaves_the_frame_and_the_loop_ends_the_sibling_by_its_word() {
    let id = format!(
        "{MODULE}::a_panic_of_a_maker_leaves_the_frame_and_the_loop_ends_the_sibling_by_its_word"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        let sim = Sim::new(0);
        sim.act(1, &[Act::StrikeInRegister]);
        let run = || ran(&sim, &mut || {});
        let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_err();
        let text = payload.downcast_ref::<String>().cloned();
        assert_eq!(
            text.as_deref(),
            Some("planted in a maker of owner 1"),
            "the maker's panic leaves the loop"
        );
        let lines = sim.lines();
        assert_eq!(
            ends(&lines, 0),
            [(Kept::default(), false, false, false, true)],
            "the sibling ends whole by its word: {lines:?}"
        );
        assert!(ends(&lines, 1).is_empty(), "{lines:?}");
        assert!(
            sim.ranges[0].word.load(Ordering::Acquire),
            "the loop's unwind sets every owner's word"
        );
    });
}

fn threads() -> usize {
    let tasks = std::fs::read_dir("/proc/self/task").expect("the process's tasks");
    tasks.count()
}

#[test]
fn twenty_rounds_of_a_stop_and_a_start_leave_threads_mappings_and_locks_at_their_start() {
    const ROUNDS: usize = 20;
    let id = format!(
        "{MODULE}::twenty_rounds_of_a_stop_and_a_start_leave_threads_mappings_and_locks_at_their_start"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        let sim = Sim::new(0);
        let before = threads();
        let mut told = 0;
        let mut script = || {
            let served = sim.count(&Line::Served(0));
            let clear = !sim.ranges[0].word.load(Ordering::Acquire);
            if told < ROUNDS && served == told + 1 && clear && sim.turns(1) >= 3 {
                told += 1;
                sim.ranges[0].word.store(true, Ordering::Release);
            }
            if told == ROUNDS && served == ROUNDS + 1 {
                sim.stop.store(true, Ordering::Release);
            }
        };
        let (over, held) = ran(&sim, &mut script);
        assert!(held.is_empty(), "{held:?}");
        let lines = sim.lines();
        assert_eq!(over, Over::Requested, "{lines:?}");
        assert_eq!(threads(), before, "every thread of the rounds is joined");
        let whole = (Kept::default(), false, false, false, true);
        let ended = ends(&lines, 0);
        assert_eq!(ended.len(), ROUNDS + 1, "{lines:?}");
        assert!(ended.iter().all(|end| *end == whole), "{ended:?}");
        let opened = opens(&lines, 0);
        assert!(
            opened.iter().all(|(warm, _, hit)| *warm && *hit),
            "each round opens warm and its client's GET completes: {opened:?}"
        );
        let attempts: Vec<u32> = opened.iter().map(|(_, attempts, _)| *attempts).collect();
        assert!(
            attempts.windows(2).all(|pair| pair[1] == pair[0] + 1),
            "each round opens on the record the round before it left: {attempts:?}"
        );
        assert_eq!(sim.began(1), 1, "the sibling keeps its one incarnation");
        let gap = sim.gap(1);
        assert!(gap <= GAP, "the sibling's longest gap: {gap:?}");
        settled(&sim, &lines);
    });
}

/// `Sim::park` with no loop. The first `park` takes no step, since range 1 has read nothing, and it leaves range
/// 0's read in place: the second `park` steps on the two reads of 0. Behind that step a read of 0 counts no more:
/// a `park` takes no step with no new read, nor on range 0's read of the new value alone, and steps once more
/// when range 1 has read that value too. A `park` that lets the clock run one step ahead of a range's last read
/// passes the first step and fails the `park` behind it.
#[test]
fn the_clock_steps_once_every_lent_range_read_its_value_whatever_parks_stood_between_the_reads() {
    let sim = Sim::new(0);
    let now = || sim.now();
    let mut holder = Holder(&sim);
    let _seats = [holder.lend(0), holder.lend(1)];
    sim.read(0);
    sim.park();
    assert_eq!(now(), 0, "range 1 has yet to read the clock");
    sim.read(1);
    sim.park();
    assert_eq!(
        now(),
        STEP_US,
        "each range read 0, with a park between the two reads"
    );
    sim.park();
    assert_eq!(now(), STEP_US, "no range has read the new value");
    sim.read(0);
    sim.park();
    assert_eq!(now(), STEP_US, "range 1 has yet to read the new value");
    sim.read(1);
    sim.park();
    assert_eq!(
        now(),
        2 * STEP_US,
        "each range read the new value, with a park between the two reads"
    );
}

/// The clock stands from a range's end to the loop's join: a step lands ahead of the end or behind the join, and
/// the end that a script reads is the end that the clock reads. A `park` reads the ranges and then steps, and an
/// end that was told between the two would stand ahead of that step. The case pauses a `park` there, behind its
/// reading, and ends range 0 in the pause: on its own thread where the lock that an end takes is free, and on a
/// second thread where the `park` holds it, in which case the pause waits until that thread stands at the lock
/// or has returned. A script reads the end by two signs, the count of the range's ends and the `Ended` line of
/// its owner, and the case reads each by itself. The `park` holds its lock through its step, and `Rig::ended`
/// logs and counts under that lock, so in the pause neither sign stands. A `park` that lets the lock go between
/// its reading and its step, a `Rig::ended` that counts the end ahead of the lock, and one that logs the line
/// ahead of it each show the pause a sign of an end, and the step lands behind that end. Behind the return of
/// the thread that ends, the count reads 1 and the log holds one such line, while the seat of the range is
/// still out. A `Rig::ended` that tells one sign and not the other fails there, as one does that counts an end
/// only once the range's seat is back. The next `park` then leaves the clock where that step put it. The case's
/// own thread calls `Rig::place`, so the thread of the range's body lives to the case's end.
#[test]
fn no_step_of_a_park_lands_behind_the_end_of_a_range_that_its_reading_found_at_work() {
    let sim = Sim::new(0);
    let rig = Rig(&sim);
    let _seat = Holder(&sim).lend(0);
    drop(owner_body::Owner::place(&rig, 0, Kept::default()));
    sim.read(0);
    // What a script reads of range 0's end: the count of its ends, and how many `Ended` lines of owner 0 stand.
    let signs = || {
        let ended = |line: &&Line| matches!(line, Line::Ended { owner: 0, .. });
        let lines = sim.lines().iter().filter(ended).count();
        (sim.ranges[0].ends.load(Ordering::Acquire), lines)
    };
    let paused = std::thread::scope(|scope| {
        let mut paused = None;
        sim.park_pausing(&mut |at| {
            if at != Paused::Decided {
                return;
            }
            if sim.runs.held() {
                let ending = scope.spawn(|| {
                    owner_body::Owner::ended(&Rig(&sim), 0, End::default());
                });
                let began = Instant::now();
                while sim.runs.waits() == 0 && !ending.is_finished() {
                    let stands = began.elapsed() > Duration::from_secs(120);
                    assert!(!stands, "the case stands still");
                    std::thread::yield_now();
                }
            } else {
                owner_body::Owner::ended(&rig, 0, End::default());
            }
            paused = Some(signs());
        });
        paused
    });
    assert_eq!(
        paused,
        Some((0, 0)),
        "the park paused behind its reading, and ahead of its step neither sign of the end stands"
    );
    assert_eq!(
        sim.now(),
        STEP_US,
        "premise: the reading found range 0 at work with the clock's value read, so the park stepped"
    );
    assert_eq!(
        signs(),
        (1, 1),
        "behind the return of the thread that ends, with the range's seat still out, the end is counted once \
         and logged once"
    );
    sim.park();
    assert_eq!(
        sim.now(),
        STEP_US,
        "the clock stands from the end that a script reads: no step lands behind it"
    );
}

/// `Sim::park` answers for its step under the hold that steps, by nothing that it read ahead of that hold. The
/// case ends range 0 where the `park` pauses ahead of its hold, with the lock of the ranges' running free: the
/// reading under the hold finds the end, whose body's thread lives, and the clock stands. A `park` that reads
/// the ranges ahead of its hold and answers under it by what it read there found range 0 at work with the
/// clock's value read, and steps behind the end. The case's own thread calls `Rig::place`, so the thread of the
/// range's body lives to the case's end.
#[test]
fn a_park_answers_for_its_step_under_its_hold_and_by_no_reading_ahead_of_it() {
    let sim = Sim::new(0);
    let rig = Rig(&sim);
    let _seat = Holder(&sim).lend(0);
    drop(owner_body::Owner::place(&rig, 0, Kept::default()));
    sim.read(0);
    let free = Cell::new(None);
    sim.park_pausing(&mut |at| {
        if at == Paused::Ahead {
            free.set(Some(!sim.runs.held()));
            owner_body::Owner::ended(&rig, 0, End::default());
        }
    });
    assert_eq!(
        free.get(),
        Some(true),
        "premise: the park paused ahead of its hold, with the lock of the ranges' running free"
    );
    assert_eq!(
        sim.now(),
        0,
        "the end stood ahead of the park's hold, so the clock stands behind it"
    );
}

/// Holds the thread of a range's body in `Rig::ended` from [`Stays::hold`] to the drop, which lets the thread go
/// on every road out of the holder's scope, a failure that unwinds through it among them.
struct Stays<'s>(&'s Range);

impl<'s> Stays<'s> {
    fn hold(range: &'s Range) -> Self {
        range.stays.store(true, Ordering::Release);
        Self(range)
    }
}

impl Drop for Stays<'_> {
    fn drop(&mut self) {
        self.0.stays.store(false, Ordering::Release);
    }
}

/// A range that ended holds the clock while the thread of its body lives, whatever it read before its end, and
/// once more at the `park` that first reads that thread's end: the turn of the loop behind that `park` joins the
/// thread, and the `park` behind that turn steps. The body's thread stands in `Rig::ended` until the case has
/// parked beside it, and the case lets it go on every road out of the scope of that thread: a failure there
/// ends the case and leaves no thread standing. The case waits 120 s of the wall clock at the longest for the
/// range's end. A fixture that lets a range leave the clock's count at its end fails the first `park`, and
/// one that steps at the first reading of the thread's end fails the second.
#[test]
fn an_ended_range_holds_the_clock_while_its_body_s_thread_lives_and_for_one_park_behind_its_end() {
    let sim = Sim::new(0);
    let now = || sim.now();
    let _seat = Holder(&sim).lend(0);
    let beside = std::thread::scope(|scope| {
        let stays = Stays::hold(&sim.ranges[0]);
        let body = scope.spawn(|| {
            let rig = Rig(&sim);
            drop(owner_body::Owner::place(&rig, 0, Kept::default()));
            sim.read(0);
            owner_body::Owner::ended(&rig, 0, End::default());
        });
        let began = Instant::now();
        while sim.runs.hold()[0] {
            let stands = began.elapsed() > Duration::from_secs(120);
            assert!(!stands, "the case stands still: range 0 has not ended");
            std::thread::yield_now();
        }
        sim.park();
        let beside = now();
        drop(stays);
        body.join().expect("the body's thread");
        beside
    });
    assert_eq!(
        beside, 0,
        "the range read 0 and ended, and the thread of its body lived at the park"
    );
    sim.park();
    assert_eq!(
        now(),
        0,
        "the loop joins the thread in its turn behind the park that first reads the thread's end"
    );
    sim.park();
    assert_eq!(
        now(),
        STEP_US,
        "a turn of the loop stood behind the thread's end"
    );
}

/// The premise of that hold, on the toolchain that builds the case: a scoped thread reads finished, which is what
/// the loop asks before it joins, ahead of the drop of the thread's locals, where its body returns and where it
/// unwinds. The local's drop tells the case that it began and waits for the case's answer, and the case reads
/// the thread between the two. The case then reads the join itself on each row: the row of the return takes a
/// return and no unwind, whatever the unwind carried, and the row of the unwind takes the case's own payload
/// and no other.
#[test]
fn a_scoped_thread_reads_finished_ahead_of_the_drop_of_its_locals() {
    struct Waits(Sender<()>, Receiver<()>);

    impl Drop for Waits {
        fn drop(&mut self) {
            let _ = self.0.send(());
            let _ = self.1.recv();
        }
    }

    thread_local! {
        static LOCAL: RefCell<Option<Waits>> = const { RefCell::new(None) };
    }

    for unwinds in [false, true] {
        let (drops, dropping) = mpsc::channel();
        let (goes, waits) = mpsc::channel();
        std::thread::scope(|scope| {
            let thread = scope.spawn(move || {
                LOCAL.set(Some(Waits(drops, waits)));
                if unwinds {
                    std::panic::resume_unwind(Box::new("a body"));
                }
            });
            let dropped = dropping.recv();
            dropped.expect("the thread's local drops at the thread's end");
            let finished = thread.is_finished();
            goes.send(())
                .expect("the local's drop waits for this answer");
            assert!(
                finished,
                "the thread's result is released ahead of its locals: unwinds {unwinds}"
            );
            let ended = thread.join();
            let ended = ended.map_err(|body| body.downcast_ref::<&str>().copied());
            let expected = if unwinds { Err(Some("a body")) } else { Ok(()) };
            assert_eq!(
                ended, expected,
                "the thread returns where the case had it return, and unwinds by the case's payload alone: \
                 unwinds {unwinds}"
            );
        });
    }
}

/// The loop can send an owner's proof in a turn that no park follows: the join of another owner, whose body
/// unwound, unwinds the loop in that turn. The body holds the loop's own receiver of `Start::proof`, so the proof
/// reaches its teardown with no act of the fixture. Owner 0's second tenure unwinds ahead of its incarnation and
/// leaves its lease once the loop has started owner 1 again, and that start of owner 1 unwinds past its frame.
/// The script holds the loop in the park behind that start until the lease is left and owner 1's thread has
/// ended, so the loop's next turn sends the proof and joins owner 1. A fixture that hands a body its proofs in
/// `park` leaves owner 0 to wait out its patience, and its end reads unproven.
#[test]
fn a_proof_that_the_loop_sent_in_the_turn_that_unwound_it_reaches_the_owner_s_teardown() {
    let id = format!(
        "{MODULE}::a_proof_that_the_loop_sent_in_the_turn_that_unwound_it_reaches_the_owner_s_teardown"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        let sim = Sim::new(1 << 40);
        sim.act(0, &[Act::Serve, Act::StrikeBesideStart(2)]);
        sim.act(1, &[Act::Serve, Act::StrikeInRegister]);
        let (mut told, mut held) = ([false; OWNERS], false);
        let mut script = || {
            let lent = |owner: usize| sim.ranges[owner].tenures.load(Ordering::Acquire);
            if !told[0] && sim.turns(0) >= 3 && sim.turns(1) >= 3 {
                told[0] = true;
                sim.ranges[0].word.store(true, Ordering::Release);
            }
            if !told[1] && lent(0) == 2 {
                told[1] = true;
                sim.ranges[1].word.store(true, Ordering::Release);
            }
            if lent(1) < 2 || std::mem::replace(&mut held, true) {
                return;
            }
            let began = Instant::now();
            let left = || sim.ranges[0].left.lock().unwrap().is_some();
            let ended = || {
                let thread = sim.ranges[1].thread.lock().unwrap();
                thread
                    .as_ref()
                    .is_some_and(|lives| lives.strong_count() == 0)
            };
            while !left() || !ended() {
                let stands = began.elapsed() > Duration::from_secs(120);
                assert!(!stands, "the case stands still: {:?}", sim.lines());
                std::thread::yield_now();
            }
        };
        let run = || ran(&sim, &mut script);
        let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_err();
        let text = payload.downcast_ref::<String>().cloned();
        assert_eq!(
            text.as_deref(),
            Some("planted in a maker of owner 1"),
            "premise: owner 1's end unwinds the loop"
        );
        let lines = sim.lines();
        let ended = ends(&lines, 0);
        assert_eq!(ended.len(), 2, "{lines:?}");
        let (_, unwound, noted, unproven, _) = ended[1];
        assert!(
            unwound && noted,
            "premise: owner 0's second tenure unwound: {lines:?}"
        );
        assert!(
            !unproven,
            "the proof that the loop sent in its last turn reaches the teardown of owner 0: {lines:?}"
        );
    });
}

impl Sim {
    fn held_serial(&self) {
        if self.serial.try_lock().is_ok() {
            self.unserial.fetch_add(1, Ordering::AcqRel);
        }
    }
}

#[path = "incarnation_range_tenure_tests.rs"]
mod range_tenure;
