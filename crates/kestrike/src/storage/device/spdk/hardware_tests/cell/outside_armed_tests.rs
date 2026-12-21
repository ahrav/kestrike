//! The probe pairs the cell's simulated device with `outside_arm::Arm` and records request outcomes and disk command completion times.

use super::ops::{Class, Local, Op, Ops, Outcome, Request, TURN_EXTENTS};
use super::outside_probe_tests::{SEED, asked};
use super::owner::{BUDGET, ENTRIES, GUARD, ROOTS, Shape, Storages, open};
use super::owner_tests::Scratch;
use super::shape::Record;
use super::sim::Sim;
use crate::storage::device::sim::{Captured, SimControl};
use crate::storage::outside_arm::{Arm, Command, Flight, FlushCost, Terms};
use crate::storage::outside_tape::{Tape, Volume, play_ahead};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::seeded::SplitMix64;
use crate::storage::{CommandToken, EXTENT_PAYLOAD, Operation, StorageCharges};

const METADATA: usize = 48;
const RAISED: usize = 1 << 44;
const EXTENT: u64 = 258_048;
/// A seek settles in 848 µs and the head passes a full extent in 970 µs; a queued command past a hole of 3,584 bytes waits 13 µs.
const MOVED_US: f64 = 500.0;

struct Sent {
    arrive_us: f64,
    token: CommandToken,
    command: Command,
}

thread_local! {
    static FLUSHES: std::cell::Cell<Option<Flushes>> = const { std::cell::Cell::new(None) };
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Flushes {
    None,
    Held,
    Every(f64),
}

#[derive(Debug, Clone, Copy)]
struct Flushed {
    began_us: f64,
    ended_us: f64,
    bytes: u64,
    /// `until_us` is the completion time of the last write the disk chose before the flush began.
    until_us: f64,
}

#[derive(Debug, Clone, Copy)]
struct Served {
    command: Command,
    positioned: bool,
    done_us: f64,
    /// `moved_us` is the time from the disk's choice of the command to its end, less its transfer.
    moved_us: f64,
}

#[derive(Debug, Clone, Copy)]
struct Start {
    at_us: f64,
    request: Request,
}

#[derive(Debug, Clone, Copy)]
struct End {
    start_us: f64,
    end_us: f64,
    outcome: Outcome,
}

struct Played {
    /// `ends[at]` is the end of the tape's request `at`.
    ends: Vec<End>,
    /// `served` lists the tape's commands in completion order.
    served: Vec<Served>,
    /// `most[0]` and `most[1]` are the largest counts of read and write commands held at once.
    most: [usize; 2],
}

struct Armed<'c, O> {
    ops: O,
    control: &'c SimControl,
    terms: Terms,
    arm: Arm,
    sent: Vec<Sent>,
    serving: Option<(f64, Sent, bool)>,
    waiting: bool,
    moved_us: f64,
    now: f64,
    served: Vec<Served>,
    most: [usize; 2],
    /// When `on` is false, `absorb` leaves each command with the device for completion at the device's next tick.
    on: bool,
    /// `quiesce` returns after `still` consecutive turns with no submit and no end.
    still: u32,
    /// `due` reports the storage's next wakeup time in microseconds. A value greater than `now` bounds the next time `play` passes to `reach`.
    due: Option<Box<dyn Fn() -> Option<f64> + 'c>>,
    apart: (u64, u64),
    flushes: Flushes,
    uncovered: Vec<CommandToken>,
    covered: Vec<CommandToken>,
    flushing: Option<f64>,
    flush_due: f64,
    flushed: Vec<Flushed>,
    /// `answered` counts the commands the disk's buffer answered.
    answered: u64,
    wrote_us: f64,
}

impl<O: Ops> Armed<'_, O> {
    fn new(ops: O, control: &SimControl, terms: Terms, stretch: f64) -> Armed<'_, O> {
        control.clear_capture();
        let asked = std::env::var("OUTSIDE_ARMED_FLUSHES").unwrap_or_default();
        let flushes = FLUSHES.get().unwrap_or(match asked.as_str() {
            "" | "none" => Flushes::None,
            "held" => Flushes::Held,
            period => Flushes::Every(period.parse().expect("a flush period in microseconds")),
        });
        let now = control.now() as f64;
        Armed {
            flushes,
            uncovered: Vec::new(),
            covered: Vec::new(),
            flushing: None,
            flush_due: match flushes {
                Flushes::Every(period) => now + period,
                _ => f64::INFINITY,
            },
            flushed: Vec::new(),
            answered: 0,
            wrote_us: f64::NEG_INFINITY,
            ops,
            control,
            terms,
            arm: Arm::new(terms, stretch),
            sent: Vec::new(),
            serving: None,
            waiting: true,
            moved_us: 0.0,
            now: control.now() as f64,
            served: Vec::new(),
            most: [0; 2],
            on: true,
            still: 16,
            due: None,
            apart: (0, 0),
        }
    }

    /// `absorb` returns the count of commands the volume submitted since the last call and their device ranges. With `on` set it holds each of them on the device and queues it for the disk at `now + behind_us`.
    fn absorb(&mut self, ranges: &mut Vec<(u64, u64, bool)>) -> usize {
        let capture = self.control.capture();
        assert!(!capture.overflow, "the capture's bound");
        let mut taken = 0;
        for event in capture.events {
            let Captured::Submitted {
                token,
                operation,
                device,
                ..
            } = event
            else {
                continue;
            };
            let write = operation == Operation::Write;
            ranges.push((device.start(), device.end(), write));
            taken += 1;
            let apart = self.apart.0 <= device.start() && device.start() < self.apart.1;
            if self.on && !apart {
                self.control.hold(token);
                self.sent.push(Sent {
                    arrive_us: self.now + self.terms.behind_us,
                    token,
                    command: Command {
                        start: device.start(),
                        bytes: (device.end() - device.start()) as u32,
                        write,
                    },
                });
            }
        }
        self.control.clear_capture();
        let mut held = [0usize; 2];
        for sent in (self.sent.iter()).chain(self.serving.iter().map(|(_, sent, _)| sent)) {
            held[usize::from(sent.command.write)] += 1;
        }
        self.most = [self.most[0].max(held[0]), self.most[1].max(held[1])];
        taken
    }

    /// `choose` starts the idle disk on the queued command that `outside_tape`'s `serve` picks at `now`.
    fn choose(&mut self) {
        if self.serving.is_some() {
            return;
        }
        let now = self.now;
        if !matches!(self.sent.first(), Some(sent) if sent.arrive_us <= now) {
            self.waiting = true;
            return;
        }
        let leave = match self.waiting {
            true => now + self.terms.idle_us,
            false => now,
        };
        self.waiting = false;
        let reach = self.sent.len().min(self.terms.held);
        let formed = self.terms.linger_us > 0.0 || self.terms.segments > 0;
        let (mut pick, mut least, mut from) = (0, f64::INFINITY, leave);
        for (at, sent) in self.sent[..reach].iter().enumerate() {
            if sent.arrive_us > now {
                break;
            }
            let (positioning, begin) = match self.arm.through(now, sent.command.start) {
                _ if self.arm.holds(sent.command) => (0.0, now),
                Some(wait) => (wait, now),
                None if self.arm.follows(now, sent.command) => (0.0, now),
                None if formed => {
                    let left = self.arm.leaves(leave);
                    (self.arm.positioning(left, sent.command.start), leave)
                }
                None => (self.arm.positioning(leave, sent.command.start), leave),
            };
            if positioning < least {
                (pick, least, from) = (at, positioning, begin);
            }
        }
        let awaited = (self.sent.iter())
            .position(|sent| sent.arrive_us > now && self.arm.awaits(sent.arrive_us, sent.command));
        let mut start = now;
        if let (true, Some(at)) = (least > 0.0, awaited) {
            (pick, least, start) = (at, 0.0, self.sent[at].arrive_us);
        }
        let sent = self.sent.remove(pick);
        let begin = if least > 0.0 { from } else { start };
        let answered = self.arm.holds(sent.command);
        let (done, positioned) = self.arm.serve(begin, sent.command);
        self.answered += u64::from(answered);
        if sent.command.write {
            self.wrote_us = done;
        }
        let transfer = f64::from(sent.command.bytes) / self.terms.track_bytes * self.terms.turn_us;
        self.moved_us = done - now - transfer;
        self.serving = Some((done, sent, positioned));
    }

    fn next(&self) -> Option<f64> {
        let disk = match &self.serving {
            Some((done, _, _)) => Some(*done),
            None => self.sent.first().map(|sent| sent.arrive_us),
        };
        let flush = match self.flushes {
            Flushes::Every(_) if disk.is_some() || self.arm.unflushed > 0 => Some(self.flush_due),
            _ => self.flushing,
        };
        match (disk, flush) {
            (Some(disk), Some(flush)) => Some(disk.min(flush)),
            (disk, flush) => disk.or(flush),
        }
    }

    fn flush(&mut self) {
        let bytes = self.arm.unflushed;
        let began_us = self.now;
        let ended_us = self.arm.flush(began_us + self.terms.behind_us);
        self.flushed.push(Flushed {
            began_us,
            ended_us,
            bytes,
            until_us: self.wrote_us,
        });
        self.flushing = Some(ended_us);
    }

    fn flushes(&mut self) {
        if matches!(self.flushing, Some(end) if end <= self.now) {
            self.flushing = None;
            for token in self.covered.drain(..) {
                self.control.release(token);
            }
        }
        match self.flushes {
            Flushes::None => {}
            Flushes::Held => {
                let served = self.serving.iter().map(|(_, sent, _)| sent);
                let stands = served.chain(&self.sent).any(|sent| sent.command.write);
                if self.flushing.is_none() && !self.uncovered.is_empty() && !stands {
                    self.covered.append(&mut self.uncovered);
                    self.flush();
                }
            }
            Flushes::Every(period) => {
                if self.flush_due <= self.now {
                    if self.arm.unflushed > 0 {
                        self.flush();
                    }
                    assert_eq!(self.arm.unflushed, 0, "bytes stand behind a due flush");
                }
                while self.flush_due <= self.now {
                    self.flush_due += period;
                }
            }
        }
    }

    /// `reach` moves the model's time and the device's clock to `to` and releases the command in service once its time is reached.
    fn reach(&mut self, to: f64) {
        self.now = self.now.max(to);
        let clock = (self.now.ceil() as u64).max(self.control.now());
        self.control.advance_to(clock);
        if matches!(self.serving, Some((done, _, _)) if done <= self.now) {
            let (done_us, sent, positioned) = self.serving.take().expect("a service");
            match self.flushes == Flushes::Held && sent.command.write {
                true => self.uncovered.push(sent.token),
                false => self.control.release(sent.token),
            }
            self.served.push(Served {
                command: sent.command,
                positioned,
                moved_us: self.moved_us,
                done_us,
            });
        }
        self.flushes();
    }

    fn delivered(&self) -> usize {
        self.control.delivered(Operation::Read) + self.control.delivered(Operation::Write)
    }

    /// `quiesce` runs the storage's turns at the model's present time until `still` turns in a row deliver no completion, submit no command and end no request.
    fn quiesce(&mut self, ended: &mut Vec<(u64, Outcome)>, ranges: &mut Vec<(u64, u64, bool)>) {
        let (mut still, mut turns) = (0, 0u32);
        while still < self.still {
            let before = (ended.len(), self.delivered());
            self.ops.poll();
            let mut taken = self.absorb(ranges);
            self.ops.settle(ended);
            taken += self.absorb(ranges);
            still = match taken == 0 && before == (ended.len(), self.delivered()) {
                true => still + 1,
                false => 0,
            };
            turns += 1;
            assert!(turns < 65_536, "a quiesce of 65,536 turns");
            if let Some(failure) = self.ops.failed() {
                panic!("{failure}");
            }
        }
    }
}

trait Drive {
    fn load(&mut self, id: u64, request: Request) -> Vec<(u64, u64)>;
    fn play(&mut self, tape: &[Start]) -> Played;
    fn paced(&mut self, tape: &[Start], flight: usize) -> Played;
    fn rest(&mut self);
    fn flushed(&self) -> &[Flushed];
    fn held(&self) -> bool;
    fn answered(&self) -> u64;
    fn set_still(&mut self, still: u32);
}

impl<O: Ops> Drive for Armed<'_, O> {
    /// `load` runs one fill with the device ending each command at its next tick and returns the device ranges of the fill's writes.
    fn load(&mut self, id: u64, request: Request) -> Vec<(u64, u64)> {
        let on = std::mem::replace(&mut self.on, false);
        let (mut ended, mut ranges) = (Vec::new(), Vec::new());
        ended.extend(self.ops.start(id, request).map(|outcome| (id, outcome)));
        self.absorb(&mut ranges);
        let mut turns = 0u32;
        while ended.is_empty() {
            self.ops.poll();
            self.absorb(&mut ranges);
            self.ops.settle(&mut ended);
            self.absorb(&mut ranges);
            turns += 1;
            assert!(turns < 1 << 20, "{request:?}");
        }
        assert_eq!(ended[0].1, Outcome::Acked, "{request:?}");
        self.on = on;
        let written = ranges.into_iter().filter(|range| range.2);
        written.map(|(start, end, _)| (start, end)).collect()
    }

    /// `play` starts each request of `tape` at its time and runs the disk until every request has ended.
    fn play(&mut self, tape: &[Start]) -> Played {
        self.paced(tape, usize::MAX)
    }

    /// `paced` starts requests in tape order when their scheduled time has arrived and fewer than `flight` requests are outstanding. It runs until every request ends. `start_us` records the scheduled time (`base + at_us`) even when dispatch occurs later.
    fn paced(&mut self, tape: &[Start], flight: usize) -> Played {
        let (base, from) = (self.now, self.served.len());
        self.most = [0; 2];
        let mut ends: Vec<Option<End>> = vec![None; tape.len()];
        let (mut ended, mut ranges) = (Vec::new(), Vec::new());
        let (mut at, mut out) = (0, 0usize);
        loop {
            while at < tape.len() && out < flight && base + tape[at].at_us <= self.now {
                let start_us = base + tape[at].at_us;
                match self.ops.start(at as u64, tape[at].request) {
                    Some(outcome) => {
                        ends[at] = Some(End {
                            start_us,
                            end_us: self.now,
                            outcome,
                        });
                    }
                    None => out += 1,
                }
                self.absorb(&mut ranges);
                at += 1;
            }
            self.quiesce(&mut ended, &mut ranges);
            let freed = ended.len();
            for (id, outcome) in ended.drain(..) {
                let id = id as usize;
                ends[id] = Some(End {
                    start_us: base + tape[id].at_us,
                    end_us: self.now,
                    outcome,
                });
            }
            out -= freed;
            ranges.clear();
            if freed > 0 && at < tape.len() && base + tape[at].at_us <= self.now {
                continue;
            }
            self.choose();
            let arrival = match out < flight {
                true => tape.get(at).map(|start| base + start.at_us),
                false => None,
            };
            let due = (self.due.as_ref())
                .and_then(|due| due())
                .filter(|&due| due > self.now);
            let next = match (self.next(), arrival) {
                (Some(disk), Some(arrival)) => Some(disk.min(arrival)),
                (Some(time), None) | (None, Some(time)) => Some(time),
                (None, None) => None,
            };
            let next = match (next, due) {
                (Some(next), Some(due)) => next.min(due),
                (Some(time), None) | (None, Some(time)) => time,
                (None, None) => break,
            };
            self.reach(next);
        }
        let ends = ends.into_iter().enumerate();
        Played {
            ends: ends
                .map(|(at, end)| end.unwrap_or_else(|| panic!("request {at} has no end")))
                .collect(),
            served: self.served.split_off(from),
            most: self.most,
        }
    }

    fn rest(&mut self) {
        self.reach(self.now + 1e6);
        self.on = false;
        self.quiesce(&mut Vec::new(), &mut Vec::new());
        self.on = true;
    }

    fn flushed(&self) -> &[Flushed] {
        &self.flushed
    }

    fn held(&self) -> bool {
        self.flushes == Flushes::Held
    }

    fn answered(&self) -> u64 {
        self.answered
    }

    fn set_still(&mut self, still: u32) {
        self.still = still;
    }
}

/// `(start, end, key)`: one run of device bytes that the fill of `key` wrote.
type Place = (u64, u64, u64);

fn merged(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    ranges.sort_unstable();
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for (start, end) in ranges {
        match runs.last_mut() {
            Some(last) if last.1 == start => last.1 = end,
            _ => runs.push((start, end)),
        }
    }
    runs
}

fn request(op: Op, key: u64) -> Request {
    Request {
        op,
        key,
        version: 1,
        class: 0,
    }
}

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    let read = std::env::var(name).ok().and_then(|text| text.parse().ok());
    read.unwrap_or(default)
}

fn shape_of(extents: u64, keys: u64, record: Option<&str>) -> Shape {
    let class = Class {
        metadata: METADATA,
        body: (extents * EXTENT_PAYLOAD) as usize - METADATA,
    };
    let mut shape = Shape {
        bytes: 1 << 40,
        keys: keys + 16,
        classes: vec![class],
        concurrency: 8,
        record: record.map(|text| Record::parse(text.as_bytes()).expect("a shape record")),
        cpus: None,
    };
    let prefix = shape.layout().expect("a layout").units * 4096;
    let payload = keys * extents * EXTENT * 5 / 4 + (64 << 20);
    shape.bytes = (prefix + payload).next_multiple_of(1 << 20);
    shape
}

/// `bench` opens a pool for `objects + spare` objects of `extents` extents under `record`, fills keys `0..objects` one at a time, and calls `work` with the drive under the disk of `terms` and the fills' places sorted by start.
fn bench(
    extents: u64,
    (objects, spare): (u64, u64),
    record: Option<&str>,
    terms: Terms,
    work: &mut dyn FnMut(&mut dyn Drive, &[Place]),
) {
    let shape = shape_of(extents, objects + spare, record);
    pooled(&shape, objects, (terms, 1.0), work);
}

fn pooled(
    shape: &Shape,
    objects: u64,
    terms: (Terms, f64),
    work: &mut dyn FnMut(&mut dyn Drive, &[Place]),
) {
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, shape);
    super::owner::zero(&mut rig, scratch.path(), shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let control = rig.control().cloned().expect("an attached disk");
    let classes = shape.classes.clone();
    let local = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
    let mut armed = Armed::new(local, &control, terms.0, terms.1);
    let mut places: Vec<Place> = Vec::new();
    for key in 0..objects {
        let fill = Request {
            class: (key % classes.len() as u64) as usize,
            ..request(Op::Fill, key)
        };
        let runs = merged(armed.load(key, fill));
        places.extend(runs.into_iter().map(|(start, end)| (start, end, key)));
    }
    places.sort_unstable();
    work(&mut armed, &places);
    BUDGET.with(|budget| budget.set(None));
    GUARD.with(|guard| guard.set(None));
}

fn key_at(places: &[Place], at: u64) -> Option<u64> {
    let index = places.partition_point(|place| place.0 <= at);
    let place = places.get(index.checked_sub(1)?)?;
    (at < place.1).then_some(place.2)
}

#[derive(Debug, Clone, Copy, Default)]
struct Got {
    wait_us: f64,
    first_us: f64,
    positionings: u32,
    /// `moves` counts the commands whose `moved_us` is above `MOVED_US`.
    moves: u32,
    commands: u32,
}

/// `gets` gives each get of `tape` its wait, the wait to its first served command, and the count and positionings of the read commands served inside its key's places.
fn gets(played: &Played, tape: &[Start], places: &[Place]) -> Vec<Got> {
    let reads = tape.iter().enumerate();
    let by_key: std::collections::HashMap<u64, usize> = reads
        .filter(|(_, start)| start.request.op == Op::Get)
        .map(|(at, start)| (start.request.key, at))
        .collect();
    let mut got = vec![Got::default(); tape.len()];
    for (at, end) in played.ends.iter().enumerate() {
        got[at].wait_us = end.end_us - end.start_us;
    }
    for served in played.served.iter().filter(|served| !served.command.write) {
        let key = key_at(places, served.command.start);
        let Some(&at) = key.and_then(|key| by_key.get(&key)) else {
            continue;
        };
        if got[at].commands == 0 {
            got[at].first_us = served.done_us - played.ends[at].start_us;
        }
        got[at].commands += 1;
        got[at].positionings += u32::from(served.positioned);
        got[at].moves += u32::from(served.moved_us > MOVED_US);
    }
    got
}

fn quantile(values: &mut [f64], share: f64) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    match values.is_empty() {
        true => f64::NAN,
        false => values[((share * values.len() as f64) as usize).min(values.len() - 1)],
    }
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (mut sum, mut count) = (0.0, 0u64);
    for value in values {
        sum += value;
        count += 1;
    }
    sum / count.max(1) as f64
}

/// `pieces` cuts the places of `key` at every `EXTENT` bytes and then into commands of `piece` bytes.
fn pieces(places: &[Place], key: u64, piece: u32) -> Vec<Command> {
    let mut commands = Vec::new();
    for &(from, to, _) in places.iter().filter(|place| place.2 == key) {
        let mut at = from;
        while at < to {
            let extent_end = (at + EXTENT).min(to);
            while at < extent_end {
                let bytes = (extent_end - at).min(u64::from(piece)) as u32;
                commands.push(Command {
                    start: at,
                    bytes,
                    write: false,
                });
                at += u64::from(bytes);
            }
        }
    }
    commands
}

/// `issued` returns the read commands the disk served inside the places of each get of `tape`, each get's commands sorted by start.
fn issued(played: &Played, tape: &[Start], places: &[Place]) -> Vec<Vec<Command>> {
    let by_key: std::collections::HashMap<u64, usize> = (tape.iter().enumerate())
        .map(|(at, start)| (start.request.key, at))
        .collect();
    let mut commands = vec![Vec::new(); tape.len()];
    for served in played.served.iter().filter(|served| !served.command.write) {
        let key = key_at(places, served.command.start);
        if let Some(&at) = key.and_then(|key| by_key.get(&key)) {
            commands[at].push(served.command);
        }
    }
    for held in &mut commands {
        held.sort_unstable_by_key(|command| command.start);
    }
    commands
}

/// `modelled` plays the gets of `tape` on `outside_tape`'s player, get `at` as `commands[at]`, and returns the mean count of positioned commands a get, the mean wait and the 99th of a hundred of the waits.
fn modelled(
    tape: &[Start],
    commands: &[Vec<Command>],
    (reads, ahead): (usize, u32),
    terms: Terms,
) -> (f64, f64, f64) {
    let (mut all, mut ends, mut arrive_us) = (Vec::new(), Vec::new(), Vec::new());
    for (start, held) in tape.iter().zip(commands) {
        all.extend_from_slice(held);
        ends.push(all.len());
        arrive_us.push(start.at_us);
    }
    let flight = Flight {
        requests: 8,
        reads,
        writes: 1,
        fill: 1,
    };
    let tape = Tape {
        commands: &all,
        ends: &ends,
        arrive_us: &arrive_us,
    };
    let played = play_ahead(terms, Volume::one(1.0), flight, ahead, tape);
    let ended = || played.ended.iter().map(|(_, ended)| ended);
    let mut waits: Vec<f64> = ended().map(|ended| ended.wait_us).collect();
    (
        mean(ended().map(|ended| f64::from(ended.positionings))),
        mean(waits.iter().copied()),
        quantile(&mut waits, 0.99),
    )
}

fn record_of(buffer: u32, reads: usize, ahead: u32) -> String {
    let table = (reads + 8).max(16);
    format!(
        r#"{{"read_ops":8,"read_commands":{reads},"read_ahead":{ahead},"buffer_bytes":{buffer},"table_depth":{table},"metadata_commands":1}}"#
    )
}

fn shuffled(count: u64, seed: u64) -> Vec<u64> {
    let mut keys: Vec<u64> = (0..count).collect();
    let mut draws = SplitMix64::new(seed);
    for at in (1..keys.len()).rev() {
        keys.swap(at, (draws.next_u64() % (at as u64 + 1)) as usize);
    }
    keys
}

fn grouped(keys: &[u64], group: usize, gap_us: f64) -> Vec<Start> {
    let starts = keys.iter().enumerate();
    starts
        .map(|(at, &key)| Start {
            at_us: (at / group) as f64 * gap_us,
            request: request(Op::Get, key),
        })
        .collect()
}

fn asked_terms() -> Terms {
    let fitted = Terms::fitted();
    Terms {
        skip: setting("OUTSIDE_ARMED_SKIP", fitted.skip),
        strict: setting("OUTSIDE_ARMED_STRICT", fitted.strict),
        behind_us: setting("OUTSIDE_ARMED_BEHIND", fitted.behind_us),
        held: setting("OUTSIDE_ARMED_HELD", fitted.held),
        early_us: setting("OUTSIDE_ARMED_EARLY", fitted.early_us),
        linger_us: setting("OUTSIDE_ARMED_LINGER", fitted.linger_us),
        segments: setting("OUTSIDE_ARMED_SEGMENTS", fitted.segments),
        flush: match setting("OUTSIDE_ARMED_FLUSH_SETS", 0u8) {
            0 => FlushCost::Drain,
            _ => FlushCost::Sets,
        },
        ..fitted
    }
}

/// `(name, buffer bytes, read commands)`; a count of 0 read commands stands for the read operations times `1 + read_ahead`.
const FORMS: [(&str, u32, usize); 5] = [
    ("extent", 262_144, 0),
    ("extent-4", 262_144, 4),
    ("128k", 131_072, 0),
    ("16k", 16_384, 0),
    ("16k-4", 16_384, 4),
];

const ARRIVALS: [(&str, usize, f64); 3] =
    [("alone", 1, 1e6), ("pairs", 2, 4e6), ("eights", 8, 60e6)];

#[derive(Debug, Clone, Copy)]
struct Read {
    gets: usize,
    hits: usize,
    commands: f64,
    flags: f64,
    moves: f64,
    most: u32,
    least: u32,
    /// `hole` is the largest count of bytes between the end of one issued command of a get and the start of its next.
    hole: Option<u64>,
    mean_us: f64,
    p99_us: f64,
    first_p50_us: f64,
    held: usize,
    /// `model` is [`modelled`]'s reading of the tape with each get as [`pieces`] of its places.
    model: (f64, f64, f64),
    /// `replay` is [`modelled`]'s reading of the tape with each get as the commands [`issued`] for it.
    replay: (f64, f64, f64),
}

fn read_gets(
    drive: &mut dyn Drive,
    places: &[Place],
    tape: &[Start],
    (buffer, reads, ahead): (u32, usize, u32),
    terms: Terms,
) -> Read {
    let played = drive.play(tape);
    let got = gets(&played, tape, places);
    if std::env::var_os("OUTSIDE_ARMED_TRACE").is_some() {
        let worst = (0..got.len()).max_by_key(|&at| got[at].moves).unwrap_or(0);
        let (from, to) = (played.ends[worst].start_us, played.ends[worst].end_us);
        println!(
            "ARMED worst key={} moves={} from_us={from:.1} to_us={to:.1}",
            tape[worst].request.key, got[worst].moves
        );
        let during = |served: &&Served| from <= served.done_us && served.done_us <= to;
        for served in played.served.iter().filter(during).take(160) {
            println!(
                "ARMED served start={} bytes={} write={} positioned={} moved_us={:.1} done_us={:.1} key={:?}",
                served.command.start,
                served.command.bytes,
                served.command.write,
                served.positioned,
                served.moved_us,
                served.done_us,
                key_at(places, served.command.start),
            );
        }
    }
    let held = issued(&played, tape, places);
    let mut waits: Vec<f64> = got.iter().map(|got| got.wait_us).collect();
    let mut firsts: Vec<f64> = got.iter().map(|got| got.first_us).collect();
    let cut: Vec<Vec<Command>> = (tape.iter())
        .map(|start| pieces(places, start.request.key, buffer))
        .collect();
    Read {
        gets: tape.len(),
        hits: (played.ends.iter())
            .filter(|end| end.outcome == Outcome::Hit)
            .count(),
        commands: mean(got.iter().map(|got| f64::from(got.commands))),
        flags: mean(got.iter().map(|got| f64::from(got.positionings))),
        moves: mean(got.iter().map(|got| f64::from(got.moves))),
        most: got.iter().map(|got| got.moves).max().unwrap_or(0),
        least: got.iter().map(|got| got.moves).min().unwrap_or(0),
        hole: (held.iter())
            .flat_map(|commands| commands.windows(2))
            .map(|pair| pair[1].start - pair[0].start - u64::from(pair[0].bytes))
            .max(),
        mean_us: mean(waits.iter().copied()),
        p99_us: quantile(&mut waits, 0.99),
        first_p50_us: quantile(&mut firsts, 0.5),
        held: played.most[0],
        model: modelled(tape, &cut, (reads, ahead), terms),
        replay: modelled(tape, &held, (reads, ahead), terms),
    }
}

/// One line for each form, count ahead and arrival: the gets' commands, moves and waits on the armed device beside [`modelled`]'s two readings of the same tape.
#[test]
fn outside_probe_prints_gets_of_several_extents_on_the_arm() {
    if !asked() {
        return;
    }
    let objects: u64 = setting("OUTSIDE_ARMED_OBJECTS", 400);
    let extents: u64 = setting("OUTSIDE_ARMED_EXTENTS", 17);
    let only = std::env::var("OUTSIDE_ARMED_FORMS").ok();
    let aheads = std::env::var("OUTSIDE_ARMED_AHEADS").unwrap_or_else(|_| "0,1,3,7".to_owned());
    let still: u32 = setting("OUTSIDE_ARMED_STILL", 16);
    let terms = asked_terms();
    let keys = shuffled(objects, setting("OUTSIDE_ARMED_SEED", 41));
    for (name, buffer, reads) in FORMS {
        if (only.as_deref()).is_some_and(|only| only.split(',').all(|form| form != name)) {
            continue;
        }
        for ahead in aheads.split(',') {
            let ahead: u32 = ahead.parse().expect("a count ahead");
            let reads = match setting("OUTSIDE_ARMED_READS", reads) {
                0 => 8 * (1 + ahead as usize),
                reads => reads,
            };
            let record = record_of(buffer, reads, ahead);
            bench(
                extents,
                (objects, 0),
                Some(&record),
                terms,
                &mut |drive, places| {
                    drive.set_still(still);
                    let runs = places.len() as f64 / objects as f64;
                    for (arrive, group, gap_us) in ARRIVALS {
                        let tape = grouped(&keys, group, gap_us);
                        let read = read_gets(drive, places, &tape, (buffer, reads, ahead), terms);
                        println!(
                            "ARMED gets form={name} ahead={ahead} reads={reads} skip={} strict={} behind_us={} arrive={arrive} gets={} hits={} runs_an_object={runs:.3} hole={:?} commands={:.1} moves={:.3} most={} flags={:.3} mean_ms={:.2} p99_ms={:.2} first_p50_ms={:.2} held_reads={} model_flags={:.3} model_mean_ms={:.2} model_p99_ms={:.2} replay_flags={:.3} replay_mean_ms={:.2} replay_p99_ms={:.2}",
                            terms.skip,
                            terms.strict,
                            terms.behind_us,
                            read.gets,
                            read.hits,
                            read.hole,
                            read.commands,
                            read.moves,
                            read.most,
                            read.flags,
                            read.mean_us / 1e3,
                            read.p99_us / 1e3,
                            read.first_p50_us / 1e3,
                            read.held,
                            read.model.0,
                            read.model.1 / 1e3,
                            read.model.2 / 1e3,
                            read.replay.0,
                            read.replay.1 / 1e3,
                            read.replay.2 / 1e3,
                        );
                    }
                },
            );
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Beside {
    trials: u32,
    get_us: f64,
    get_moves: f64,
    fill_us: f64,
    writes: f64,
    write_moves: f64,
    runs: f64,
    held: usize,
    /// `after_us` and `after_moves` are the wait and the moves of a get that reads a filled object alone once the trial has ended.
    after_us: f64,
    after_moves: f64,
}

/// `beside` plays `trials` tapes of two gets and `fills` fills that start together, and sums each trial's figures by the get, by the fill and by the later get of a filled object.
fn beside(
    drive: &mut dyn Drive,
    places: &[Place],
    keys: &mut std::slice::Iter<'_, u64>,
    (fills, trials): (u64, u32),
    fresh: &mut u64,
) -> Beside {
    let mut sum = Beside::default();
    for _ in 0..trials {
        let mut tape: Vec<Start> = (keys.by_ref().take(2))
            .map(|&key| Start {
                at_us: 0.0,
                request: request(Op::Get, key),
            })
            .collect();
        let filled: Vec<u64> = (*fresh..*fresh + fills).collect();
        *fresh += fills;
        tape.extend(filled.iter().map(|&key| Start {
            at_us: 0.0,
            request: request(Op::Fill, key),
        }));
        let played = drive.play(&tape);
        let got = gets(&played, &tape, places);
        for (at, end) in played.ends.iter().enumerate() {
            match tape[at].request.op {
                Op::Get => {
                    assert_eq!(end.outcome, Outcome::Hit, "{:?}", tape[at].request);
                    sum.get_us += got[at].wait_us / 2.0;
                    sum.get_moves += f64::from(got[at].moves) / 2.0;
                }
                _ => {
                    assert_eq!(end.outcome, Outcome::Acked, "{:?}", tape[at].request);
                    sum.fill_us += got[at].wait_us / fills as f64;
                }
            }
        }
        let written = || played.served.iter().filter(|served| served.command.write);
        let ranges = written().map(|served| {
            let start = served.command.start;
            (start, start + u64::from(served.command.bytes))
        });
        let wrote = merged(ranges.collect());
        if fills > 0 {
            sum.writes += written().count() as f64 / fills as f64;
            sum.write_moves += written()
                .filter(|served| served.moved_us > MOVED_US)
                .count() as f64
                / fills as f64;
            sum.runs += wrote.len() as f64 / fills as f64;
        }
        sum.held = sum.held.max(played.most[1]);
        let mut held: Vec<Place> = places.to_vec();
        for &key in &filled {
            let tape = [Start {
                at_us: 0.0,
                request: request(Op::Get, key),
            }];
            let played = drive.play(&tape);
            assert_eq!(played.ends[0].outcome, Outcome::Hit, "the filled key {key}");
            let reads = played.served.iter().filter(|served| !served.command.write);
            held.extend(reads.map(|served| {
                let start = served.command.start;
                (start, start + u64::from(served.command.bytes), key)
            }));
            held.sort_unstable();
            let after = gets(&played, &tape, &held)[0];
            sum.after_us += after.wait_us / fills as f64;
            sum.after_moves += f64::from(after.moves) / fills as f64;
            held.clear();
            held.extend_from_slice(places);
        }
        sum.trials += 1;
    }
    sum
}

/// One line for each form, count ahead and count of fills: two gets and the fills start together on the armed device.
#[test]
fn outside_probe_prints_fills_of_several_extents_beside_gets_on_the_arm() {
    if !asked() {
        return;
    }
    let objects: u64 = setting("OUTSIDE_ARMED_OBJECTS", 400);
    let extents: u64 = setting("OUTSIDE_ARMED_EXTENTS", 17);
    let trials: u32 = setting("OUTSIDE_ARMED_TRIALS", 60);
    let turn: u32 = setting("OUTSIDE_ARMED_TURN", 0);
    let only = std::env::var("OUTSIDE_ARMED_FORMS").ok();
    let aheads = std::env::var("OUTSIDE_ARMED_AHEADS").unwrap_or_else(|_| "0,1".to_owned());
    let terms = asked_terms();
    let keys = shuffled(objects, setting("OUTSIDE_ARMED_SEED", 43));
    TURN_EXTENTS.with(|setting| setting.set(turn));
    for (name, buffer, reads) in FORMS {
        if (only.as_deref()).is_some_and(|only| only.split(',').all(|form| form != name)) {
            continue;
        }
        for ahead in aheads.split(',') {
            let ahead: u32 = ahead.parse().expect("a count ahead");
            let reads = match setting("OUTSIDE_ARMED_READS", reads) {
                0 => 8 * (1 + ahead as usize),
                reads => reads,
            };
            let record = record_of(buffer, reads, ahead);
            let spare = 3 * u64::from(trials);
            bench(
                extents,
                (objects, spare),
                Some(&record),
                terms,
                &mut |drive, places| {
                    let mut keys = keys.iter();
                    let mut fresh = objects;
                    for fills in 0..3 {
                        let sum = beside(drive, places, &mut keys, (fills, trials), &mut fresh);
                        let each = f64::from(sum.trials);
                        println!(
                            "ARMED beside form={name} ahead={ahead} reads={reads} skip={} strict={} turn={turn} fills={fills} trials={} get_ms={:.2} get_moves={:.3} fill_ms={:.2} writes={:.1} write_moves={:.3} written_runs={:.3} held_writes={} after_ms={:.2} after_moves={:.3}",
                            terms.skip,
                            terms.strict,
                            sum.trials,
                            sum.get_us / each / 1e3,
                            sum.get_moves / each,
                            sum.fill_us / each / 1e3,
                            sum.writes / each,
                            sum.write_moves / each,
                            sum.runs / each,
                            sum.held,
                            sum.after_us / each / 1e3,
                            sum.after_moves / each,
                        );
                    }
                },
            );
        }
    }
    TURN_EXTENTS.with(|setting| setting.set(0));
}

/// One line for each plan of `OUTSIDE_ARMED_PLANS`, a list of `name:keys:largest_bytes:entries:roots` in which an `entries` or a `roots` of 0 keeps the cell's rule: the layout and the charges of a pool of `OUTSIDE_ARMED_DISK` bytes, or the plan's refusal.
#[test]
fn outside_probe_prints_the_plan_of_a_disk_of_objects_above_one_extent() {
    let plans = std::env::var("OUTSIDE_ARMED_PLANS").unwrap_or_default();
    if !asked() || plans.is_empty() {
        return;
    }
    let disk: u64 = setting("OUTSIDE_ARMED_DISK", 13_980_000_000_000);
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    for plan in plans.split(',') {
        let parts: Vec<&str> = plan.split(':').collect();
        let [name, keys, largest, entries, roots] = parts[..] else {
            panic!("a plan: {plan}");
        };
        let number = |text: &str| text.parse::<u64>().unwrap_or_else(|_| panic!("{plan}"));
        let (keys, largest) = (number(keys), number(largest));
        let (entries, roots) = (number(entries), number(roots));
        ENTRIES.with(|setting| setting.set((entries > 0).then_some(entries)));
        ROOTS.with(|setting| setting.set((roots > 0).then_some(roots as usize)));
        let shape = Shape {
            bytes: disk / 4096 * 4096,
            keys,
            classes: vec![Class {
                metadata: METADATA,
                body: largest as usize - METADATA,
            }],
            concurrency: 8,
            record: None,
            cpus: None,
        };
        let head = format!(
            "name={name} disk={disk} keys={keys} largest={largest} entries_set={entries} roots_set={roots}"
        );
        let attach = |warm: bool| {
            GUARD.with(|guard| guard.set(Some(if warm { RAISED } else { 0 })));
            let charged = super::shape::charged(&shape);
            GUARD.with(|guard| guard.set(None));
            charged
        };
        match shape.plan(false) {
            Ok((layout, validated, index)) => {
                let charges = StorageCharges::of(&validated, Some(&index)).expect("charges");
                println!(
                    "ARMED plan {head} prefix_units={} slots={} slot_units={} entries={} roots={:?} charge_root={} charge_control={} charge_index={} charge_startup={} charge_total={:?} attach_cold={:?} attach_warm={:?}",
                    { layout.units },
                    { layout.slots },
                    { layout.slot_units },
                    { layout.entries },
                    shape.roots(),
                    charges.root,
                    charges.control,
                    charges.index,
                    charges.startup,
                    charges.total(),
                    attach(false),
                    attach(true),
                );
            }
            Err(refusal) => println!(
                "ARMED plan {head} refused={refusal:?} layout={:?} roots={:?}",
                shape
                    .layout()
                    .map(|layout| ({ layout.units }, { layout.entries })),
                shape.roots(),
            ),
        }
    }
    ENTRIES.with(|setting| setting.set(None));
    ROOTS.with(|setting| setting.set(None));
    BUDGET.with(|budget| budget.set(None));
}

const SMALL: u64 = 24;

/// `small` fills `SMALL` objects of 17 extents and reads each once, `group` gets starting together every 10 s, under buffers of `form.0` bytes, `form.1` read commands and `form.2` commands ahead.
fn small(form: (u32, usize, u32), terms: Terms, group: usize) -> Read {
    let record = record_of(form.0, form.1, form.2);
    let tape = grouped(&shuffled(SMALL, 7), group, 10e6);
    let mut read = None;
    bench(
        17,
        (SMALL, 0),
        Some(&record),
        terms,
        &mut |drive, places| {
            assert_eq!(places.len() as u64, SMALL, "each fill is one run");
            read = Some(read_gets(drive, places, &tape, form, terms));
        },
    );
    let read = read.expect("a reading");
    assert_eq!(read.hits as u64, SMALL, "every get is a hit");
    read
}

fn agrees(read: &Read) -> bool {
    (read.mean_us / read.replay.1 - 1.0).abs() < 0.05
}

#[test]
fn a_get_of_several_extents_alone_waits_a_turn_an_extent_until_its_next_command_is_at_the_disk() {
    let fitted = Terms::fitted();
    let none = small((262_144, 8, 0), fitted, 1);
    assert_eq!((none.commands, none.hole), (17.0, Some(3_584)));
    assert_eq!((none.least, none.most), (17, 17), "a turn at every extent");
    let one = small((262_144, 16, 1), fitted, 1);
    assert_eq!(one.hole, Some(3_584));
    assert!(one.most <= 3 && one.mean_us * 5.0 < none.mean_us, "{one:?}");
    let reading_on = Terms {
        skip: 65_536.0,
        ..fitted
    };
    let read_on = small((262_144, 8, 0), reading_on, 1);
    assert_eq!((read_on.least, read_on.most), (1, 1), "{read_on:?}");
    assert!(
        (read_on.mean_us / one.mean_us - 1.0).abs() < 0.05,
        "{read_on:?}"
    );
    let strict = Terms {
        strict: true,
        ..fitted
    };
    let pieces = small((16_384, 8, 0), strict, 1);
    assert_eq!((pieces.commands, pieces.least), (272.0, 272), "{pieces:?}");
    let ahead = small((16_384, 16, 1), strict, 1);
    assert!(
        ahead.most <= 3 && (ahead.mean_us / one.mean_us - 1.0).abs() < 0.05,
        "{ahead:?}"
    );
    assert!([none, one, read_on, pieces, ahead].iter().all(agrees));
}

#[test]
fn two_gets_of_several_extents_take_turns_with_no_command_ahead_and_keep_the_arm_with_one() {
    let fitted = Terms::fitted();
    let none = small((262_144, 8, 0), fitted, 2);
    assert!(none.moves >= 16.0, "{none:?}");
    let one = small((262_144, 16, 1), fitted, 2);
    assert!(one.moves < 2.0 && one.most <= 5, "{one:?}");
    assert!(one.mean_us * 3.0 < none.mean_us, "{one:?} {none:?}");
    assert!(agrees(&none) && agrees(&one));
}

#[test]
fn eight_gets_keep_the_arm_with_one_command_ahead_once_the_read_commands_carry_all_of_them() {
    let fitted = Terms::fitted();
    let narrow = small((262_144, 4, 1), fitted, 8);
    assert!(narrow.moves > 8.0 && narrow.held == 4, "{narrow:?}");
    let wide = small((262_144, 16, 1), fitted, 8);
    assert!(
        wide.moves * 2.0 < narrow.moves && wide.held == 16,
        "{wide:?}"
    );
    assert!(wide.mean_us * 2.0 < narrow.mean_us, "{wide:?} {narrow:?}");
}

#[test]
fn a_fill_of_several_extents_beside_two_gets_is_written_as_one_run_of_its_extents() {
    let record = record_of(262_144, 16, 1);
    let keys = shuffled(SMALL, 11);
    let mut sum = None;
    bench(
        17,
        (SMALL, 4),
        Some(&record),
        Terms::fitted(),
        &mut |drive, places| {
            sum = Some(beside(drive, places, &mut keys.iter(), (1, 4), &mut {
                SMALL
            }));
        },
    );
    let sum = sum.expect("a reading");
    let each = f64::from(sum.trials);
    assert_eq!(
        (sum.trials, sum.runs / each, sum.writes / each),
        (4, 1.0, 17.0)
    );
    assert!(
        sum.write_moves / each <= 3.0 && sum.after_moves / each <= 2.0,
        "{sum:?}"
    );
}

#[test]
fn under_the_wait_the_armed_disk_reads_a_tape_of_gets_as_the_player_replays_it() {
    let form = Terms {
        linger_us: 25.0,
        skip: 65_536.0,
        segments: 1,
        ..Terms::fitted()
    };
    for group in [1, 2, 8] {
        let read = small((262_144, 8, 0), form, group);
        assert!(read.most <= 1 && agrees(&read), "{read:?}");
    }
    let pieces = small((16_384, 8, 0), form, 2);
    assert!(pieces.most <= 2 && agrees(&pieces), "{pieces:?}");
}

mod beside_tests;
mod follow_tests;
mod journal_tests;
mod range_tests;
mod share_tests;
