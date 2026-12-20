//! [`Arm`] models the time a rotating disk takes to serve a command: a seek that grows with the distance from the last command, a wait until the command's first byte turns under the head, and a transfer at the track's rate. [`run`] serves the commands of a closed loop of requests, the disk choosing at each completion the held command with the least seek and wait (Jacobson and Wilkes, *Disk scheduling algorithms based on rotational position*, HP Laboratories HPL-CSP-91-7; Ruemmler and Wilkes, *An introduction to disk drive modeling*, IEEE Computer 27(3), 1994).
//!
//! - A command's place is `start * stretch`. The head stands at the end of the last served command, and a command whose `start` equals that end takes its transfer alone.
//! - In turns, the platter angle is the fractional part of `t / turn_us`, and the angle at `place` is the fractional part of `place / track_bytes`. Transferring `n` bytes takes `n / track_bytes` turns.
//! - [`run`] issues one read or up to `fill` writes at a time per request. The disk holds at most `reads` read commands and `writes` write commands; the longest-waiting request gets the next available slot.
//! - With `segments > 0`, [`Buffer`] holds up to `segments` spans. A read wholly within one span completes `buffer_us` after the disk accepts it and leaves the arm in place. A platter read extends any span ending at the read's start. The buffer retains `least_on` bytes before a seek and up to `skip` bytes while idle. A write's bytes join the buffer as a read's do.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};

use super::seeded::SplitMix64;

/// One disk's constants, with times in microseconds and places in bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Terms {
    pub turn_us: f64,
    /// The bytes that pass under the head in one turn.
    pub track_bytes: f64,
    pub settle_us: f64,
    pub reach_us: f64,
    pub power: f64,
    pub capacity: f64,
    /// The disk chooses among the `held` commands that reached it first.
    pub held: usize,
    /// A command issued at a completion reaches the disk `behind_us` later.
    pub behind_us: f64,
    pub idle_us: f64,
    /// The disk reads on for `skip` bytes past the end of the command it served last.
    pub skip: f64,
    /// With `strict` set, a command at the last command's end that is positioned after that command ended waits for its first byte to come round.
    pub strict: bool,
    /// The buffer holds up to `segments` spans; 0 disables buffering.
    pub segments: usize,
    /// The buffer's spans hold at most `buffer_bytes` bytes together.
    pub buffer_bytes: u64,
    /// A read the buffer holds completes `buffer_us` after the disk accepts it.
    pub buffer_us: f64,
    /// The arm stays for `least_on` bytes past a read's end before it seeks.
    pub least_on: f64,
    /// With `first_in` set, a buffered read leaves its span's stamp unchanged.
    pub first_in: bool,
    pub linger_us: f64,
    pub early_us: f64,
    pub flush: FlushCost,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FlushCost {
    Drain,
    Sets,
}

pub(crate) const FLUSH_SET: [(f64, f64); 5] = [
    (1.0, 8_263.0),
    (4.0, 9_347.0),
    (8.0, 14_015.0),
    (32.0, 17_040.0),
    (83.0, 22_260.0),
];

pub(crate) fn flush_set_us(bytes: u64) -> f64 {
    let mib = bytes as f64 / 1_048_576.0;
    if bytes == 0 {
        return 0.0;
    }
    let (mut below, mut above) = (FLUSH_SET[0], FLUSH_SET[FLUSH_SET.len() - 1]);
    for pair in FLUSH_SET.windows(2) {
        if pair[0].0 <= mib && mib <= pair[1].0 {
            (below, above) = (pair[0], pair[1]);
        }
    }
    let share = ((mib - below.0) / (above.0 - below.0)).clamp(0.0, 1.0);
    below.1 + share * (above.1 - below.1)
}

/// [`SPAN`] covers the first 64 GiB of the device.
pub(crate) const SPAN: f64 = 68_719_476_736.0;

/// A span of the buffer holds at most [`SEGMENT`] bytes, the last it took.
pub(crate) const SEGMENT: u64 = 1 << 20;

/// The fitted disk uses [`REPEAT_US`] as the latency from disk acceptance to buffered-read completion.
pub(crate) const REPEAT_US: f64 = 1e6 / 2_987.1 - 20.0;

impl Terms {
    /// The model assigns 12,866 µs to a full-disk seek: 848 µs for settling and 12,018 µs for travel. When a command reaches an idle disk, the model delays arm departure by 300 µs.
    pub(crate) const fn fitted() -> Self {
        Self {
            turn_us: 8_333.333,
            track_bytes: 2_218_147.0,
            settle_us: 848.0,
            reach_us: 12_018.0,
            power: 0.5,
            capacity: 13_980_000_000_000.0,
            held: 20,
            behind_us: 20.0,
            idle_us: 300.0,
            skip: 0.0,
            strict: false,
            segments: 0,
            buffer_bytes: u64::MAX,
            buffer_us: REPEAT_US,
            least_on: 0.0,
            first_in: false,
            linger_us: 0.0,
            early_us: 0.0,
            flush: FlushCost::Drain,
        }
    }

    pub(crate) const fn write_cached() -> Self {
        Self {
            strict: true,
            early_us: 200.0,
            ..Self::fitted()
        }
    }

    pub(crate) const fn buffered(segments: usize) -> Self {
        Self {
            segments,
            ..Self::fitted()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Command {
    pub start: u64,
    pub bytes: u32,
    pub write: bool,
}

impl Command {
    fn end(self) -> u64 {
        self.start + u64::from(self.bytes)
    }
}

/// [`Buffer`] maps each span's start to its end and stamp, and each stamp to its span's start. Spans are disjoint, and a larger stamp marks a later use.
#[derive(Debug, Default)]
pub(crate) struct Buffer {
    spans: BTreeMap<u64, (u64, u64)>,
    used: BTreeMap<u64, u64>,
    stamp: u64,
    bytes: u64,
}

impl Buffer {
    fn span(&self, from: u64, to: u64) -> Option<u64> {
        let (&start, &(end, _)) = self.spans.range(..=from).next_back()?;
        (to <= end).then_some(start)
    }

    fn take(&mut self, start: u64) -> Option<u64> {
        let (end, stamp) = self.spans.remove(&start)?;
        self.used.remove(&stamp);
        self.bytes -= end - start;
        Some(end)
    }

    fn put(&mut self, start: u64, end: u64) {
        self.stamp += 1;
        self.spans.insert(start, (end, self.stamp));
        self.used.insert(self.stamp, start);
        self.bytes += end - start;
    }

    fn touch(&mut self, start: u64) {
        if let Some(end) = self.take(start) {
            self.put(start, end);
        }
    }

    fn meets(&self, from: u64, to: u64) -> Vec<u64> {
        (self.spans.range(..=to).rev())
            .take_while(|&(_, &(end, _))| end >= from)
            .map(|(&start, _)| start)
            .collect()
    }

    /// `keep` merges `from..to` with every span it overlaps or touches and retains at most [`SEGMENT`] bytes from the end of the union. It evicts the oldest spans first until at most `segments` spans and `most` bytes remain.
    fn keep(&mut self, from: u64, to: u64, segments: usize, most: u64) {
        let (mut first, mut last) = (from, to);
        for start in self.meets(from, to) {
            let end = self.take(start).expect("a span that meets");
            (first, last) = (first.min(start), last.max(end));
        }
        self.put(first.max(last.saturating_sub(SEGMENT)), last);
        while self.spans.len() > segments || self.bytes > most {
            let Some((_, &oldest)) = self.used.iter().next() else {
                break;
            };
            self.take(oldest);
        }
    }
}

pub(crate) struct Arm {
    terms: Terms,
    stretch: f64,
    /// `None` until the first command is served; the first command is positioned from place 0.
    head: Option<u64>,
    free_us: f64,
    last_us: f64,
    read_last: bool,
    buffer: Buffer,
    held_us: f64,
    rested: bool,
    pub unflushed: u64,
    pub answered: u64,
    pub most_bytes: u64,
}

impl Arm {
    pub(crate) fn new(terms: Terms, stretch: f64) -> Self {
        Self {
            terms,
            stretch,
            head: None,
            free_us: 0.0,
            last_us: 0.0,
            read_last: false,
            buffer: Buffer::default(),
            held_us: 0.0,
            rested: false,
            unflushed: 0,
            answered: 0,
            most_bytes: 0,
        }
    }

    pub(crate) fn holds(&self, command: Command) -> bool {
        let read = self.terms.segments > 0 && !command.write;
        read && (self.buffer.span(command.start, command.end())).is_some()
    }

    /// When `skip > 0` and both `start` and the head's read-on position at `at_us` lie in the inclusive range from the last command's end through `skip` bytes beyond it, `through` returns the remaining wait in microseconds, or `Some(0.0)` if the head has already reached `start`.
    pub(crate) fn through(&self, at_us: f64, start: u64) -> Option<f64> {
        let terms = &self.terms;
        let gap = start.checked_sub(self.head?)? as f64;
        let read_on = (at_us - self.free_us).max(0.0) / terms.turn_us * terms.track_bytes;
        if terms.skip <= 0.0 || gap > terms.skip || read_on > terms.skip {
            return None;
        }
        let reaches = self.free_us + gap / terms.track_bytes * terms.turn_us;
        Some((reaches - at_us).max(0.0))
    }

    fn stays(&self) -> f64 {
        let on = match self.terms.segments > 0 {
            true => self.terms.least_on / self.terms.track_bytes * self.terms.turn_us,
            false => 0.0,
        };
        match self.read_last {
            true => on.max(self.terms.linger_us),
            false => 0.0,
        }
    }

    pub(crate) fn awaits(&self, arrive_us: f64, command: Command) -> bool {
        let follows = (self.head).is_some_and(|head| {
            command.start >= head && (command.start - head) as f64 <= self.terms.skip
        });
        let read = self.read_last && !command.write;
        read && follows && arrive_us <= self.free_us + self.terms.linger_us
    }

    pub(crate) fn leaves(&self, at_us: f64) -> f64 {
        at_us.max(self.free_us + self.stays())
    }

    pub(crate) fn follows(&self, at_us: f64, command: Command) -> bool {
        let in_time = at_us <= self.free_us || self.rested || !self.terms.strict;
        self.head == Some(command.start) && in_time
    }

    pub(crate) fn flush(&mut self, at_us: f64) -> f64 {
        let drained = at_us.max(self.free_us).max(self.held_us);
        let covered = std::mem::take(&mut self.unflushed);
        self.held_us = match self.terms.flush {
            FlushCost::Drain => drained,
            FlushCost::Sets => {
                self.rested |= covered > 0;
                drained + flush_set_us(covered)
            }
        };
        self.held_us
    }

    /// `positioning` returns the seek time plus rotational wait for `start`, measured from `at_us`. A request at the last command's end incurs zero positioning time; with `strict` set this holds for `at_us` at or before that command's end. A request covered by read-on incurs only the remaining read-on wait.
    pub(crate) fn positioning(&self, at_us: f64, start: u64) -> f64 {
        let in_time = !self.terms.strict || at_us <= self.free_us || self.rested;
        if self.head == Some(start) && in_time {
            return 0.0;
        }
        if let Some(wait) = self.through(at_us, start) {
            return wait;
        }
        let terms = &self.terms;
        let distance = start.abs_diff(self.head.unwrap_or(0)) as f64 * self.stretch;
        let share = (distance / terms.capacity).min(1.0);
        let seek = match distance < terms.track_bytes {
            true => 0.0,
            false => terms.settle_us + terms.reach_us * share.powf(terms.power),
        };
        let target = (start as f64 * self.stretch / terms.track_bytes).fract();
        let platter = ((at_us + seek) / terms.turn_us).fract();
        seek + (target - platter).rem_euclid(1.0) * terms.turn_us
    }

    pub(crate) fn serve(&mut self, at_us: f64, command: Command) -> (f64, bool) {
        let terms = self.terms;
        if let (true, Some(held)) = (
            self.holds(command),
            self.buffer.span(command.start, command.end()),
        ) {
            if !terms.first_in {
                self.buffer.touch(held);
            }
            self.last_us = at_us.max(self.last_us) + terms.buffer_us;
            self.answered += 1;
            return (self.last_us, false);
        }
        let mut begin = at_us.max(self.free_us).max(self.held_us);
        let positioned =
            self.head != Some(command.start) && self.through(begin, command.start).is_none();
        if positioned {
            begin = self.leaves(begin);
        }
        if let (true, Some(head)) = (terms.segments > 0 && self.read_last, self.head) {
            let passed = match positioned {
                true => {
                    let free = (begin - self.free_us) / terms.turn_us * terms.track_bytes;
                    free.min(terms.skip.max(terms.least_on)).round() as u64
                }
                false => command.start.saturating_sub(head),
            };
            if passed > 0 {
                self.keep(head, head + passed);
            }
        }
        let transfer = f64::from(command.bytes) / terms.track_bytes * terms.turn_us;
        self.free_us = begin + self.positioning(begin, command.start) + transfer;
        self.last_us = self.free_us;
        self.head = Some(command.end());
        self.read_last = !command.write;
        self.rested = false;
        if terms.segments > 0 {
            self.keep(command.start, command.end());
        }
        if !command.write {
            return (self.free_us, positioned);
        }
        self.unflushed += u64::from(command.bytes);
        ((self.free_us - terms.early_us).max(at_us), positioned)
    }

    fn keep(&mut self, from: u64, to: u64) {
        let terms = &self.terms;
        (self.buffer).keep(from, to, terms.segments, terms.buffer_bytes);
        self.most_bytes = self.most_bytes.max(self.buffer.bytes);
    }

    pub(crate) fn serve_idle(&mut self, command: Command) -> (f64, bool) {
        let idle = match self.head == Some(command.start) || self.holds(command) {
            true => 0.0,
            false => self.terms.idle_us,
        };
        let before = self.last_us;
        let (done, positioned) = self.serve(before + idle, command);
        (done - before, positioned)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Flight {
    pub requests: usize,
    pub reads: usize,
    pub writes: usize,
    pub fill: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Ended {
    pub wait_us: f64,
    pub bytes: u32,
    pub commands: u32,
    pub positionings: u32,
    pub answered: u32,
    pub wrote: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Ran {
    pub seconds: f64,
    pub idle: u64,
    pub commands: u64,
    pub positionings: u64,
    pub answered: u64,
    pub most_bytes: u64,
    pub ended: Vec<Ended>,
    pub waits: Vec<f64>,
}

struct Active {
    end: usize,
    next: usize,
    out: u32,
    left: u32,
    lined: bool,
    began_us: f64,
    tally: Ended,
}

struct Sent {
    issued_us: f64,
    arrive_us: f64,
    slot: usize,
    command: Command,
}

struct Loop<'t> {
    flight: Flight,
    behind_us: f64,
    commands: &'t [Command],
    ends: &'t [usize],
    at: usize,
    active: Vec<Option<Active>>,
    lines: [VecDeque<usize>; 2],
    free: [usize; 2],
    sent: Vec<Sent>,
    ran: Ran,
}

impl Loop<'_> {
    fn admit(&mut self, slot: usize, now: f64) {
        while self.at < self.ends.len() {
            let first = if self.at == 0 {
                0
            } else {
                self.ends[self.at - 1]
            };
            let end = self.ends[self.at];
            self.at += 1;
            if first == end {
                self.ran.idle += 1;
                continue;
            }
            let tally = Ended {
                wait_us: 0.0,
                bytes: self.commands[first..end]
                    .iter()
                    .map(|command| command.bytes)
                    .sum(),
                commands: (end - first) as u32,
                positionings: 0,
                answered: 0,
                wrote: self.commands[first..end]
                    .iter()
                    .any(|command| command.write),
            };
            self.active[slot] = Some(Active {
                end,
                next: first,
                out: 0,
                left: (end - first) as u32,
                lined: true,
                began_us: now,
                tally,
            });
            self.lines[usize::from(self.commands[first].write)].push_back(slot);
            return;
        }
        self.active[slot] = None;
    }

    fn line(&mut self, slot: usize) {
        let Some(active) = self.active[slot].as_mut() else {
            return;
        };
        if active.lined || active.next == active.end {
            return;
        }
        let next = self.commands[active.next];
        let last = self.commands[active.next - 1];
        let room = match next.write && last.write {
            true => active.out < self.flight.fill,
            false => active.out == 0,
        };
        if room {
            active.lined = true;
            self.lines[usize::from(next.write)].push_back(slot);
        }
    }

    fn grant(&mut self, now: f64) {
        for kind in 0..2 {
            while self.free[kind] > 0 {
                let Some(slot) = self.lines[kind].pop_front() else {
                    break;
                };
                let active = self.active[slot].as_mut().expect("a lined request");
                let command = self.commands[active.next];
                active.next += 1;
                active.out += 1;
                active.lined = false;
                self.free[kind] -= 1;
                self.sent.push(Sent {
                    issued_us: now,
                    arrive_us: now + self.behind_us,
                    slot,
                    command,
                });
                self.line(slot);
            }
        }
    }
}

pub(crate) fn run(
    terms: Terms,
    stretch: f64,
    flight: Flight,
    commands: &[Command],
    ends: &[usize],
    keep_waits: bool,
) -> Ran {
    let mut arm = Arm::new(terms, stretch);
    let mut state = Loop {
        flight,
        behind_us: terms.behind_us,
        commands,
        ends,
        at: 0,
        active: (0..flight.requests).map(|_| None).collect(),
        lines: [VecDeque::new(), VecDeque::new()],
        free: [flight.reads, flight.writes],
        sent: Vec::new(),
        ran: Ran::default(),
    };
    let mut now = 0.0f64;
    for slot in 0..flight.requests {
        state.admit(slot, now);
    }
    state.grant(now);
    while !state.sent.is_empty() {
        let idle = state.sent[0].arrive_us > now;
        now = now.max(state.sent[0].arrive_us);
        let leave = if idle { now + terms.idle_us } else { now };
        let reach = state.sent.len().min(terms.held);
        let (mut pick, mut least) = (0, f64::INFINITY);
        for (at, sent) in state.sent[..reach].iter().enumerate() {
            if sent.arrive_us > now {
                break;
            }
            let positioning = match arm.holds(sent.command) || arm.follows(now, sent.command) {
                true => 0.0,
                false => arm.positioning(arm.leaves(leave), sent.command.start),
            };
            if positioning < least {
                (pick, least) = (at, positioning);
            }
        }
        let awaited = (state.sent.iter())
            .position(|sent| sent.arrive_us > now && arm.awaits(sent.arrive_us, sent.command));
        if let (true, Some(at)) = (least > 0.0, awaited) {
            (pick, least, now) = (at, 0.0, state.sent[at].arrive_us);
        }
        let sent = state.sent.remove(pick);
        let begin = if least > 0.0 { leave } else { now };
        let answered = arm.holds(sent.command);
        let (done, positioned) = arm.serve(begin, sent.command);
        now = done;
        state.ran.commands += 1;
        state.ran.positionings += u64::from(positioned);
        if keep_waits {
            state.ran.waits.push(done - sent.issued_us);
        }
        state.free[usize::from(sent.command.write)] += 1;
        let active = state.active[sent.slot]
            .as_mut()
            .expect("a sent command's request");
        active.out -= 1;
        active.left -= 1;
        active.tally.positionings += u32::from(positioned);
        active.tally.answered += u32::from(answered);
        if active.left == 0 {
            let mut tally = active.tally;
            tally.wait_us = done - active.began_us;
            state.ran.ended.push(tally);
            state.admit(sent.slot, done);
        } else {
            state.line(sent.slot);
        }
        state.grant(done);
    }
    state.ran.seconds = now / 1e6;
    (state.ran.answered, state.ran.most_bytes) = (arm.answered, arm.most_bytes);
    state.ran
}

pub(crate) fn quantile(values: &mut [f64], share: f64) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    match values.is_empty() {
        true => f64::NAN,
        false => values[((share * values.len() as f64) as usize).min(values.len() - 1)],
    }
}

pub(crate) fn scattered(
    seed: u64,
    span: u64,
    bytes: u32,
    count: usize,
) -> (Vec<Command>, Vec<usize>) {
    let mut draws = SplitMix64::new(seed);
    let places = (span - u64::from(bytes)) / 4096 + 1;
    let commands = (0..count)
        .map(|_| Command {
            start: draws.next_u64() % places * 4096,
            bytes,
            write: false,
        })
        .collect();
    (commands, (1..=count).collect())
}

pub(crate) fn in_sequence(bytes: u32, count: usize, write: bool) -> (Vec<Command>, Vec<usize>) {
    let commands = (0..count as u64)
        .map(|at| Command {
            start: at * u64::from(bytes),
            bytes,
            write,
        })
        .collect();
    (commands, (1..=count).collect())
}

pub(crate) const CELL_UNITS: [u64; 4] = [3, 4, 60, 2];

pub(crate) fn cell_hits(
    seed: u64,
    keys: u64,
    count: usize,
    piece: u32,
    units: [u64; 4],
) -> (Vec<Command>, Vec<usize>) {
    let mut draws = SplitMix64::new(seed);
    let group: u64 = units.iter().sum();
    let (mut commands, mut ends) = (Vec::new(), Vec::with_capacity(count));
    for _ in 0..count {
        let key = draws.next_u64() % keys;
        let class = (key % 4) as usize;
        let before: u64 = units[..class].iter().sum();
        let mut start = (key / 4 * group + before) * 4096;
        let mut left = units[class] * 4096;
        while left > 0 {
            let bytes = left.min(u64::from(piece));
            commands.push(Command {
                start,
                bytes: bytes as u32,
                write: false,
            });
            start += bytes;
            left -= bytes;
        }
        ends.push(commands.len());
    }
    (commands, ends)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Job {
    pub a_second: f64,
    pub bytes_a_second: f64,
    pub mean_us: f64,
    pub p50_us: f64,
    pub p90_us: f64,
    pub p99_us: f64,
    pub p999_us: f64,
    pub longest_us: f64,
}

pub(crate) fn job(terms: Terms, flight: Flight, commands: &[Command], ends: &[usize]) -> Job {
    let mut ran = run(terms, 1.0, flight, commands, ends, true);
    let bytes: f64 = commands
        .iter()
        .map(|command| f64::from(command.bytes))
        .sum();
    let count = ran.waits.len() as f64;
    Job {
        a_second: count / ran.seconds,
        bytes_a_second: bytes / ran.seconds,
        mean_us: ran.waits.iter().sum::<f64>() / count,
        p50_us: quantile(&mut ran.waits, 0.5),
        p90_us: quantile(&mut ran.waits, 0.9),
        p99_us: quantile(&mut ran.waits, 0.99),
        p999_us: quantile(&mut ran.waits, 0.999),
        longest_us: quantile(&mut ran.waits, 1.0),
    }
}

#[derive(Default)]
struct Serial {
    commands: [u64; 2],
    positionings: [u64; 2],
    us: [f64; 2],
}

const GATHER: u32 = 1 << 20;

impl Serial {
    fn serve(&mut self, arm: &mut Arm, command: Command) {
        let kind = usize::from(command.write);
        let (took, positioned) = arm.serve_idle(command);
        self.commands[kind] += 1;
        self.positionings[kind] += u64::from(positioned);
        self.us[kind] += took;
    }

    fn print(&self, name: &str, at: usize, label: &str, mode: &str, units: u64, metadata: u64) {
        println!(
            "RS {name} arm at={at} span={label} mode={mode} units={units} reads={} read_positionings={} read_us={:.0} writes={} write_positionings={} write_us={:.0} metadata={metadata}",
            self.commands[0],
            self.positionings[0],
            self.us[0],
            self.commands[1],
            self.positionings[1],
            self.us[1],
        );
    }
}

struct Record {
    from: u64,
    most: u64,
    seen: u64,
    metadata: u64,
    prefix: u64,
    commands: Vec<Command>,
    ends: Vec<usize>,
    spans: [(&'static str, f64); 2],
    serial: [(Arm, Serial); 2],
    gathered: [(Arm, Serial, Option<Command>); 2],
    open: Vec<Command>,
}

thread_local! {
    static ASKED: RefCell<String> = const { RefCell::new(String::new()) };
    static RECORD: RefCell<Option<Record>> = const { RefCell::new(None) };
}

pub(crate) fn ask(spec: &str) {
    ASKED.set(spec.to_owned());
}

pub(crate) fn start(device_bytes: u64, prefix_bytes: u64) {
    let spec = ASKED.take();
    let fields: Vec<u64> = (spec.split('/').filter(|field| !field.is_empty()))
        .map(|field| field.parse().expect("a number"))
        .collect();
    let record = match fields[..] {
        [] => None,
        [from, most] => {
            let terms = Terms::fitted();
            let spans = [
                ("span", SPAN / device_bytes as f64),
                ("disk", terms.capacity / device_bytes as f64),
            ];
            Some(Record {
                from,
                most,
                seen: 0,
                metadata: 0,
                prefix: prefix_bytes,
                commands: Vec::new(),
                ends: Vec::new(),
                spans,
                serial: spans.map(|(_, stretch)| (Arm::new(terms, stretch), Serial::default())),
                gathered: spans
                    .map(|(_, stretch)| (Arm::new(terms, stretch), Serial::default(), None)),
                open: Vec::new(),
            })
        }
        _ => panic!("the arm's setting is from/most"),
    };
    RECORD.set(record);
}

pub(crate) fn command(write: bool, start: u64, end: u64) {
    RECORD.with_borrow_mut(|record| {
        let Some(record) = record.as_mut() else {
            return;
        };
        let command = Command {
            start,
            bytes: u32::try_from(end - start).expect("a command under 4 GiB"),
            write,
        };
        record.metadata += u64::from(start < record.prefix);
        record.open.push(command);
    });
}

fn served(record: &mut Record, command: Command) {
    for (arm, serial) in &mut record.serial {
        serial.serve(arm, command);
    }
    let payload = command.write && command.start >= record.prefix;
    for (arm, serial, pending) in &mut record.gathered {
        match pending {
            Some(held)
                if payload
                    && held.end() == command.start
                    && held.bytes + command.bytes <= GATHER =>
            {
                held.bytes += command.bytes;
            }
            _ if payload => {
                if let Some(held) = pending.replace(command) {
                    serial.serve(arm, held);
                }
            }
            _ => serial.serve(arm, command),
        }
    }
    if record.seen >= record.from && (record.ends.len() as u64) < record.most {
        record.commands.push(command);
    }
}

pub(crate) fn request() {
    RECORD.with_borrow_mut(|record| {
        let Some(record) = record.as_mut() else {
            return;
        };
        let mut open = std::mem::take(&mut record.open);
        open.sort_by_key(|command| (command.write, command.start));
        for &command in &open {
            served(record, command);
        }
        open.clear();
        record.open = open;
        if record.seen >= record.from && (record.ends.len() as u64) < record.most {
            record.ends.push(record.commands.len());
        }
        record.seen += 1;
    });
}

pub(crate) fn print(name: &str, at: usize) {
    RECORD.with_borrow(|record| {
        let Some(record) = record.as_ref() else {
            return;
        };
        for (at_span, (label, _)) in record.spans.iter().enumerate() {
            let (seen, metadata) = (record.seen, record.metadata);
            record.serial[at_span]
                .1
                .print(name, at, label, "serial", seen, metadata);
            record.gathered[at_span]
                .1
                .print(name, at, label, "gathered", seen, metadata);
        }
    });
}

pub(crate) fn merged(
    commands: &[Command],
    ends: &[usize],
    most: u32,
) -> (Vec<Command>, Vec<usize>) {
    let mut joined: Vec<Command> = Vec::with_capacity(ends.len());
    let mut closes = Vec::with_capacity(ends.len());
    let mut first = 0;
    for &end in ends {
        let begun = joined.len();
        for &command in &commands[first..end] {
            match joined[begun..].last_mut() {
                Some(last)
                    if last.end() == command.start
                        && last.write == command.write
                        && last.bytes + command.bytes <= most =>
                {
                    last.bytes += command.bytes;
                }
                _ => joined.push(command),
            }
        }
        closes.push(joined.len());
        first = end;
    }
    (joined, closes)
}

pub(crate) fn reads_alone(commands: &[Command], ends: &[usize]) -> (Vec<Command>, Vec<usize>) {
    let (mut kept, mut closes) = (Vec::new(), Vec::new());
    let mut first = 0;
    for &end in ends {
        if first < end && commands[first..end].iter().all(|command| !command.write) {
            kept.extend_from_slice(&commands[first..end]);
            closes.push(kept.len());
        }
        first = end;
    }
    (kept, closes)
}

const LARGE: u32 = 57 * 4096;

fn part(ended: &[Ended], pick: impl Fn(&Ended) -> bool) -> String {
    let picked: Vec<&Ended> = ended.iter().filter(|ended| pick(ended)).collect();
    let count = picked.len() as f64;
    let mut waits: Vec<f64> = picked.iter().map(|ended| ended.wait_us).collect();
    let sum = |of: &dyn Fn(&Ended) -> f64| picked.iter().map(|ended| of(ended)).sum::<f64>();
    format!(
        "n={} commands={:.3} positionings={:.3} mean_ms={:.3} p50_ms={:.3} p90_ms={:.3} p99_ms={:.3}",
        picked.len(),
        sum(&|ended| f64::from(ended.commands)) / count,
        sum(&|ended| f64::from(ended.positionings)) / count,
        sum(&|ended| ended.wait_us) / count / 1e3,
        quantile(&mut waits, 0.5) / 1e3,
        quantile(&mut waits, 0.9) / 1e3,
        quantile(&mut waits, 0.99) / 1e3,
    )
}

pub(crate) fn line(tag: &str, flight: Flight, ran: &Ran) {
    let hits = ran.ended.iter().filter(|ended| !ended.wrote).count() as f64;
    let bytes: f64 = ran.ended.iter().map(|ended| f64::from(ended.bytes)).sum();
    println!(
        "{tag} requests={} reads={} writes={} fill={} ended={} idle={} seconds={:.2} a_second={:.2} hits_a_second={:.2} mb_a_second={:.3} commands={} positionings={} | hits {} | large {} | fills {}",
        flight.requests,
        flight.reads,
        flight.writes,
        flight.fill,
        ran.ended.len(),
        ran.idle,
        ran.seconds,
        ran.ended.len() as f64 / ran.seconds,
        hits / ran.seconds,
        bytes / ran.seconds / 1e6,
        ran.commands,
        ran.positionings,
        part(&ran.ended, |ended| !ended.wrote),
        part(&ran.ended, |ended| !ended.wrote && ended.bytes >= LARGE),
        part(&ran.ended, |ended| ended.wrote),
    );
}

pub(crate) const FLIGHTS: [Flight; 5] = [
    Flight {
        requests: 1,
        reads: 1,
        writes: 1,
        fill: 1,
    },
    Flight {
        requests: 8,
        reads: 4,
        writes: 4,
        fill: 4,
    },
    Flight {
        requests: 8,
        reads: 8,
        writes: 4,
        fill: 4,
    },
    Flight {
        requests: 16,
        reads: 16,
        writes: 4,
        fill: 4,
    },
    Flight {
        requests: 32,
        reads: 32,
        writes: 4,
        fill: 4,
    },
];

pub(crate) fn finish(name: &str) {
    let Some(record) = RECORD.take() else {
        return;
    };
    let terms = Terms::fitted();
    let recorded = (record.commands, record.ends);
    let joined = merged(&recorded.0, &recorded.1, 262_144);
    for (form, (commands, ends)) in [("recorded", &recorded), ("merged", &joined)] {
        let hits = reads_alone(commands, ends);
        for (only, commands, ends) in [("all", commands, ends), ("hits", &hits.0, &hits.1)] {
            for (label, stretch) in record.spans {
                for flight in FLIGHTS {
                    let ran = run(terms, stretch, flight, commands, ends, false);
                    let tag = format!("RS {name} arm loop span={label} form={form} only={only}");
                    line(&tag, flight, &ran);
                }
            }
        }
    }
}
