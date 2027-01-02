//! For each second of a phase, the tally reports the minimum outstanding write count at a poll's start, the median write time, the poll-gap time and the bytes of successful writes. It counts payload writes by length, writes that begin below the payload, and breaks in the commands' contiguity.
//!
//! [`begin`] opens the thread's tally. Before each driver poll, the timed loop passes its microsecond reading to [`turn`]. The first such reading starts second 0. [`Out`] counts at the boundary where [`Capped`](super::cap::Capped) calls its driver. [`end`] returns the phase's [`Second`]s.
//!
//! Steps below 32 hold one value each. From 32 on, each octave holds 32 steps, so a step is at most 1/32 of its lowest value wide.

use std::cell::{Cell, RefCell};

use serde_json::{Value, json};

use crate::storage::{Classification, CommandToken, Completion, CompletionSink, DeviceRange, Disk};

pub(crate) const SECOND_US: u64 = 1_000_000;
const OCTAVE_STEPS: u32 = 5;
const TOP_US: u64 = (1 << 37) - 1;
const STEPS: usize = (37 - OCTAVE_STEPS as usize + 1) << OCTAVE_STEPS;
const SECONDS_MOST: usize = 1 << 17;
const UNREAD: u64 = u64::MAX;

fn step(value: u64) -> usize {
    let value = value.min(TOP_US);
    let octave = value.checked_ilog2().unwrap_or(0).max(OCTAVE_STEPS) - OCTAVE_STEPS;
    ((octave as usize) << OCTAVE_STEPS) + (value >> octave) as usize
}

fn span(step: usize) -> (u64, u64) {
    let (octave, lead) = (step >> OCTAVE_STEPS, (step & 31) as u64);
    match octave {
        0 => (lead, lead),
        _ => {
            let low = (32 + lead) << (octave - 1);
            (low, low + (1 << (octave - 1)) - 1)
        }
    }
}

const SIZES_FROM: [u32; 2] = [128 << 10, 252 << 10];

/// Counts the write commands the driver takes in one second.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Payload {
    /// Counts payload writes in three length ranges: below 128 KiB, 128 KiB up to but excluding 252 KiB, and 252 KiB or more.
    pub(crate) sizes: [u64; 3],
    /// Counts writes that begin below the payload.
    pub(crate) outside: u64,
}

impl Payload {
    fn took(&mut self, payload_from: u64, device: DeviceRange) {
        if device.start() < payload_from {
            self.outside += 1;
            return;
        }
        let len = device.byte_len();
        self.sizes[SIZES_FROM.iter().filter(|&&from| len >= from).count()] += 1;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Second {
    pub(crate) writes_out_least: Option<u32>,
    pub(crate) write_at_drive_us: Option<u64>,
    pub(crate) poll_gaps_us: Option<u64>,
    pub(crate) written_bytes: u64,
    /// Passing `None` to [`payload_from`] disables payload counts.
    pub(crate) payload: Option<Payload>,
    /// Counts commands whose start offset differs from the preceding command's end offset.
    pub(crate) apart: Option<u64>,
}

impl Second {
    pub(crate) fn stated(&self) -> Value {
        let payload = |count: fn(Payload) -> u64| self.payload.map(count);
        json!([
            self.writes_out_least,
            self.write_at_drive_us,
            self.poll_gaps_us,
            self.written_bytes,
            payload(|payload| payload.sizes[0]),
            payload(|payload| payload.sizes[1]),
            payload(|payload| payload.sizes[2]),
            payload(|payload| payload.outside),
            self.apart,
        ])
    }
}

/// The commands of one kind that the driver took in a phase. A command that ended inside the phase it was taken in has a
/// time: from the clock reading of the turn that sent it to that of the poll that handed out its end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Commands {
    pub(crate) count: u64,
    pub(crate) timed: u64,
    pub(crate) sum_us: u64,
    pub(crate) longest_us: u64,
}

impl Commands {
    fn ended(&mut self, us: u64) {
        self.timed += 1;
        self.sum_us = self.sum_us.saturating_add(us);
        self.longest_us = self.longest_us.max(us);
    }

    pub(crate) fn stated(&self) -> Value {
        let timed = self.timed > 0;
        json!({
            "count": self.count,
            "timed": self.timed,
            "mean_us": self.sum_us.checked_div(self.timed),
            "longest_us": timed.then_some(self.longest_us),
        })
    }
}

const READS: usize = 0;
const WRITES: usize = 1;

struct Closed {
    least: Option<u32>,
    median_us: Option<u64>,
    bytes: u64,
    payload: Payload,
    apart: u64,
    gaps_from: usize,
}

struct Tally {
    polled_us: u64,
    edge_us: u64,
    least: Option<u32>,
    times: Box<[u32]>,
    timed: u32,
    gaps: Box<[u64]>,
    bytes: u64,
    payload: Payload,
    apart: u64,
    behind: Option<u64>,
    closed: Vec<Closed>,
    gap_steps: Vec<(u16, u64)>,
}

const NONE: Commands = Commands {
    count: 0,
    timed: 0,
    sum_us: 0,
    longest_us: 0,
};

/// The reads and the writes of the thread's phase, or of its last phase behind that one's end.
pub(crate) fn commands() -> [Commands; 2] {
    COMMANDS.get()
}

fn counted(kind: usize, count: impl FnOnce(&mut Commands)) {
    let mut commands = COMMANDS.get();
    count(&mut commands[kind]);
    COMMANDS.set(commands);
}

thread_local! {
    static PHASE: Cell<u64> = const { Cell::new(0) };
    static PHASES: Cell<u64> = const { Cell::new(0) };
    static NOW: Cell<u64> = const { Cell::new(UNREAD) };
    static TALLY: RefCell<Option<Tally>> = const { RefCell::new(None) };
    static COMMANDS: Cell<[Commands; 2]> = const { Cell::new([NONE; 2]) };
    static TIMES_READS: Cell<bool> = const { Cell::new(true) };
    static PAYLOAD_FROM: Cell<Option<u64>> = const { Cell::new(None) };
    static MOVED: Cell<[u64; 4]> = const { Cell::new([0; 4]) };
}

/// Starts [`moved`] at nothing for the calling thread, over a volume whose payload starts at the device byte `payload`.
pub(crate) fn moved_from(payload: u64) {
    payload_from(Some(payload));
    MOVED.set([0; 4]);
}

/// What the calling thread's capped drivers accepted since the last [`moved_from`], in a phase or in none: the bytes written at or past the payload's start, the bytes written below it, the reads, and the device byte at which the furthest read ended.
pub(crate) fn moved() -> [u64; 4] {
    MOVED.get()
}

/// Whether the calling thread notes the time of each read command. The note and its look-up cost tens of nanoseconds a read, which
/// a hit on a local drive pays for with a share of its time.
pub(crate) fn times_reads(on: bool) {
    TIMES_READS.set(on);
}

/// Sets the payload start offset for the calling thread's volume.
pub(crate) fn payload_from(start: Option<u64>) {
    PAYLOAD_FROM.set(start);
}

pub(crate) fn begin() {
    let phase = PHASES.get() + 1;
    PHASES.set(phase);
    PHASE.set(phase);
    NOW.set(UNREAD);
    TALLY.set(Some(Tally::new()));
    COMMANDS.set([NONE; 2]);
}

pub(crate) fn turn(at_us: u64) {
    if PHASE.get() != 0 {
        NOW.set(at_us);
    }
}

pub(crate) fn end() -> Vec<Second> {
    PHASE.set(0);
    NOW.set(UNREAD);
    TALLY.take().map_or_else(Vec::new, Tally::seconds)
}

impl Tally {
    fn new() -> Self {
        Self {
            polled_us: UNREAD,
            edge_us: 0,
            least: None,
            times: vec![0; STEPS].into_boxed_slice(),
            timed: 0,
            gaps: vec![0; STEPS].into_boxed_slice(),
            bytes: 0,
            payload: Payload::default(),
            apart: 0,
            behind: None,
            closed: Vec::new(),
            gap_steps: Vec::new(),
        }
    }

    fn polled(&mut self, at_us: u64, held: u32) {
        if at_us >= self.edge_us {
            self.rolled(at_us);
        }
        let gap = at_us.saturating_sub(self.polled_us);
        let sum = &mut self.gaps[step(gap)];
        *sum = sum.saturating_add(gap);
        self.polled_us = at_us;
        self.least = Some(self.least.map_or(held, |least| least.min(held)));
    }

    #[cold]
    fn rolled(&mut self, at_us: u64) {
        if self.polled_us == UNREAD {
            self.edge_us = at_us.saturating_add(SECOND_US);
            return;
        }
        while at_us >= self.edge_us && self.closed.len() < SECONDS_MOST {
            self.close();
            self.edge_us = self.edge_us.saturating_add(SECOND_US);
        }
    }

    fn took(&mut self, kind: usize, device: DeviceRange) {
        let apart = self.behind.is_some_and(|behind| behind != device.start());
        self.apart += u64::from(apart);
        self.behind = Some(device.end());
        if kind == WRITES {
            self.payload.took(PAYLOAD_FROM.get().unwrap_or(0), device);
        }
    }

    fn ended(&mut self, sent_us: u64, whole: Option<u32>) {
        self.bytes = self.bytes.saturating_add(u64::from(whole.unwrap_or(0)));
        if sent_us != UNREAD && self.polled_us != UNREAD {
            let count = &mut self.times[step(self.polled_us.saturating_sub(sent_us))];
            *count = count.saturating_add(1);
            self.timed = self.timed.saturating_add(1);
        }
    }

    fn median(&self) -> Option<u64> {
        let rank = u64::from(self.timed.div_ceil(2));
        let mut seen = 0u64;
        let step = self.times.iter().position(|&count| {
            seen += u64::from(count);
            count > 0 && seen >= rank
        })?;
        Some(span(step).0)
    }

    fn close(&mut self) {
        let median_us = self.median();
        self.closed.push(Closed {
            least: self.least.take(),
            median_us,
            bytes: std::mem::take(&mut self.bytes),
            payload: std::mem::take(&mut self.payload),
            apart: std::mem::take(&mut self.apart),
            gaps_from: self.gap_steps.len(),
        });
        for (step, sum) in (0u16..).zip(self.gaps.iter_mut()) {
            if *sum > 0 {
                self.gap_steps.push((step, std::mem::take(sum)));
            }
        }
        self.times.fill(0);
        self.timed = 0;
    }

    fn seconds(mut self) -> Vec<Second> {
        if self.polled_us != UNREAD {
            self.close();
        }
        let wrote = |second: &Closed| {
            second.bytes > 0 || second.median_us.is_some() || second.least > Some(0)
        };
        if !self.closed.iter().any(wrote) {
            return Vec::new();
        }
        let mut medians: Vec<u64> = (self.closed.iter())
            .filter_map(|second| second.median_us)
            .collect();
        medians.sort_unstable();
        let median = medians.get(medians.len().saturating_sub(1) / 2).copied();
        let long = |step: u16| {
            median.is_some_and(|median| {
                u128::from(span(usize::from(step)).1) * 2 > u128::from(median)
            })
        };
        let ends = (self.closed.iter().skip(1))
            .map(|second| second.gaps_from)
            .chain([self.gap_steps.len()]);
        let stated = |(second, end): (&Closed, usize)| {
            let gaps = (self.gap_steps[second.gaps_from..end].iter())
                .filter(|&&(step, _)| long(step))
                .fold(0u64, |sum, &(_, gap)| sum.saturating_add(gap));
            Second {
                writes_out_least: second.least,
                write_at_drive_us: second.median_us,
                poll_gaps_us: second.least.and(median).map(|_| gaps),
                written_bytes: second.bytes,
                payload: PAYLOAD_FROM.get().map(|_| second.payload),
                apart: TIMES_READS.get().then_some(second.apart),
            }
        };
        self.closed.iter().zip(ends).map(stated).collect()
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Sent {
    token: u64,
    at_us: u64,
    bytes: u32,
    kind: usize,
    live: bool,
}

#[derive(Debug, Default)]
struct Table {
    slots: Vec<Sent>,
    held: u32,
}

impl Table {
    fn place(&self, token: u64) -> usize {
        (token.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as usize & (self.slots.len() - 1)
    }

    fn sized(&mut self, slots: usize) {
        let live = std::mem::take(&mut self.slots);
        self.slots
            .resize(slots.next_power_of_two(), Sent::default());
        self.held = 0;
        for sent in live.into_iter().filter(|sent| sent.live) {
            self.put(sent);
        }
    }

    fn put(&mut self, sent: Sent) {
        if (self.held as usize + 1) * 2 > self.slots.len() {
            self.sized(self.slots.len() * 2);
        }
        let mask = self.slots.len() - 1;
        let mut at = self.place(sent.token);
        while self.slots[at].live {
            at = (at + 1) & mask;
        }
        self.slots[at] = sent;
        self.held += 1;
    }

    fn take(&mut self, token: u64) -> Option<Sent> {
        let mask = self.slots.len() - 1;
        let mut at = self.place(token);
        while self.slots[at].live && self.slots[at].token != token {
            at = (at + 1) & mask;
        }
        let sent = self.slots[at];
        if !sent.live {
            return None;
        }
        let (mut hole, mut next) = (at, (at + 1) & mask);
        while self.slots[next].live {
            let home = self.place(self.slots[next].token);
            if (next.wrapping_sub(home) & mask) >= (next.wrapping_sub(hole) & mask) {
                self.slots[hole] = self.slots[next];
                hole = next;
            }
            next = (next + 1) & mask;
        }
        self.slots[hole].live = false;
        self.held -= 1;
        Some(sent)
    }
}

struct Passed<'p, 's, 'v> {
    picked: &'p mut Vec<Completion>,
    sink: &'s mut CompletionSink<'v>,
}

impl Drop for Passed<'_, '_, '_> {
    fn drop(&mut self) {
        for done in self.picked.drain(..) {
            let _ = self.sink.push(done);
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Out {
    phase: u64,
    table: Table,
    writes: u32,
    picked: Vec<Completion>,
}

impl Out {
    fn open(&mut self, depth: impl FnOnce() -> u32) -> bool {
        let phase = PHASE.get();
        if phase != 0 && self.phase != phase {
            self.phase = phase;
            self.writes = 0;
            self.table.slots.clear();
            self.table
                .sized((depth() as usize).max(4).saturating_mul(2));
        }
        phase != 0
    }

    pub(crate) fn sent(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        depth: impl FnOnce() -> u32,
    ) {
        // The timed stretch of a measure passes here and in `asked`: each count is a sum or a maximum, with no branch.
        let (len, [mut payload, mut sunk, reads, furthest]) = (device.byte_len().into(), moved());
        let from = PAYLOAD_FROM.get().unwrap_or(0);
        let below = from.saturating_sub(device.start()).min(len);
        payload = payload.wrapping_add(len.wrapping_sub(below));
        sunk = sunk.wrapping_add(below);
        MOVED.set([payload, sunk, reads, furthest]);
        if self.took(token, device, WRITES, depth) {
            self.writes += 1;
        }
    }

    pub(crate) fn asked(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        depth: impl FnOnce() -> u32,
    ) {
        let [payload, sunk, reads, furthest] = moved();
        let furthest = furthest.max(device.start().wrapping_add(device.byte_len().into()));
        MOVED.set([payload, sunk, reads.wrapping_add(1), furthest]);
        if TIMES_READS.get() {
            self.took(token, device, READS, depth);
        } else if PHASE.get() != 0 {
            counted(READS, |commands| commands.count += 1);
        }
    }

    fn took(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        kind: usize,
        depth: impl FnOnce() -> u32,
    ) -> bool {
        let open = self.open(depth);
        if open {
            counted(kind, |commands| commands.count += 1);
            TALLY.with_borrow_mut(|tally| {
                tally.iter_mut().for_each(|tally| tally.took(kind, device))
            });
            self.table.put(Sent {
                token: token.raw(),
                at_us: NOW.get(),
                bytes: device.byte_len(),
                kind,
                live: true,
            });
        }
        open
    }

    pub(crate) fn polled<D: Disk>(&mut self, disk: &mut D, sink: &mut CompletionSink<'_>) {
        if !self.open(|| disk.geometry().queue_depth) {
            return disk.pick_completions(sink);
        }
        let (held, at_us) = (self.writes, NOW.get());
        if at_us != UNREAD {
            TALLY.with_borrow_mut(|tally| {
                tally.iter_mut().for_each(|tally| tally.polled(at_us, held))
            });
        }
        // No write stands and no read carries a time, so no completion has an entry to look up.
        if held == 0 && !TIMES_READS.get() {
            return disk.pick_completions(sink);
        }
        let room = sink.remaining();
        self.picked.reserve(room);
        let passed = Passed {
            picked: &mut self.picked,
            sink,
        };
        disk.pick_completions(&mut CompletionSink::new(passed.picked, room));
        if passed.picked.is_empty() {
            return;
        }
        let (table, writes) = (&mut self.table, &mut self.writes);
        TALLY.with_borrow_mut(|tally| {
            for done in passed.picked.iter() {
                let Some(sent) = table.take(done.token.raw()) else {
                    continue;
                };
                if sent.at_us != UNREAD && at_us != UNREAD {
                    let took_us = at_us.saturating_sub(sent.at_us);
                    counted(sent.kind, |commands| commands.ended(took_us));
                }
                if sent.kind == READS {
                    continue;
                }
                *writes -= 1;
                if let Some(tally) = tally.as_mut() {
                    let whole = done.status.classify(sent.bytes) == Classification::Success;
                    tally.ended(sent.at_us, whole.then_some(sent.bytes));
                }
            }
        });
    }
}
