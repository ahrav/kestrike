use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use super::*;
use crate::failover::records::VolumeId;
use crate::failover::report::{Phase, RecordedRole};
use crate::host::gone::Named;
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Terms};
use crate::native::{DeviceLease, Environment, RangeTenure, registration_tests};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};

const S: u64 = 1_000_000;
const STEP_US: u64 = S / 10;
const OWNERS: usize = 3;
/// What `Stage::read` holds for an owner that has read no value of the clock since the lend of its seat. The
/// clock begins at 0 and steps by `STEP_US`, so every value it takes differs from this one.
const UNREAD: u64 = u64::MAX;
/// How long of the wall clock `ran_naming` gives one run of the loop.
const GIVES_UP: Duration = Duration::from_secs(240);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Line {
    Silent(usize),
    Began {
        owner: usize,
        entry: Option<u64>,
        ended: Option<Ended>,
    },
    Seated(usize),
    Served(usize),
    Told(usize),
    Cleaned(usize),
    AskedAll,
    Closed,
    /// The holder's turn read the drive as stopped, which it logs once.
    Stopped,
}

/// When an owner left through `Stage::leave_to_join`, by the stage's wall clock, and the `Start::proof` it left
/// with.
type Left = (Instant, Receiver<DeviceStopped>);

/// The clock of a fixture of the owners' loop, beside the state that its step reads.
pub(crate) mod clocked {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Mutex, MutexGuard, TryLockError};

    /// A clock and, under one lock, the state that decides its step. Any thread reads the clock. Its one writer is
    /// [`Clocked::park`], which takes the lock, asks its caller under that hold whether the clock steps, pauses
    /// and steps, so the hold that decides is the hold that steps, and the pause stands between the two under it.
    /// A fixture is given no step: a hold that it takes itself ([`Clocked::hold`]) reads and writes the state and
    /// has no hand on the clock, so no second hold steps by what an older one saw. The form does not keep the
    /// answer itself: it is the caller's, and a caller can answer by what it read ahead of the call. `park` pauses
    /// ahead of its hold as well, with the lock free, so a case changes the state there, and an answer that is
    /// older than the hold shows as a step behind that change.
    #[derive(Default)]
    pub(crate) struct Clocked<T> {
        now: AtomicU64,
        state: Mutex<T>,
        waits: AtomicUsize,
    }

    /// Where [`Clocked::park`] pauses.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Paused {
        /// Ahead of the hold, with the lock free of this `park`.
        Ahead,
        /// Under the hold, between the caller's answer and the step.
        Decided,
    }

    impl<T> Clocked<T> {
        pub(crate) fn now(&self) -> u64 {
            self.now.load(Ordering::Acquire)
        }

        /// Takes the lock. The caller counts among [`waits`](Self::waits) from this call to its hold.
        pub(crate) fn hold(&self) -> MutexGuard<'_, T> {
            self.waits.fetch_add(1, Ordering::AcqRel);
            let state = self.state.lock();
            self.waits.fetch_sub(1, Ordering::AcqRel);
            state.unwrap()
        }

        /// Whether a thread holds the lock.
        pub(crate) fn held(&self) -> bool {
            matches!(self.state.try_lock(), Err(TryLockError::WouldBlock))
        }

        /// How many threads stand in [`hold`](Self::hold) and have yet to take the lock.
        pub(crate) fn waits(&self) -> usize {
            self.waits.load(Ordering::Acquire)
        }

        /// Steps the clock by `by` where `steps` says so, as one act under one hold: `park` pauses ahead of the
        /// hold, takes the lock, gives `steps` the state and the clock's value as they stand under that hold,
        /// pauses again, steps, and lets the lock go behind the step.
        pub(crate) fn park(
            &self,
            by: u64,
            pause: &mut dyn FnMut(Paused),
            steps: impl FnOnce(&T, u64) -> bool,
        ) {
            pause(Paused::Ahead);
            let state = self.hold();
            let steps = steps(&state, self.now());
            pause(Paused::Decided);
            if steps {
                self.now.fetch_add(by, Ordering::AcqRel);
            }
            drop(state);
        }
    }
}

use clocked::{Clocked, Paused};

/// `park` advances the clock by `STEP_US` when it finds no owner behind. An owner that runs is behind while the
/// value it read last is not the clock's: `read` keeps that value, and `UNREAD` from the lend of the owner's seat
/// to its first read. `park` leaves every read in place, so the reads of one value count until the clock steps,
/// whatever parks stood between them, and a step puts every owner that runs behind. An owner that left through
/// `leave_to_join` is behind from that call until the loop has joined its thread, whatever it read before it left:
/// the clock is the loop's time, and the loop reads a thread that has yet to return as an owner that runs. The
/// clock stands from that leave to that join: `park` reads the owners and steps under one hold of the lock of
/// `ends`, and `leave_to_join` publishes under that lock, so a step lands ahead of a leave or behind its join.
/// The reading, the pause of a case and the step are one act of that lock (`clocked::Clocked::park`), and the
/// stage has no other writer of its clock and no step of its own to make.
/// The stage takes `ends` ahead of `lines`, of an owner's `last` and of `set`, and holds no lock where it takes
/// `ends`.
/// An owner that was lent and whose thread never reads the clock holds it for good, so `park` fails where an
/// owner that runs has not read the clock for 120 s of the wall clock, as `until` fails a body that stands still.
/// The stage keeps the time of an owner's last read apart from the value that it read: the 120 s run from that
/// read, and from the lend of the seat where the owner has read nothing since, whatever the read still counts
/// for. A `park` takes the wall clock once, ahead of its copies of the owners' reads and leaves, and holds each
/// of them against that one time: a read or a leave that came behind it has no age.
#[derive(Default)]
pub(crate) struct Stage {
    pub(crate) lines: Mutex<Vec<(u64, Line)>>,
    runs: [AtomicBool; OWNERS],
    read: [AtomicU64; OWNERS],
    lent: [AtomicBool; OWNERS],
    left: [Mutex<Option<(DeviceLease, RangeTenure)>>; OWNERS],
    tenures: [AtomicU64; OWNERS],
    closing: AtomicBool,
    /// A turn of the holder read every seat back while the drive closes, so its next such turn reads the drive as
    /// stopped.
    drained: AtomicBool,
    pub(crate) stop: AtomicBool,
    pub(crate) words: [AtomicBool; OWNERS],
    cells: [StatusCell; OWNERS],
    word: Mutex<Option<Ended>>,
    bare: AtomicBool,
    /// The stage's clock and, under its lock, each owner's leave through `leave_to_join`. A leave is published
    /// under this lock, and `park` reads the owners and steps under one hold of it.
    ends: Clocked<[Option<Left>; OWNERS]>,
    /// When the owner read the clock last, by the stage's wall clock, and when its seat was lent where it has
    /// read nothing since.
    last: [Mutex<Option<Instant>>; OWNERS],
    /// The wall time that a case set for the stage, which stands until the case sets the next one, and none
    /// where the stage reads the host's clock.
    set: Mutex<Option<Instant>>,
}

impl Stage {
    pub(crate) fn now(&self) -> u64 {
        self.ends.now()
    }

    /// The stage's wall clock: the time that a case set, and the host's clock where the case set none.
    fn wall(&self) -> Instant {
        let set = *self.set.lock().unwrap();
        set.unwrap_or_else(Instant::now)
    }

    /// Sets the stage's wall clock `by` later than it stands and holds it there, with no sleep of that length.
    /// From the first call on no time passes for the stage but what the case lets pass, however long the host
    /// keeps the case's thread from its processor.
    fn passes(&self, by: Duration) {
        let mut set = self.set.lock().unwrap();
        *set = Some(set.unwrap_or_else(Instant::now) + by);
    }

    pub(crate) fn log(&self, line: Line) {
        self.lines.lock().unwrap().push((self.now(), line));
    }

    /// Logs `line` and then, with the log still held, publishes what shows the line's event to the loop. A thread
    /// that acts on the publication logs behind `line`, and a reader of the log finds `line` with its publication
    /// made. `publish` runs under the log's lock, which `log`, `at`, `times` and `count` each take: it calls the
    /// pulse alone.
    fn log_ahead_of(&self, line: Line, publish: impl FnOnce()) {
        let mut lines = self.lines.lock().unwrap();
        lines.push((self.now(), line));
        publish();
    }

    pub(crate) fn at(&self, line: Line) -> Option<u64> {
        let lines = self.lines.lock().unwrap();
        let found = lines.iter().find(|(_, logged)| *logged == line);
        found.map(|(at, _)| *at)
    }

    fn times(&self, counted: impl Fn(&Line) -> bool) -> Vec<u64> {
        let lines = self.lines.lock().unwrap();
        let counted = lines.iter().filter(|(_, line)| counted(line));
        counted.map(|(at, _)| *at).collect()
    }

    pub(crate) fn count(&self, counted: impl Fn(&Line) -> bool) -> usize {
        let lines = self.lines.lock().unwrap();
        lines.iter().filter(|(_, line)| counted(line)).count()
    }

    /// Reads the clock for `owner` and returns the value that `park` counts the read for. The time of the read is
    /// kept beside that value.
    fn read(&self, owner: usize) -> u64 {
        let now = self.now();
        *self.last[owner].lock().unwrap() = Some(self.wall());
        self.read[owner].store(now, Ordering::Release);
        std::thread::yield_now();
        now
    }

    /// Leaves with no hold: the clock steps on while this owner's thread has yet to return.
    fn leave(&self, owner: usize) {
        self.runs[owner].store(false, Ordering::Release);
    }

    /// Leaves as `leave` does, with the `Start::proof` of the owner's incarnation. The loop drops that channel's
    /// sender where it joins the incarnation's thread, so `park` counts the owner as behind until `proof` reads
    /// disconnected, and fails where that takes more than 60 s. `park` takes each proof that the loop sends behind
    /// this call and drops it. `last` is the line that the owner logs with its leave: the line and the leave are
    /// one event for the clock, so the line's stamp is the loop's time at the join.
    pub(crate) fn leave_to_join(
        &self,
        owner: usize,
        proof: Receiver<DeviceStopped>,
        last: Option<Line>,
    ) {
        let mut ends = self.ends.hold();
        if let Some(last) = last {
            self.log(last);
        }
        ends[owner] = Some((self.wall(), proof));
        self.leave(owner);
    }

    /// How long before `at` an owner left through `leave_to_join`, while the loop has yet to join its thread:
    /// `end` is that owner's entry of `ends`, and `at` the one time of the wall clock that a `park` took. It
    /// takes every proof that stands queued before it reads the channel's end, so a queued proof hides no drop of
    /// the sender.
    fn unjoined(&self, end: &Option<Left>, at: Instant) -> Option<Duration> {
        let (left, proof) = end.as_ref()?;
        let emptied = std::iter::repeat_with(|| proof.try_recv()).find_map(Result::err);
        let joined = emptied == Some(TryRecvError::Disconnected);
        (!joined).then(|| at.saturating_duration_since(*left))
    }

    pub(crate) fn until(&self, owner: usize, done: impl Fn(u64) -> bool) {
        let began = Instant::now();
        while !done(self.read(owner)) {
            let stands = began.elapsed() > Duration::from_secs(120);
            assert!(!stands, "the case stands still");
        }
    }

    fn park(&self) {
        self.park_looking(&mut || self.wall(), &mut |_| {});
    }

    /// `park`, which takes its one time of the wall clock from `look`, and with `pause` called where
    /// `Clocked::park` pauses: ahead of the hold, and between the reading of the owners and the step.
    fn park_looking(&self, look: &mut dyn FnMut() -> Instant, pause: &mut dyn FnMut(Paused)) {
        self.ends.park(STEP_US, pause, |ends, now| {
            let at = look();
            let behind = |owner: &usize| {
                let runs = self.runs[*owner].load(Ordering::Acquire);
                let left = self.unjoined(&ends[*owner], at);
                let stands = left.is_some_and(|left| left > Duration::from_secs(60));
                assert!(
                    !stands,
                    "owner {owner} left 60 s ago and the loop has not joined its thread"
                );
                let works = left.is_none() && runs;
                let last = *self.last[*owner].lock().unwrap();
                let silent = last.filter(|_| works);
                let silent = silent.map(|last| at.saturating_duration_since(last));
                let stands = silent.is_some_and(|silent| silent > Duration::from_secs(120));
                assert!(
                    !stands,
                    "owner {owner} runs and has not read the clock for 120 s"
                );
                left.is_some() || (works && self.read[*owner].load(Ordering::Acquire) != now)
            };
            (0..OWNERS).filter(behind).count() == 0
        });
        std::thread::yield_now();
    }
}

struct Held<'t> {
    stage: &'t Stage,
    owners: usize,
    dies: bool,
}

pub(crate) struct Seat<'t> {
    stage: &'t Stage,
    range: usize,
    tenure: u64,
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        self.stage.lent[self.range].store(false, Ordering::Release);
    }
}

impl<'t> Holding for Held<'t> {
    type Seat = Seat<'t>;

    fn lend(&mut self, range: usize) -> Option<Seat<'t>> {
        let stage = self.stage;
        let closing = stage.closing.load(Ordering::Acquire);
        let free = !closing && !stage.lent[range].swap(true, Ordering::AcqRel);
        free.then(|| {
            stage.read[range].store(UNREAD, Ordering::Release);
            *stage.last[range].lock().unwrap() = Some(stage.wall());
            stage.runs[range].store(true, Ordering::Release);
            Seat {
                stage,
                range,
                tenure: stage.tenures[range].fetch_add(1, Ordering::AcqRel) + 1,
            }
        })
    }

    fn turn(&mut self, _: u64) -> Turn {
        let serve = [0, 1].map(|owner| self.stage.at(Line::Served(owner)).is_some());
        if self.dies && serve == [true; 2] {
            resume_unwind(Box::new("the holder"));
        }
        let lent = (0..self.owners).any(|range| self.stage.lent[range].load(Ordering::Acquire));
        match (self.stage.closing.load(Ordering::Acquire), lent) {
            (false, _) => Turn::Lending,
            (true, true) => Turn::Closing,
            // A drive takes a turn more to stop behind its last seat's return, and the loop turns on through it.
            (true, false) if !self.stage.drained.swap(true, Ordering::AcqRel) => Turn::Closing,
            (true, false) => {
                if self.stage.at(Line::Stopped).is_none() {
                    self.stage.log(Line::Stopped);
                }
                Turn::Stopped
            }
        }
    }

    fn turn_beside(&mut self, now_us: u64) -> Turn {
        self.turn(now_us)
    }

    fn waits(&self, range: usize) -> bool {
        range > 0 && self.stage.bare.load(Ordering::Acquire)
    }

    fn silent(&mut self, range: usize) {
        self.stage.log(Line::Silent(range));
    }

    fn close(&mut self, _: u64) {
        if !self.stage.closing.swap(true, Ordering::AcqRel) {
            self.stage.log(Line::Closed);
        }
    }

    fn ended_proof(&mut self, range: usize) -> Option<DeviceStopped> {
        let free = !self.stage.lent[range].load(Ordering::Acquire);
        let left = free.then(|| self.stage.left[range].lock().unwrap().take());
        (left.flatten()).map(|(lease, tenure)| lease.drained(tenure))
    }
}

struct Driver<'t> {
    seat: Seat<'t>,
    lease: Option<DeviceLease>,
}

impl Driver<'_> {
    fn tenure(&self) -> RangeTenure {
        RangeTenure {
            range: self.seat.range,
            tenure: self.seat.tenure,
        }
    }
}

impl Drop for Driver<'_> {
    fn drop(&mut self) {
        let left = self.lease.take().map(|lease| (lease, self.tenure()));
        if left.is_some() {
            *self.seat.stage.left[self.seat.range].lock().unwrap() = left;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Planned,
    Lost,
    Unwound,
    Left,
    Silent,
    Late,
    Waking,
}

#[derive(Debug, Clone, Copy)]
struct Part {
    way: Way,
    seat_us: u64,
    clean_us: Option<u64>,
    beside: bool,
}

const PLANNED: Part = Part {
    way: Way::Planned,
    seat_us: 0,
    clean_us: Some(0),
    beside: false,
};

pub(crate) fn status(incarnation: Incarnation, phase: Phase) -> Status {
    let tenure = (
        ShardGeneration::new(3).unwrap(),
        ActivatedEpoch::new(4).unwrap(),
    );
    let volume = VolumeId::new("vol-1").unwrap();
    Status {
        tenure: Some(tenure),
        ..Status::idle(Shard::new(1).unwrap(), volume, (1, incarnation), phase)
    }
}

fn frame(stage: &Stage, start: Start<'_, Seat<'_>, u64>, part: Part) -> Ending<u64> {
    let Start {
        owner,
        incarnation,
        ended,
        seat,
        entry,
        stop,
        pulse,
        proof,
        ..
    } = start;
    stage.runs[owner].store(true, Ordering::Release);
    stage.log(Line::Began {
        owner,
        entry,
        ended,
    });
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let from = stage.now();
    stage.until(owner, |now| now >= from + part.seat_us);
    stage.log_ahead_of(Line::Seated(owner), || pulse.seated());
    let mut driver = Driver { seat, lease: None };
    driver.lease = Some(registration.range_attached(driver.tenure()));
    let served = status(incarnation, Phase::Serving);
    stage.log_ahead_of(Line::Served(owner), || pulse.status(&served));
    if part.beside {
        stage.until(owner, |_| stage.at(Line::Served(1)).is_some());
        // The loop starts the sibling behind its sample of this owner's count of statuses, so this status stands
        // behind that sample, and the loop's join reads an incarnation that published.
        pulse.status(&served);
    }
    if part.way == Way::Left {
        stage.leave_to_join(owner, proof, None);
        resume_unwind(Box::new("an owner"));
    }
    let closes = || stage.closing.load(Ordering::Acquire) || stage.stop.load(Ordering::Acquire);
    let ran = catch_unwind(AssertUnwindSafe(|| {
        let mut driver = driver;
        match part.way {
            Way::Planned => stage.until(owner, |_| {
                pulse.status(&served);
                stop.load(Ordering::Acquire)
            }),
            Way::Silent => stage.until(owner, |_| closes()),
            Way::Late | Way::Waking => {
                stage.until(owner, |_| stop.load(Ordering::Acquire));
                pulse.status(&served);
                if part.way == Way::Late {
                    stage.until(owner, |_| {
                        pulse.status(&served);
                        closes()
                    });
                }
            }
            Way::Lost | Way::Left => {}
            Way::Unwound => resume_unwind(Box::new("an incarnation")),
        }
        let tenure = driver.tenure();
        driver.lease.take().map(|lease| lease.drained(tenure))
    }));
    if part.way == Way::Planned {
        stage.log(Line::Told(owner));
    }
    let (label, planned, proved) = match ran {
        Ok(proved) if part.way == Way::Lost => (Ended::Deposed, false, proved),
        Ok(proved) => (Ended::Stopped, true, proved),
        Err(_) => (Ended::Rerun, false, proof.recv().ok()),
    };
    let returned = proved.map(|proof| registration.device_stopped(proof).is_ok());
    assert_eq!(
        returned,
        Some(true),
        "owner {owner} returns its lease on the proof of its own tenure"
    );
    let _ = registration_tests::undone(registration);
    assert!(arena.release().is_ok());
    let cleaned = part.clean_us.map(|clean_us| {
        let from = stage.now();
        stage.until(owner, |now| now >= from + clean_us);
        Line::Cleaned(owner)
    });
    stage.leave_to_join(owner, proof, cleaned);
    let held = (part.way == Way::Lost).then(|| Box::new(status(incarnation, Phase::Held)));
    Ending {
        label: Some(label),
        planned,
        unpublished: held,
        entry: entry.or(Some(100 + owner as u64)),
        last: false,
        held: false,
        lost: false,
        done: false,
    }
}

fn refused(stage: &Stage, start: Start<'_, Seat<'_>, u64>, label: Option<Ended>) -> Ending<u64> {
    stage.log(Line::Began {
        owner: start.owner,
        entry: start.entry,
        ended: start.ended,
    });
    drop(start.seat);
    stage.leave(start.owner);
    Ending {
        label,
        planned: false,
        unpublished: None,
        entry: start.entry,
        last: false,
        held: false,
        lost: false,
        done: false,
    }
}

fn gone(stage: &Stage) -> [Option<Option<Ended>>; 2] {
    [0, 1].map(|owner| stage.cells[owner].gone().map(|gone| gone.label))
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

fn ran_over<'t>(
    stage: &'t Stage,
    ranges: &[Owned<'_>],
    dies: bool,
    script: &mut dyn FnMut(),
    body: &Body<'_, Seat<'t>, u64>,
) -> Over {
    ran_naming(stage, ranges, dies, script, body).0
}

/// Runs the loop over `stage` with `script` ahead of each `park`. The harness gives up where the run has taken
/// `GIVES_UP` of the wall clock: it reads that clock at each park and once behind the loop's return, which a loop
/// that parks no more still reaches. The bound is a failure of the harness; the loop's time is the stage's clock
/// alone. A loop that stands still inside one turn stays outside the bound, since it reaches neither a `park`
/// nor its return.
fn ran_naming<'t>(
    stage: &'t Stage,
    ranges: &[Owned<'_>],
    dies: bool,
    script: &mut dyn FnMut(),
    body: &Body<'_, Seat<'t>, u64>,
) -> (Over, Vec<usize>) {
    let holder = Held {
        stage,
        owners: ranges.len(),
        dies,
    };
    let began = Instant::now();
    let in_time = || {
        let took = began.elapsed();
        assert!(
            took <= GIVES_UP,
            "the harness gave up: this run of the loop has taken {took:?} of the wall clock, which reads nothing \
             of the loop's time"
        );
    };
    let mut now_us = || stage.now();
    let mut park = || {
        in_time();
        script();
        stage.park();
    };
    let owners = Owners {
        holder,
        ranges,
        policy: policy(),
        ended: *stage.word.lock().unwrap(),
        time: &Source::INITIAL,
        stop: &stage.stop,
        now_us: &mut now_us,
        park: &mut park,
    };
    let ran = run(owners, body).unwrap();
    in_time();
    (ran.over, ran.held)
}

pub(crate) fn ran<'t>(
    stage: &'t Stage,
    owners: usize,
    script: &mut dyn FnMut(),
    body: &Body<'_, Seat<'t>, u64>,
) -> Over {
    ran_held(stage, owners, script, body).0
}

pub(crate) fn ran_held<'t>(
    stage: &'t Stage,
    owners: usize,
    script: &mut dyn FnMut(),
    body: &Body<'_, Seat<'t>, u64>,
) -> (Over, Vec<usize>) {
    let owned = |owner: usize| Owned {
        stop: &stage.words[owner],
        cell: &stage.cells[owner],
    };
    let ranges: Vec<Owned<'_>> = (0..owners).map(owned).collect();
    ran_naming(stage, &ranges, false, script, body)
}

pub(crate) fn began(owner: usize) -> impl Fn(&Line) -> bool {
    move |line| matches!(line, Line::Began { owner: of, .. } if *of == owner)
}

pub(crate) fn place(lines: &[(u64, Line)], wanted: Line, what: &str) -> usize {
    let found = lines.iter().position(|(_, line)| *line == wanted);
    found.unwrap_or_else(|| panic!("{what}: {wanted:?} in {lines:?}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrong {
    No,
    OneWord,
    EarlyReturn,
}

fn ended_once(way: Way, wrong: Wrong) {
    let stage = Stage::default();
    let mut asked = false;
    let mut script = || {
        let serve = [0, 1].map(|owner| stage.at(Line::Served(owner)).is_some());
        if way == Way::Planned && serve == [true; 2] && !asked {
            asked = true;
            stage.words[0].store(true, Ordering::Release);
        }
        let again = stage.times(began(0)).get(1).copied();
        let served = again.is_some_and(|began| stage.now() >= began + 3 * S);
        if served && !stage.stop.swap(true, Ordering::AcqRel) {
            stage.log(Line::AskedAll);
        }
    };
    let body = |start: Start<'_, Seat<'_>, u64>| {
        let first = Part {
            way,
            seat_us: 2 * S,
            clean_us: (wrong != Wrong::EarlyReturn).then_some(5 * S),
            beside: false,
        };
        let part = match start.owner == 0 && start.entry.is_none() {
            true => first,
            false => PLANNED,
        };
        frame(&stage, start, part)
    };
    let word = usize::from(wrong != Wrong::OneWord);
    let ranges = [0, 1].map(|owner| Owned {
        stop: &stage.words[owner * word],
        cell: &stage.cells[owner],
    });
    let over = ran_over(&stage, &ranges, false, &mut script, &body);
    let lines = stage.lines.lock().unwrap().clone();
    let at = |wanted: Line| place(&lines, wanted, &format!("{way:?}"));
    assert!(
        at(Line::Told(1)) > at(Line::AskedAll),
        "{way:?}: the sibling's word stands clear until the process's stop: {lines:?}"
    );
    assert_eq!(stage.count(began(1)), 1, "{way:?}: {lines:?}");
    assert_eq!(
        stage.count(began(0)),
        2,
        "{way:?}: the range's second incarnation serves until the process's stop: {lines:?}"
    );
    let sibling = Line::Began {
        owner: 1,
        entry: None,
        ended: None,
    };
    assert!(
        at(Line::Seated(0)) < at(sibling),
        "{way:?}: owner 1 starts behind owner 0's arena: {lines:?}"
    );
    let label = match way {
        Way::Planned => Ended::Stopped,
        Way::Lost => Ended::Deposed,
        _ => Ended::Fault,
    };
    let again = Line::Began {
        owner: 0,
        entry: Some(100),
        ended: Some(label),
    };
    let (cleaned, again) = (at(Line::Cleaned(0)), at(again));
    assert!(
        cleaned < again,
        "{way:?}: the next incarnation starts behind its clean-up: {lines:?}"
    );
    assert!(
        lines[again].0 >= lines[cleaned].0 + BACKOFF_US,
        "{way:?}: {lines:?}"
    );
    assert_eq!(over, Over::Requested, "{way:?}");
    let ended = |(_, line): &(u64, Line)| matches!(line, Line::Cleaned(_));
    let last = lines.iter().rposition(ended);
    assert!(
        Some(at(Line::Closed)) > last,
        "{way:?}: the drive closes behind the last owner's end: {lines:?}"
    );
    let handed = stage.cells[0].take().map(|status| status.phase);
    let held = (way == Way::Lost).then_some(Phase::Held);
    assert_eq!(handed, held, "{way:?}: the final status is handed over");
}

#[test]
fn one_owner_s_end_leaves_its_sibling_serving_and_its_next_start_waits_for_the_clean_up() {
    for way in [Way::Planned, Way::Lost, Way::Unwound] {
        ended_once(way, Wrong::No);
    }
}

#[test]
#[should_panic(expected = "the sibling's word stands clear")]
fn control_two_owners_on_one_stop_word_are_read() {
    ended_once(Way::Planned, Wrong::OneWord);
}

#[test]
#[should_panic(expected = "the next incarnation starts behind its clean-up")]
fn control_an_owner_that_returns_ahead_of_its_clean_up_is_read() {
    ended_once(Way::Planned, Wrong::EarlyReturn);
}

#[test]
fn the_process_s_stop_ends_the_owners_side_by_side_within_the_longest_teardown() {
    let stage = Stage::default();
    let mut script = || {
        let serve = (0..OWNERS).all(|owner| stage.at(Line::Served(owner)).is_some());
        if serve && !stage.stop.swap(true, Ordering::AcqRel) {
            stage.log(Line::AskedAll);
        }
    };
    let teardown_us = |owner: usize| (owner as u64 + 1) * 10 * S;
    let body = |start: Start<'_, Seat<'_>, u64>| {
        let clean_us = Some(teardown_us(start.owner));
        frame(
            &stage,
            start,
            Part {
                clean_us,
                ..PLANNED
            },
        )
    };
    let over = ran(&stage, OWNERS, &mut script, &body);
    let lines = stage.lines.lock().unwrap().clone();
    let time = |wanted: Line| lines[place(&lines, wanted, "side by side")].0;
    let asked = time(Line::AskedAll);
    for owner in 0..OWNERS {
        let took = time(Line::Cleaned(owner)) - time(Line::Told(owner));
        assert!(took >= teardown_us(owner), "owner {owner}: {lines:?}");
    }
    let longest = time(Line::Cleaned(OWNERS - 1)) - asked;
    assert!(
        (30 * S..31 * S).contains(&longest),
        "teardowns of 10 s, 20 s and 30 s end 30 s behind the stop, and 60 s where one waits for another: \
         {longest} in {lines:?}"
    );
    let closed = place(&lines, Line::Closed, "side by side");
    let ended = |(_, line): &(u64, Line)| matches!(line, Line::Cleaned(_));
    assert!(Some(closed) > lines.iter().rposition(ended), "{lines:?}");
    assert_eq!(over, Over::Requested);
}

#[test]
fn an_owner_whose_starts_are_all_refused_their_range_holds_its_neighbour_s_first_start_back_for_120_s()
 {
    let stage = Stage::default();
    stage.lent[0].store(true, Ordering::Release);
    let mut script = || {
        assert!(stage.now() < 200 * S, "owner 1 starts within 200 s");
        if stage.at(Line::Served(1)).is_some() {
            stage.lent[0].store(false, Ordering::Release);
            if !stage.stop.swap(true, Ordering::AcqRel) {
                assert_eq!(gone(&stage), [Some(Some(Ended::Fault)), None]);
            }
        }
    };
    let body = |start: Start<'_, Seat<'_>, u64>| frame(&stage, start, PLANNED);
    let over = ran(&stage, 2, &mut script, &body);
    let began = stage.times(began(1));
    assert!(
        began.len() == 1 && (120 * S..=120 * S + 5 * STEP_US).contains(&began[0]),
        "owner 1 starts once, 120 s behind the loop's first turn: {began:?}"
    );
    assert_eq!(over, Over::Requested);
}

fn silence(way: Way) {
    let stage = Stage::default();
    let mut clear = None;
    let mut script = || {
        if clear.is_none() && stage.words[0].load(Ordering::Acquire) {
            clear = Some(!stage.words[1].load(Ordering::Acquire));
            stage.log(Line::Told(0));
        }
        let late = |served: u64| stage.now() >= served + 100 * S;
        if stage.at(Line::Served(0)).is_some_and(late) {
            stage.stop.store(true, Ordering::Release);
        }
    };
    let body = |start: Start<'_, Seat<'_>, u64>| {
        let way = [way, Way::Planned][start.owner];
        frame(&stage, start, Part { way, ..PLANNED })
    };
    let over = ran(&stage, 2, &mut script, &body);
    let lines = stage.lines.lock().unwrap().clone();
    let time = |wanted: Line| lines[place(&lines, wanted, "silence")].0;
    let (served, asked) = (time(Line::Served(0)), time(Line::Told(0)));
    assert!(
        (RESTART_GRACE_US..=RESTART_GRACE_US + 5 * STEP_US).contains(&(asked - served)),
        "a silent owner is asked to stop at the restart grace: {} in {lines:?}",
        asked - served
    );
    assert_eq!(clear, Some(true), "the sibling's word stands clear");
    let closed = time(Line::Closed) - asked;
    assert!(
        (DRAIN_BOUND_US..=DRAIN_BOUND_US + 5 * STEP_US).contains(&closed),
        "the drive closes a drain bound behind the ask: {closed} in {lines:?}"
    );
    let named = stage.times(|line| *line == Line::Silent(0));
    assert_eq!(
        named,
        [time(Line::Closed)],
        "the silent owner is named once, where the drive closes for it"
    );
    assert_eq!(over, Over::Silent(0));
    assert_eq!(gone(&stage), [Some(Some(Ended::Fault)); 2]);
}

#[test]
fn a_served_owner_silent_for_the_restart_grace_is_asked_to_stop_and_the_drive_closes_a_bound_later()
{
    silence(Way::Silent);
}

#[test]
fn a_silent_owner_that_publishes_again_behind_its_stop_word_and_runs_on_still_meets_the_drain_bound()
 {
    silence(Way::Late);
}

#[test]
fn a_silent_owner_that_ends_inside_the_drain_bound_starts_again_and_the_drive_stays_open() {
    let stage = Stage::default();
    let mut asked = None;
    let mut script = || {
        if asked.is_none() && stage.words[0].load(Ordering::Acquire) {
            asked = Some(stage.now());
        }
        if asked.is_some_and(|asked| stage.now() >= asked + 2 * DRAIN_BOUND_US) {
            stage.stop.store(true, Ordering::Release);
        }
    };
    let body = |start: Start<'_, Seat<'_>, u64>| {
        let first = start.owner == 0 && stage.count(began(0)) == 0;
        let part = match first {
            true => Part {
                way: Way::Waking,
                clean_us: Some(DRAIN_BOUND_US / 2),
                ..PLANNED
            },
            false => PLANNED,
        };
        frame(&stage, start, part)
    };
    assert_eq!(ran(&stage, 2, &mut script, &body), Over::Requested);
    let asked = asked.expect("premise: the silent owner was asked to stop");
    let lines = stage.lines.lock().unwrap().clone();
    let cleaned = stage.times(|line| *line == Line::Cleaned(0));
    assert!(
        cleaned[0] >= asked + DRAIN_BOUND_US / 2 && cleaned[0] < asked + DRAIN_BOUND_US,
        "premise: its thread ended inside the bound: {lines:?}"
    );
    assert_eq!(
        (stage.count(began(0)), stage.count(began(1))),
        (2, 1),
        "{lines:?}"
    );
    assert_eq!(stage.count(|line| *line == Line::Silent(0)), 0, "{lines:?}");
    let closed = lines[place(&lines, Line::Closed, "open")].0;
    assert!(closed >= asked + 2 * DRAIN_BOUND_US, "{lines:?}");
}

#[test]
fn a_process_whose_drive_the_loop_closed_for_a_silent_owner_names_that_owner_in_its_end_line() {
    use crate::host::range_process::{self, Finished};
    use crate::native::{ReleaseReport, SeveralEnded};

    let stage = Stage::default();
    let body = |start: Start<'_, Seat<'_>, u64>| {
        let way = [Way::Planned, Way::Silent][start.owner];
        frame(&stage, start, Part { way, ..PLANNED })
    };
    let over = ran(&stage, 2, &mut || {}, &body);
    assert_eq!(
        stage.count(|line| *line == Line::Silent(1)),
        1,
        "premise: the loop closed the drive for the silence of owner 1"
    );
    let ended: SeveralEnded<Over, &'static str> = SeveralEnded {
        body: Ok(over),
        release: Ok(ReleaseReport::default()),
        stopped: true,
        unlifted: None,
        unreturned: None,
    };
    let line = "the owners of the drive ended: owner 1 said no status for 60 s and did not end within 30 s \
                of its stop, so the drive closed";
    let finished = Finished::Proven {
        way: range_process::Way::Faulted,
        line: line.to_owned(),
    };
    assert_eq!(
        Finished::of(ended, false),
        finished,
        "a wording that gives the drive a cause of its own sends its reader to the drive"
    );
}

#[test]
#[should_panic(expected = "a silent owner is asked to stop at the restart grace")]
fn control_an_owner_that_keeps_publishing_is_asked_at_no_grace() {
    silence(Way::Planned);
}

#[test]
fn an_unwind_of_the_holder_and_an_owner_s_unwind_past_its_frame_each_end_every_owner() {
    let causes = [
        (true, Way::Planned, "the holder"),
        (false, Way::Left, "an owner"),
    ];
    for (dies, way, cause) in causes {
        let stage = Stage::default();
        let body = |start: Start<'_, Seat<'_>, u64>| {
            let way = [way, Way::Planned][start.owner];
            let beside = start.owner == 0;
            frame(
                &stage,
                start,
                Part {
                    way,
                    beside,
                    ..PLANNED
                },
            )
        };
        let ranges = [0, 1].map(|owner| Owned {
            stop: &stage.words[owner],
            cell: &stage.cells[owner],
        });
        let mut script = || {};
        let run = || ran_over(&stage, &ranges, dies, &mut script, &body);
        let payload = catch_unwind(AssertUnwindSafe(run)).unwrap_err();
        assert_eq!(payload.downcast_ref::<&str>(), Some(&cause));
        assert!(
            stage.at(Line::Cleaned(1)).is_some(),
            "{cause}: the sibling ends by its word: {:?}",
            stage.lines.lock().unwrap()
        );
        assert_eq!(stage.count(began(1)), 1, "{cause}");
        assert_eq!(gone(&stage), [Some(Some(Ended::Fault)); 2], "{cause}");
    }
}

#[test]
fn an_owner_that_ends_for_good_starts_no_more_and_its_sibling_serves_until_the_process_s_stop() {
    let stage = Stage::default();
    let body = |start: Start<'_, Seat<'_>, u64>| {
        let done = start.owner == 0;
        let way = [Way::Lost, Way::Planned][start.owner];
        let part = Part {
            way,
            beside: done,
            ..PLANNED
        };
        Ending {
            done,
            ..frame(&stage, start, part)
        }
    };
    let mut script = || {
        let ended = stage.at(Line::Cleaned(0));
        let long = ended.is_some_and(|ended| stage.now() >= ended + 10 * BACKOFF_US);
        if long && !stage.stop.swap(true, Ordering::AcqRel) {
            assert_eq!(gone(&stage), [Some(Some(Ended::Fault)), None]);
            stage.log(Line::AskedAll);
        }
    };
    let (over, held) = ran_held(&stage, 2, &mut script, &body);
    let lines = stage.lines.lock().unwrap().clone();
    assert_eq!((over, held), (Over::Requested, vec![]), "{lines:?}");
    assert_eq!(
        (stage.count(began(0)), stage.count(began(1))),
        (1, 1),
        "ten backoffs behind its end owner 0 has not started again: {lines:?}"
    );
    let at = |wanted: Line| place(&lines, wanted, "for good");
    assert!(
        at(Line::Told(1)) > at(Line::AskedAll),
        "the sibling's word stands clear until the process's stop: {lines:?}"
    );
    assert!(at(Line::Closed) > at(Line::Cleaned(1)), "{lines:?}");
    let ended = [Some(Some(Ended::Fault)), Some(Some(Ended::Stopped))];
    assert_eq!(gone(&stage), ended, "{lines:?}");
}

#[test]
fn a_process_whose_every_owner_ended_for_good_closes_its_drive_with_no_stop_request() {
    let stage = Stage::default();
    let body = |start: Start<'_, Seat<'_>, u64>| {
        let part = Part {
            way: Way::Lost,
            beside: start.owner == 0,
            ..PLANNED
        };
        Ending {
            done: true,
            ..frame(&stage, start, part)
        }
    };
    let mut script = || {
        assert!(
            stage.now() < 200 * S,
            "the loop turns on with no owner left"
        );
    };
    let (over, held) = ran_held(&stage, 2, &mut script, &body);
    let lines = stage.lines.lock().unwrap().clone();
    assert_eq!((over, held), (Over::Done, vec![]), "{lines:?}");
    assert!(
        stage.now() < 200 * S,
        "the loop returns inside its bound: {lines:?}"
    );
    assert_eq!(
        (stage.count(began(0)), stage.count(began(1))),
        (1, 1),
        "{lines:?}"
    );
    let closed = place(&lines, Line::Closed, "for good");
    let last = [0, 1].map(|owner| place(&lines, Line::Cleaned(owner), "for good"));
    assert!(last.iter().all(|ended| closed > *ended), "{lines:?}");
    let stopped = place(&lines, Line::Stopped, "for good");
    assert!(
        last.iter().all(|ended| stopped > *ended),
        "the loop returns behind the holder's stop, which stands behind both clean-ups: {lines:?}"
    );
}

#[test]
fn an_end_that_leaves_the_table_no_room_ends_the_process_by_plan() {
    let stage = Stage::default();
    let body = |start: Start<'_, Seat<'_>, u64>| {
        let last = start.owner == 0;
        let way = [Way::Lost, Way::Planned][start.owner];
        let ending = frame(
            &stage,
            start,
            Part {
                way,
                beside: last,
                ..PLANNED
            },
        );
        Ending { last, ..ending }
    };
    let over = ran(&stage, 2, &mut || {}, &body);
    assert_eq!(over, Over::Full);
    let ended = [Some(Some(Ended::Deposed)), Some(Some(Ended::Stopped))];
    assert_eq!(gone(&stage), ended, "each owner's own label");
    let lines = stage.lines.lock().unwrap().clone();
    assert_eq!(
        (stage.count(began(0)), stage.count(began(1))),
        (1, 1),
        "{lines:?}"
    );
    let closed = place(&lines, Line::Closed, "no room");
    assert!(
        closed > place(&lines, Line::Cleaned(1), "no room"),
        "{lines:?}"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Whole,
    Unproven,
    Held,
}

#[test]
fn a_clean_up_publishes_at_each_step_of_the_close_and_returns_the_arena_on_the_tenure_s_proof() {
    use crate::native::RegistrationStep;
    use crate::storage::test_platform::Op;
    use crate::storage::warm_sim::{log_of, storage};
    use crate::storage::{CLOSE_PASSES, Released};

    let own = RangeTenure {
        range: 0,
        tenure: 1,
    };
    let mut twin = storage(1);
    let (mut close, mut steps) = (CloseOut::default(), 0);
    while !close.step(&mut twin).unwrap() {
        steps += 1;
    }
    for end in [End::Whole, End::Unproven, End::Held] {
        let mut storage = storage(1);
        let log = log_of(&storage);
        let mapped: usize = log.mapped().iter().map(|(_, len)| len).sum();
        let maps = log.mapped().len();
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let lease = registration.range_attached(own);
        let proof = (end != End::Unproven).then(|| lease.drained(own));
        if end == End::Held {
            std::mem::forget(storage.register().unwrap());
        }
        let mut statuses = 0;
        let watchdog = registration_tests::watchdog();
        let mut closing = || statuses += 1;
        let cleaned = clean_up(&mut storage, registration, proof, &watchdog, &mut closing);
        let kept = match end {
            End::Held => (mapped, maps),
            End::Whole | End::Unproven => (0, 0),
        };
        assert_eq!(
            (cleaned.storage, log.live()),
            kept,
            "{end:?}: the bytes the storage keeps mapped"
        );
        assert_eq!(
            log.ranges(Op::Unmap).is_empty(),
            end == End::Held,
            "{end:?}"
        );
        let least = if end == End::Held {
            CLOSE_PASSES
        } else {
            steps + 1
        };
        assert!(
            statuses >= least && (end == End::Held || statuses == least),
            "{end:?}: {statuses} statuses for {least} steps"
        );
        let refused = cleaned.undone.map(drop).map_err(|kept| kept.error.step);
        let released = arena.release().map_err(|blocked| blocked.registrations);
        match end {
            End::Unproven => assert_eq!(
                (refused, released.map(drop)),
                (Err(RegistrationStep::DeviceStop), Err(1)),
                "the arena stays held without the tenure's proof"
            ),
            End::Whole | End::Held => assert_eq!(
                (refused, released.ok()),
                (Ok(()), Some(Released::Complete)),
                "{end:?}: the arena comes back"
            ),
        }
    }
}

/// Both owners end for good and nobody asks the process to stop: owner 0 loses its port, and no owner starts
/// behind that.
#[test]
fn the_loop_returns_once_its_last_owner_ended_for_good_with_no_stop_asked() {
    let stage = Stage::default();
    let mut script = || {
        assert!(
            stage.now() < 200 * S,
            "the loop turns on with no owner left to run"
        );
    };
    let (over, held) = ran_held(&stage, 2, &mut script, &|start| {
        let first = start.owner == 0;
        let part = Part {
            way: Way::Lost,
            beside: first,
            ..PLANNED
        };
        Ending {
            held: first,
            lost: first,
            ..frame(&stage, start, part)
        }
    });
    let lines = stage.lines.lock().unwrap().clone();
    assert_eq!((over, held), (Over::Done, vec![0]), "{lines:?}");
    let stopped = place(&lines, Line::Stopped, "lost port");
    let cleaned = [0, 1].map(|owner| place(&lines, Line::Cleaned(owner), "lost port"));
    assert!(
        cleaned.iter().all(|ended| stopped > *ended),
        "the loop returns behind the holder's stop, which stands behind both clean-ups: {lines:?}"
    );
    assert_eq!(
        (stage.count(began(0)), stage.count(began(1))),
        (1, 1),
        "{lines:?}"
    );
    assert!(
        stage.now() < 200 * S,
        "the loop returns inside its bound: {lines:?}"
    );
    assert_eq!(gone(&stage), [Some(Some(Ended::Fault)); 2]);
}

#[test]
fn the_first_start_of_each_owner_carries_the_process_s_word_and_a_later_one_its_own_end() {
    let stage = Stage::default();
    *stage.word.lock().unwrap() = Some(Ended::Fault);
    let mut asked = false;
    let mut script = || {
        let serve = [0, 1].map(|owner| stage.at(Line::Served(owner)).is_some());
        if serve == [true; 2] && !asked {
            asked = true;
            stage.words[0].store(true, Ordering::Release);
        }
        if stage.count(began(0)) == 3 {
            stage.stop.store(true, Ordering::Release);
        } else if stage.count(began(0)) == 2 {
            stage.words[0].store(true, Ordering::Release);
        }
    };
    let body = |start: Start<'_, Seat<'_>, u64>| {
        let second = start.owner == 0 && start.entry.is_some();
        let ending = frame(&stage, start, PLANNED);
        Ending {
            label: ending.label.filter(|_| !second),
            ..ending
        }
    };
    assert_eq!(ran(&stage, 2, &mut script, &body), Over::Requested);
    let lines = stage.lines.lock().unwrap().clone();
    let labels = |wanted: usize| -> Vec<Option<Ended>> {
        let label = |(_, line): &(u64, Line)| match line {
            Line::Began { owner, ended, .. } if *owner == wanted => Some(*ended),
            _ => None,
        };
        lines.iter().filter_map(label).collect()
    };
    let fault = Some(Ended::Fault);
    assert_eq!(labels(0), [fault, Some(Ended::Stopped), None], "{lines:?}");
    assert_eq!(labels(1), [fault], "{lines:?}");
}

#[test]
fn an_owner_whose_start_published_no_status_is_told_as_a_fault_until_a_later_start_publishes_one() {
    let stage = Stage::default();
    let seen: Mutex<Vec<[Option<Option<Ended>>; 2]>> = Mutex::default();
    let mut script = || {
        let mut seen = seen.lock().unwrap();
        if seen.last() != Some(&gone(&stage)) {
            seen.push(gone(&stage));
        }
        let served = stage.at(Line::Served(1));
        if served.is_some_and(|served| stage.now() >= served + 3 * S) {
            stage.stop.store(true, Ordering::Release);
        }
    };
    let starts = AtomicU64::new(0);
    let body = |start: Start<'_, Seat<'_>, u64>| match start.owner == 1
        && starts.fetch_add(1, Ordering::AcqRel) < 2
    {
        true => refused(&stage, start, None),
        false => frame(&stage, start, PLANNED),
    };
    assert_eq!(ran(&stage, 2, &mut script, &body), Over::Requested);
    let fault = Some(Some(Ended::Fault));
    let told: Vec<_> = seen.lock().unwrap().iter().map(|seen| seen[1]).collect();
    assert!(
        told.starts_with(&[None, fault, None]),
        "the refused starts and then the one that serves: {told:?}"
    );
}

#[test]
fn a_served_tenure_that_ended_with_no_plan_shows_fault_until_a_start_of_its_owner_serves_again() {
    let stage = Stage::default();
    let starts = AtomicU64::new(0);
    let mut script = || {
        let served = stage.count(|line| *line == Line::Served(0));
        match (stage.count(began(0)), served) {
            (3, 2) => stage.words[0].store(true, Ordering::Release),
            (5, 3) => stage.stop.store(true, Ordering::Release),
            _ => {}
        }
    };
    let body = |start: Start<'_, Seat<'_>, u64>| {
        if start.owner == 1 {
            return frame(&stage, start, PLANNED);
        }
        let unwound = Part {
            way: Way::Unwound,
            ..PLANNED
        };
        let shown = start.ended;
        match starts.fetch_add(1, Ordering::AcqRel) {
            0 => frame(&stage, start, unwound),
            1 => refused(&stage, start, shown),
            2 => {
                let ending = frame(&stage, start, PLANNED);
                assert!(ending.planned, "premise: the third end is planned");
                Ending {
                    label: Some(Ended::Rerun),
                    ..ending
                }
            }
            3 => refused(&stage, start, Some(Ended::Rerun)),
            _ => frame(&stage, start, PLANNED),
        }
    };
    assert_eq!(ran(&stage, 2, &mut script, &body), Over::Requested);
    let lines = stage.lines.lock().unwrap().clone();
    let shown = |(_, line): &(u64, Line)| match line {
        Line::Began {
            owner: 0, ended, ..
        } => Some(*ended),
        _ => None,
    };
    let shown: Vec<_> = lines.iter().filter_map(shown).collect();
    let (fault, rerun) = (Some(Ended::Fault), Some(Ended::Rerun));
    assert_eq!(shown, [None, fault, fault, rerun, rerun], "{lines:?}");
}

#[test]
fn an_owner_that_waits_for_the_drive_s_format_is_told_as_a_fault_once_the_first_owner_ended_for_good()
 {
    let stage = Stage::default();
    stage.bare.store(true, Ordering::Release);
    let mut waited = false;
    let mut script = || {
        if stage.count(began(0)) == 1 {
            waited = true;
            assert_eq!(gone(&stage)[1], None, "owner 0 starts again");
        }
    };
    let body = |start: Start<'_, Seat<'_>, u64>| {
        assert_eq!(start.owner, 0, "no other owner starts ahead of the format");
        let done = stage.count(began(0)) == 1;
        Ending {
            done,
            ..refused(&stage, start, None)
        }
    };
    assert_eq!(ran(&stage, 2, &mut script, &body), Over::Done);
    assert!(waited, "premise: owner 1 waited behind owner 0's first end");
    let lines = stage.lines.lock().unwrap().clone();
    assert!(
        place(&lines, Line::Stopped, "format") > place(&lines, Line::Closed, "format"),
        "the loop returns behind the holder's stop of the drive it closed: {lines:?}"
    );
    assert_eq!(gone(&stage), [Some(Some(Ended::Fault)); 2]);
    let named = Named {
        shard: Shard::new(2).unwrap(),
        volume: VolumeId::new("vol-2").unwrap(),
        process: Incarnation::new(1).unwrap(),
    };
    let left = stage.cells[1].gone().unwrap();
    let entry = left.status(None, named).unwrap().entry.unwrap();
    assert_eq!(
        (entry.volume, entry.role, entry.phase, entry.ended),
        (
            named.volume,
            Some(RecordedRole::Owner),
            Some(Phase::Parked),
            Some(Ended::Fault)
        )
    );
}

/// A body's last `until` leaves `read[owner]` at the clock's value. Once the owner has left, that read counts no
/// more: `park` holds the clock at every turn until the loop drops the sender of the owner's proof, which it does
/// where it joins the thread. Behind that drop the owner is behind no more, and `park` steps with no read of it.
#[test]
fn park_holds_the_clock_behind_an_owner_that_read_and_left_until_the_loop_joins_its_thread() {
    let stage = Stage::default();
    let (running, proof) = mpsc::channel();
    let mut holder = Held {
        stage: &stage,
        owners: 1,
        dies: false,
    };
    let seat = holder.lend(0);
    stage.until(0, |_| true);
    drop(seat);
    stage.leave_to_join(0, proof, None);
    for _ in 0..2 {
        stage.park();
        assert_eq!(
            stage.now(),
            0,
            "the clock stands while the loop has yet to join the owner that read and left"
        );
    }
    drop(running);
    for steps in 1..=2 {
        stage.park();
        let stepped = steps * STEP_US;
        assert_eq!(stage.now(), stepped, "the clock steps behind the join");
    }
}

/// The loop can send an owner's proof behind the owner's leave and join its thread behind that. A proof that stands
/// queued while its sender lives is no join: `park` takes it and holds the clock. A proof that stands queued where
/// the sender is dropped hides no join: `park` takes it and reads the drop in the same call.
#[test]
fn park_reads_the_loop_s_join_behind_a_proof_that_the_loop_sent_behind_the_owner_s_leave() {
    let stage = Stage::default();
    let (running, proof) = mpsc::channel();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut proved = |tenure: u64| {
        let own = RangeTenure { range: 0, tenure };
        registration.range_attached(own).drained(own)
    };
    stage.leave_to_join(0, proof, None);
    running.send(proved(1)).unwrap();
    stage.park();
    assert_eq!(
        stage.now(),
        0,
        "a queued proof whose sender lives is no join"
    );
    running.send(proved(2)).unwrap();
    drop(running);
    stage.park();
    assert_eq!(
        stage.now(),
        STEP_US,
        "a queued proof hides no drop of its sender"
    );
}

/// A read counts for the value it read until the clock steps. The first `park` takes no step, since owner 1 has
/// read nothing, and it leaves owner 0's read in place: the second `park` steps on the two reads of 0. Behind that
/// step a read of 0 counts no more: a `park` takes no step with no new read, nor on owner 0's read of the new
/// value alone, and steps once more when owner 1 has read that value too. A `park` that lets the clock run one
/// step ahead of an owner's last read passes the first step and fails the `park` behind it.
#[test]
fn park_steps_once_every_owner_read_the_clock_s_value_whatever_parks_stood_between_the_reads() {
    let stage = Stage::default();
    let mut holder = Held {
        stage: &stage,
        owners: 2,
        dies: false,
    };
    let _seats = [holder.lend(0), holder.lend(1)];
    stage.until(0, |_| true);
    stage.park();
    assert_eq!(stage.now(), 0, "owner 1 has yet to read the clock");
    stage.until(1, |_| true);
    stage.park();
    assert_eq!(
        stage.now(),
        STEP_US,
        "each owner read 0, with a park between the two reads"
    );
    stage.park();
    assert_eq!(stage.now(), STEP_US, "no owner has read the new value");
    stage.until(0, |_| true);
    stage.park();
    assert_eq!(
        stage.now(),
        STEP_US,
        "owner 1 has yet to read the new value"
    );
    stage.until(1, |_| true);
    stage.park();
    assert_eq!(
        stage.now(),
        2 * STEP_US,
        "each owner read the new value, with a park between the two reads"
    );
}

/// The clock stands from an owner's leave to the loop's join: a step lands ahead of the leave or behind the join.
/// A `park` reads the owners and then steps, and a leave that were published between the two would stand ahead
/// of that step. The case pauses a `park` there, behind its reading, and publishes owner 0's leave in the pause
/// where the lock that a leave takes is free. The `park` holds that lock, so the case leaves behind the step. A
/// `park` that lets the lock go between its reading and its step takes the leave in the pause and fails the case
/// at the step.
#[test]
fn no_step_of_a_park_lands_behind_the_leave_of_an_owner_that_its_reading_found_at_work() {
    let stage = Stage::default();
    let (_running, proof) = mpsc::channel();
    let mut holder = Held {
        stage: &stage,
        owners: 1,
        dies: false,
    };
    let _seat = holder.lend(0);
    stage.until(0, |_| true);
    let (proof, left) = (Cell::new(Some(proof)), Cell::new(None));
    let leave = || {
        let proof = proof.take().expect("premise: one leave");
        stage.leave_to_join(0, proof, None);
        left.set(Some(stage.now()));
    };
    let held = Cell::new(None);
    stage.park_looking(&mut || stage.wall(), &mut |paused| {
        if paused == Paused::Decided {
            held.set(Some(stage.ends.held()));
            if held.get() == Some(false) {
                leave();
            }
        }
    });
    assert!(
        held.get().is_some(),
        "premise: the park paused behind its reading, and the pause found the lock of the leaves held or \
         published the leave"
    );
    assert_eq!(
        stage.now(),
        STEP_US,
        "premise: the reading found owner 0 at work with the clock's value read, so the park stepped"
    );
    if left.get().is_none() {
        leave();
    }
    stage.park();
    assert_eq!(
        Some(stage.now()),
        left.get(),
        "the clock stands from the owner's leave: no step lands behind it"
    );
}

/// A `park` answers for its step under the hold that steps, by nothing that it read ahead of that hold. The case
/// publishes owner 0's leave where the `park` pauses ahead of its hold, with the lock of the leaves free: the
/// reading under the hold finds the leave, and the clock stands. A `park` that reads the owners ahead of its hold
/// and answers under it by what it read there found owner 0 at work with the clock's value read, and steps
/// behind the leave.
#[test]
fn a_park_answers_for_its_step_under_its_hold_and_by_no_reading_ahead_of_it() {
    let stage = Stage::default();
    let (_running, proof) = mpsc::channel();
    let mut holder = Held {
        stage: &stage,
        owners: 1,
        dies: false,
    };
    let _seat = holder.lend(0);
    stage.until(0, |_| true);
    let (proof, free) = (Cell::new(Some(proof)), Cell::new(None));
    stage.park_looking(&mut || stage.wall(), &mut |paused| {
        if paused == Paused::Ahead {
            free.set(Some(!stage.ends.held()));
            let proof = proof.take().expect("premise: one pause ahead of the hold");
            stage.leave_to_join(0, proof, None);
        }
    });
    assert_eq!(
        free.get(),
        Some(true),
        "premise: the park paused ahead of its hold, with the lock of the leaves free"
    );
    assert_eq!(
        stage.now(),
        0,
        "the leave stood ahead of the park's hold, so the clock stands behind it"
    );
}

/// The words with which `park` fails, and none where it returns. It catches the panic of this call alone, so a
/// stage that fails at a `park` ahead of it fails the case that called. A failure's text is an owned one where
/// its words were formatted and a literal where they were not, and either kind is read.
fn failed(park: impl FnOnce()) -> Option<String> {
    let failed = catch_unwind(AssertUnwindSafe(park)).err()?;
    let owned = failed.downcast::<String>().map(|words| *words);
    let words = owned.or_else(|failed| failed.downcast::<&str>().map(|words| (*words).to_owned()));
    Some(words.expect("the stage fails in words"))
}

/// One look of a `park` has one time: it takes the wall clock once, ahead of its copies of the owners' reads, and
/// holds each read against that time. The case sets the stage's wall clock, and owner 0 reads at 0 s. The look of
/// the first `park` is the moment at 121 s in which owner 0 reads again, so the read stands at the look's time
/// and the `park` finds no silence. A `park` that copies an owner's read and looks at the wall clock behind that
/// copy holds the read of 0 s against 121 s, counts the read that came between the two as silence, and fails
/// for owner 0. The second `park` takes its look at 121 s, and owner 0 reads behind it, at 242 s: a read behind
/// the look has no age, and the `park` steps on it. A `park` that takes the distance of the two times for an age
/// fails there.
#[test]
fn park_takes_the_wall_clock_once_ahead_of_its_copies_and_counts_no_read_behind_that_look_as_silence()
 {
    let stage = Stage::default();
    stage.passes(Duration::ZERO);
    let mut holder = Held {
        stage: &stage,
        owners: 1,
        dies: false,
    };
    let _seat = holder.lend(0);
    stage.until(0, |_| true);
    let reads_again = || {
        stage.passes(Duration::from_secs(121));
        stage.until(0, |_| true);
    };
    let at_the_read = &mut || {
        reads_again();
        stage.wall()
    };
    assert_eq!(
        failed(|| stage.park_looking(at_the_read, &mut |_| {})),
        None,
        "owner 0 read at the look's time, 121 s behind its read before"
    );
    assert_eq!(
        stage.now(),
        STEP_US,
        "premise: the read at 0 s was of the clock's value, so the first park stepped"
    );
    let ahead_of_the_read = &mut || {
        let at = stage.wall();
        reads_again();
        at
    };
    assert_eq!(
        failed(|| stage.park_looking(ahead_of_the_read, &mut |_| {})),
        None,
        "owner 0 read 121 s behind the look's time"
    );
    assert_eq!(
        stage.now(),
        2 * STEP_US,
        "the read behind the look was of the clock's value, so the second park stepped"
    );
}

/// An owner whose seat is out and whose thread reads the clock no more holds it for good, so `park` fails by the
/// wall clock once the owner has read nothing for 120 s, whatever its last read still counts for. The case sets
/// the stage's wall clock. Owner 1 reads at 0 s and never again. Owner 0 reads first at 110 s: until then the
/// clock stands behind owner 0 alone, and no `park` has stepped since, so at 121 s each owner's read is of the
/// clock's value and the `park` there is one that would step. The stage fails at it for owner 1, which read
/// nothing for 121 s, and not for owner 0, which read 11 s before. The case turns two wrong stages away by
/// reading that this `park` failed, where each of them steps: a stage that begins an owner's 120 s where a `park`
/// first finds the clock's value unread by it, which has begun none for owner 1, and a stage that keeps the time
/// of each read and fails for an owner only while the clock's value stands unread by it. By the owner that the
/// words of the failure name it turns away a stage that keeps no time at a read, which fails there for owner 0.
/// The case catches the panic of its last `park` alone, so a stage that fails at 110 s or ahead of it fails the
/// case.
#[test]
fn park_fails_behind_an_owner_that_runs_and_reads_the_clock_no_more() {
    let stage = Stage::default();
    stage.passes(Duration::ZERO);
    let mut holder = Held {
        stage: &stage,
        owners: 2,
        dies: false,
    };
    let _seats = [holder.lend(0), holder.lend(1)];
    stage.until(1, |_| true);
    stage.park();
    stage.passes(Duration::from_secs(110));
    stage.park();
    assert_eq!(
        stage.now(),
        0,
        "premise: owner 0 has read nothing, and the clock stands behind it at 110 s"
    );
    stage.until(0, |_| true);
    stage.passes(Duration::from_secs(11));
    assert_eq!(
        failed(|| stage.park()).as_deref(),
        Some("owner 1 runs and has not read the clock for 120 s"),
        "at 121 s the stage fails for owner 1, which read at 0 s and never again"
    );
}

/// The same watchdog on the schedule where its last `park` finds the owner behind. The case sets the stage's wall
/// clock. Owner 1's seat is lent at 0 s, and a `park` there holds the clock behind it. Owner 1 reads first at
/// 100 s, and the `park` there steps, so the read counts no more. At 219 s a `park` holds the clock behind owner
/// 1 and fails for no owner: the owner read 119 s before, and a stage that runs an owner's 120 s from the lend of
/// its seat and begins none at a read fails there, and with it the case. At 221 s the stage fails for owner 1,
/// whose read is of the clock's value no more: a stage that looks at the 120 s only for an owner whose read is
/// of the clock's value returns from that `park`. The case catches the panic of its last `park` alone.
#[test]
fn park_fails_behind_an_owner_whose_read_counts_no_more_and_that_reads_the_clock_no_more() {
    let stage = Stage::default();
    stage.passes(Duration::ZERO);
    let mut holder = Held {
        stage: &stage,
        owners: 2,
        dies: false,
    };
    let _seat = holder.lend(1);
    stage.park();
    assert_eq!(
        stage.now(),
        0,
        "premise: owner 1 has read nothing, and the clock stands behind it"
    );
    stage.passes(Duration::from_secs(100));
    stage.until(1, |_| true);
    stage.park();
    assert_eq!(
        stage.now(),
        STEP_US,
        "premise: owner 1 read the clock's value at 100 s, and the park there stepped"
    );
    stage.passes(Duration::from_secs(119));
    stage.park();
    assert_eq!(
        stage.now(),
        STEP_US,
        "premise: at 219 s the clock stands behind owner 1, which read 119 s before"
    );
    stage.passes(Duration::from_secs(2));
    assert_eq!(
        failed(|| stage.park()).as_deref(),
        Some("owner 1 runs and has not read the clock for 120 s"),
        "at 221 s the stage fails for owner 1, which read at 100 s and never again"
    );
}

/// A loop that joins an owner's thread no more leaves the clock standing behind that owner's leave, so `park`
/// fails by the wall clock, 60 s behind the leave. The case sets the stage's wall clock, and owner 0 leaves at
/// 0 s. The first `park` stands at 55 s: it holds the clock and fails for no owner. The second stands at 61 s and
/// fails for owner 0. A stage that counts the 60 s from the first `park` that found the leave has counted 6 s by
/// then and returns. The case catches the panic of its last `park` alone, so a stage that fails at 55 s fails
/// the case.
#[test]
fn park_fails_behind_an_owner_that_left_and_whose_thread_the_loop_joins_no_more() {
    let stage = Stage::default();
    stage.passes(Duration::ZERO);
    let (_running, proof) = mpsc::channel();
    stage.leave_to_join(0, proof, None);
    stage.passes(Duration::from_secs(55));
    stage.park();
    assert_eq!(
        stage.now(),
        0,
        "premise: at 55 s behind the leave it holds the clock"
    );
    stage.passes(Duration::from_secs(6));
    assert_eq!(
        failed(|| stage.park()).as_deref(),
        Some("owner 0 left 60 s ago and the loop has not joined its thread"),
        "at 61 s behind the leave the stage fails for owner 0"
    );
}
