use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::super::siblings::Ask;
use super::*;
use crate::failover::records::VolumeId;
use crate::failover::report::Phase;
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Terms};
use crate::native::{DeviceLease, Environment, RangeTenure, registration_tests};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};

const S: u64 = 1_000_000;
const STEP_US: u64 = S / 10;
const OWNERS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Line {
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
}

/// `park` advances the clock by `STEP_US` when it finds `read[owner]` set for every running owner.
#[derive(Default)]
pub(crate) struct Stage {
    clock: AtomicU64,
    pub(crate) lines: Mutex<Vec<(u64, Line)>>,
    runs: [AtomicBool; OWNERS],
    read: [AtomicBool; OWNERS],
    lent: [AtomicBool; OWNERS],
    left: [Mutex<Option<(DeviceLease, RangeTenure)>>; OWNERS],
    tenures: [AtomicU64; OWNERS],
    leads: AtomicBool,
    siblings: std::sync::OnceLock<Siblings>,
    closing: AtomicBool,
    pub(crate) stop: AtomicBool,
    pub(crate) words: [AtomicBool; OWNERS],
    cells: [StatusCell; OWNERS],
}

impl Stage {
    pub(crate) fn now(&self) -> u64 {
        self.clock.load(Ordering::Acquire)
    }

    pub(crate) fn log(&self, line: Line) {
        self.lines.lock().unwrap().push((self.now(), line));
    }

    fn at(&self, line: Line) -> Option<u64> {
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

    fn read(&self, owner: usize) -> u64 {
        self.read[owner].store(true, Ordering::Release);
        std::thread::yield_now();
        self.now()
    }

    pub(crate) fn leave(&self, owner: usize) {
        self.runs[owner].store(false, Ordering::Release);
    }

    pub(crate) fn until(&self, owner: usize, done: impl Fn(u64) -> bool) {
        let began = Instant::now();
        while !done(self.read(owner)) {
            let stands = began.elapsed() > Duration::from_secs(120);
            assert!(!stands, "the case stands still");
        }
    }

    fn park(&self) {
        let behind = |owner: &usize| {
            let runs = self.runs[*owner].load(Ordering::Acquire);
            runs && !self.read[*owner].swap(false, Ordering::AcqRel)
        };
        if (0..OWNERS).filter(behind).count() == 0 {
            self.clock.fetch_add(STEP_US, Ordering::AcqRel);
        }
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
            stage.read[range].store(false, Ordering::Release);
            stage.runs[range].store(true, Ordering::Release);
            Seat {
                stage,
                range,
                tenure: stage.tenures[range].fetch_add(1, Ordering::AcqRel) + 1,
            }
        })
    }

    fn leads(&self) -> bool {
        self.stage.leads.load(Ordering::Acquire)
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
            (true, false) => Turn::Stopped,
        }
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
    pulse.seated();
    stage.log(Line::Seated(owner));
    let mut driver = Driver { seat, lease: None };
    driver.lease = Some(registration.range_attached(driver.tenure()));
    let served = status(incarnation, Phase::Serving);
    pulse.status(&served);
    stage.log(Line::Served(owner));
    if part.beside {
        stage.until(owner, |_| stage.at(Line::Served(1)).is_some());
    }
    if part.way == Way::Left {
        stage.leave(owner);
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
    if let Some(clean_us) = part.clean_us {
        let from = stage.now();
        stage.until(owner, |now| now >= from + clean_us);
        stage.log(Line::Cleaned(owner));
    }
    stage.leave(owner);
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
    let mut now_us = || stage.now();
    let mut park = || {
        script();
        stage.park();
    };
    let owners = Owners {
        holder,
        ranges,
        siblings: stage.siblings.get(),
        policy: policy(),
        time: &Source::INITIAL,
        stop: &stage.stop,
        now_us: &mut now_us,
        park: &mut park,
    };
    let ran = run(owners, body).unwrap();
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
        _ => Ended::Rerun,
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
            stage.stop.store(true, Ordering::Release);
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
    assert_eq!(over, Over::Closed);
}

#[test]
fn a_served_owner_silent_for_the_restart_grace_is_asked_to_stop_and_the_drive_closes_a_bound_later()
{
    silence(Way::Silent);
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
    let began_at = Instant::now();
    let mut script = || {
        let stands = began_at.elapsed() > Duration::from_secs(60);
        assert!(!stands, "the loop turns on with no owner left");
    };
    let (over, held) = ran_held(&stage, 2, &mut script, &body);
    let lines = stage.lines.lock().unwrap().clone();
    assert_eq!((over, held), (Over::Done, vec![]), "{lines:?}");
    assert_eq!(
        (stage.count(began(0)), stage.count(began(1))),
        (1, 1),
        "{lines:?}"
    );
    let closed = place(&lines, Line::Closed, "for good");
    let last = [0, 1].map(|owner| place(&lines, Line::Cleaned(owner), "for good"));
    assert!(last.iter().all(|ended| closed > *ended), "{lines:?}");
}

fn led(leads: bool, (leader, follower): (Way, Way), back_us: u64) -> (Over, Stage) {
    let stage = Stage::default();
    stage.leads.store(leads, Ordering::Release);
    let body = |start: Start<'_, Seat<'_>, u64>| {
        let first = start.ended.is_none();
        let out = stage.at(Line::Cleaned(1)).map(|ended| ended + back_us);
        if start.owner == 1 && !first && out.is_some_and(|until| stage.now() < until) {
            stage.log(Line::Began {
                owner: 1,
                entry: None,
                ended: start.ended,
            });
            stage.leave(1);
            return Ending {
                label: Some(Ended::Rerun),
                planned: false,
                unpublished: None,
                entry: start.entry,
                last: false,
                held: false,
                lost: false,
                done: false,
            };
        }
        let way = match (start.owner, first) {
            (0, _) => leader,
            (_, true) => follower,
            (_, false) => Way::Planned,
        };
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
    let mut script = || {
        let ended = [0, 1]
            .iter()
            .filter_map(|owner| stage.at(Line::Cleaned(*owner)));
        let late = ended
            .min()
            .is_some_and(|ended| stage.now() >= ended + 3 * RESTART_GRACE_US);
        if late && !stage.stop.swap(true, Ordering::AcqRel) {
            stage.log(Line::AskedAll);
        }
    };
    let over = ran(&stage, 2, &mut script, &body);
    (over, stage)
}

#[test]
fn the_end_of_the_owner_that_leads_ends_its_follower_and_starts_neither_again() {
    let (over, stage) = led(true, (Way::Lost, Way::Planned), 0);
    let lines = stage.lines.lock().unwrap().clone();
    assert_eq!(over, Over::Led, "{lines:?}");
    let starts = [0, 1].map(|owner| stage.count(began(owner)));
    assert_eq!(starts, [1, 1], "{lines:?}");
    assert!(
        stage.at(Line::Told(1)).is_some(),
        "the follower is told: {lines:?}"
    );
    assert_eq!(stage.at(Line::AskedAll), None, "{lines:?}");
}

#[test]
fn a_follower_back_within_one_restart_grace_leaves_the_owner_that_leads_serving() {
    let (over, stage) = led(true, (Way::Planned, Way::Lost), RESTART_GRACE_US / 2);
    let lines = stage.lines.lock().unwrap().clone();
    assert_eq!(over, Over::Requested, "{lines:?}");
    assert_eq!(stage.count(began(0)), 1, "{lines:?}");
    assert_eq!(stage.count(|line| *line == Line::Served(1)), 2, "{lines:?}");
}

#[test]
fn a_follower_out_past_one_restart_grace_ends_the_owner_that_leads() {
    let (over, stage) = led(true, (Way::Planned, Way::Lost), 2 * RESTART_GRACE_US);
    let lines = stage.lines.lock().unwrap().clone();
    assert_eq!(over, Over::Led, "{lines:?}");
    let time = |wanted: Line| lines[place(&lines, wanted, "a follower out")].0;
    let out = time(Line::Told(0)) - time(Line::Cleaned(1));
    let within = RESTART_GRACE_US..2 * RESTART_GRACE_US;
    assert!(
        within.contains(&out),
        "the leader is told {out} us behind it: {lines:?}"
    );
}

#[test]
fn control_owners_that_follow_nobody_outlive_the_first_one_s_end_and_a_sibling_out_past_the_grace()
{
    for ways in [(Way::Lost, Way::Planned), (Way::Planned, Way::Lost)] {
        let (over, stage) = led(false, ways, 2 * RESTART_GRACE_US);
        let lines = stage.lines.lock().unwrap().clone();
        assert_eq!(over, Over::Requested, "{ways:?}: {lines:?}");
    }
}

/// Range 1 stands down for an exit of range 0 once both serve, and the ask is taken back `hold_us` later. Range 1 then
/// opens, or with `opens` clear ends each start short of it. With `ends` range 0 ends in the hold. It returns the time
/// of the ask as well.
fn stood_down(hold_us: u64, (ends, opens): (bool, bool)) -> (Over, Stage, u64) {
    let stage = Stage::default();
    stage.leads.store(true, Ordering::Release);
    let siblings = stage.siblings.get_or_init(Siblings::default);
    let asked_at = AtomicU64::new(0);
    let body = |start: Start<'_, Seat<'_>, u64>| {
        if start.owner == 1 && start.ended.is_some() && !opens {
            stage.log(Line::Began {
                owner: 1,
                entry: None,
                ended: start.ended,
            });
            stage.leave(1);
            return Ending {
                label: Some(Ended::Rerun),
                planned: false,
                unpublished: None,
                entry: start.entry,
                last: false,
                held: false,
                lost: false,
                done: false,
            };
        }
        frame(&stage, start, PLANNED)
    };
    let mut script = || {
        let (now, from) = (stage.now(), asked_at.load(Ordering::Acquire));
        if from == 0 {
            if [0, 1]
                .iter()
                .all(|owner| stage.at(Line::Served(*owner)).is_some())
            {
                asked_at.store(now, Ordering::Release);
                siblings.ask(Ask::Moves);
                siblings.say(siblings.asked().unwrap(), true);
                stage.words[1].store(true, Ordering::Release);
            }
            return;
        }
        if ends && now >= from + hold_us / 2 {
            stage.words[0].store(true, Ordering::Release);
        } else if now >= from + hold_us {
            siblings.take_back();
        }
        let late = now >= from + hold_us + 2 * RESTART_GRACE_US;
        if late && !stage.stop.swap(true, Ordering::AcqRel) {
            stage.log(Line::AskedAll);
        }
    };
    let over = ran(&stage, 2, &mut script, &body);
    let asked = asked_at.load(Ordering::Acquire);
    (over, stage, asked)
}

/// OUT-HELD: a hold past the restart grace ends nobody, and the range starts once it is over.
#[test]
fn a_range_that_stood_down_starts_behind_the_hold_and_the_hold_costs_it_no_grace() {
    let hold = RESTART_GRACE_US + 10 * S;
    let (over, stage, asked) = stood_down(hold, (false, true));
    let lines = stage.lines.lock().unwrap().clone();
    assert_eq!(over, Over::Requested, "{lines:?}");
    assert_eq!(stage.count(began(0)), 1, "{lines:?}");
    let starts = stage.times(began(1));
    assert_eq!(starts.len(), 2, "{lines:?}");
    let behind = asked + hold..asked + hold + 5 * S;
    assert!(
        behind.contains(&starts[1]),
        "{starts:?} for {behind:?}: {lines:?}"
    );
}

/// The grace counts from the end of the hold: a hold of 59 s and then a range that never opens leave range 0 serving
/// for 60 s more, and no longer.
#[test]
fn a_range_that_never_opens_behind_a_hold_ends_the_owner_that_leads_one_grace_behind_the_hold() {
    let hold = 59 * S;
    let (over, stage, asked) = stood_down(hold, (false, false));
    let lines = stage.lines.lock().unwrap().clone();
    assert_eq!(over, Over::Led, "{lines:?}");
    let told = lines[place(&lines, Line::Told(0), "the leader")].0 - asked;
    let within = hold + RESTART_GRACE_US..hold + RESTART_GRACE_US + 5 * S;
    assert!(
        within.contains(&told),
        "told {told} us behind the ask: {lines:?}"
    );
    let first = stage.times(began(1))[1];
    assert!(first >= asked + hold, "no start in the hold: {lines:?}");
}

#[test]
fn the_end_of_the_owner_that_leads_ends_a_range_that_it_holds_out() {
    let (over, stage, _) = stood_down(20 * S, (true, true));
    let lines = stage.lines.lock().unwrap().clone();
    assert_eq!(over, Over::Led, "{lines:?}");
    let starts = [0, 1].map(|owner| stage.count(began(owner)));
    assert_eq!(starts, [1, 1], "{lines:?}");
    assert_eq!(stage.at(Line::AskedAll), None, "{lines:?}");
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
    const IDLE: u32 = 2_000;
    let stage = Stage::default();
    let (mut lines, mut idle) = (0, 0);
    let mut script = || {
        let logged = stage.count(|_| true);
        let ends = stage.count(|line| matches!(line, Line::Cleaned(_)));
        let begins = stage.count(|line| matches!(line, Line::Began { .. }));
        let quiet = logged == lines && begins == ends && ends >= 2;
        (lines, idle) = (logged, if quiet { idle + 1 } else { 0 });
        assert!(
            idle < IDLE,
            "no owner runs, none starts again, and the loop still turns 200 s later"
        );
    };
    let (_, held) = ran_held(&stage, 2, &mut script, &|start| {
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
    assert_eq!(held, [0]);
}
