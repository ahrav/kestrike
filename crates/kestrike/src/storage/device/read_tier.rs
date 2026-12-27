//! A RAM tier at the driver seam. A [`ReadTier`] wraps one [`Disk`] and keeps, in memory it allocates once, the bytes of reads the device answered whole; a later read of exactly such a range is answered from that memory and reaches no device.
//!
//! The rule that says which ranges to keep is the five-minute rule of database buffer pools: a page is worth its memory when the interval between its references is shorter than a break-even interval, the price of one device access a second over the price of the page's memory, so the interval falls as the page grows (Gray and Putzolu, *The 5 Minute Rule for Trading Memory for Disc Accesses*, SIGMOD 1987). The wrapper reads no clock: it counts the reads it accepted that it may keep, and [`ReadTierConfig::gap`] states the break-even interval of a one-unit range in that count.
//!
//! Invariants owned by this module:
//!
//! - HELD: an entry holds the bytes and the status of one read of exactly its device range that the inner driver accepted through this value and reported whole, and that no write submitted between that read's submit and its report overlaps; no write outstanding at that read's submit overlapped it either. The entry's range lies inside the configured area and is at most [`ReadTierConfig::entry_len`] bytes long.
//! - WRITE-DROPS: a write's submit drops every entry its range overlaps and bars every outstanding read it overlaps from becoming an entry, before the inner driver receives the write and whether or not the driver accepts it. So a read submitted after a write's submit is never answered with bytes read ahead of that write.
//! - DUE: a read becomes an entry only when the same range was asked for at most `gap / units` asked reads earlier, `units` its length in [`IO_UNIT`]s, so a range asked for once in a longer interval takes no memory and costs its reads no copy.
//! - FAILURE-FORGETS: a completion of the inner driver that reports an error empties the table, and so does one that is short for a write or for a read due to be kept. A request to stop, a status that deposes the holder and a loss the driver latched empty it and close it for the value's life. A closed or empty table answers nothing, so every read then reaches the inner driver.
//! - ONE-REPORT: each accepted token is reported once. A read answered from memory is reported by a later pick with its entry's status, the queue is delivered oldest first, and a completion the sink refuses stays queued for a later pick. Every pick asks the inner driver, so no completion of the device waits for good behind answered reads.
//! - DEPTH: the tokens this value accepted and has neither delivered to a sink nor ended by a proven stop number at most the inner driver's queue depth, reads answered from memory included, so the geometry's queue depth bounds a caller's outstanding commands as it does without the wrapper.
//! - BOUNDED: the table, its bytes, the record of ranges asked for and the queues are allocated at construction, charged to the caller's budget, and no call after construction allocates while the inner driver reports only tokens it accepted.
//!
//! A read answered from memory is evidence of the device's contents at the read that filled its entry and of nothing about this host's reach to the device since. A caller that takes a read's success as proof that the device still admits this host gets no such proof from an answered read: its serving window, or a call of [`ReadTier::forget`] where that window closes, bounds how long an entry answers after the device stopped admitting the host with no command of this value to show it.

use std::collections::VecDeque;

use super::super::ledger::EngineBudget;
use super::IO_UNIT;
use super::disk::{
    CommandToken, Completion, CompletionSink, Disk, DmaRange, LossWord, QuiesceStatus,
    RefusalReason, SubmitRefusal,
};
use super::geometry::{DeviceGeometry, DeviceRange};
use super::identify::AttachFacts;
use super::reach::SingleReach;
use super::reservation::{ReportError, ReservationCommand, ReservationLimits};
use super::status::{Classification, DeviceStatus};

/// Entries one set of the table holds; a range's set is fixed by its start.
const WAYS: usize = 4;

/// Records of ranges asked for, for each entry of the table.
const SEEN_PER_ENTRY: usize = 4;

const UNIT: u64 = IO_UNIT as u64;

/// What a [`ReadTier`] keeps and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadTierConfig {
    /// First device byte of the area whose reads may be kept, a multiple of [`IO_UNIT`].
    pub area_start: u64,
    /// One past the area's last byte. A read that leaves the area passes to the inner driver unseen.
    pub area_end: u64,
    /// Sets of the table, a power of two; the table holds four entries a set.
    pub sets: usize,
    /// Bytes one entry holds, a positive multiple of [`IO_UNIT`]. A longer read is never kept.
    pub entry_len: u32,
    /// The break-even interval of a one-unit range, in asked reads ([`ReadTierCounts::asked`]): a range of `units` units is kept when it is asked for again within `gap / units` such reads.
    pub gap: u64,
}

/// Why [`ReadTier::new`] refused a configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadTierError {
    /// The area's start is past its end or off a unit boundary.
    Area,
    /// The set count is zero or no power of two, or the table's size overflows.
    Sets,
    /// The entry length is zero or off a unit boundary.
    EntryLen,
    /// The budget or the allocator refused the table's memory.
    Memory,
}

/// One kept read: the range it names, the status the device gave it and the asked count at which it was kept or last answered.
#[derive(Debug, Clone, Copy)]
struct Entry {
    start: u64,
    /// The range's length in bytes; zero marks an empty entry.
    len: u32,
    status: DeviceStatus,
    used: u64,
}

const EMPTY: Entry = Entry {
    start: 0,
    len: 0,
    status: DeviceStatus::Kernel(0),
    used: 0,
};

/// The last time a range was asked for and found no entry.
#[derive(Debug, Clone, Copy)]
struct Seen {
    start: u64,
    /// Zero marks an unused record.
    len: u32,
    at: u64,
}

/// A read the inner driver holds whose bytes become an entry when it ends whole, unless a write overlaps it first.
#[derive(Debug, Clone, Copy)]
struct Fill {
    token: CommandToken,
    device: DeviceRange,
    memory: DmaRange,
    spoiled: bool,
}

/// Counts since construction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadTierCounts {
    /// Reads this value accepted while open that lie inside the area, are at most an entry long and name memory as long as their range.
    pub asked: u64,
    /// Reads answered from memory, each a device command the inner driver never received.
    pub answered: u64,
    /// Reads whose bytes became an entry.
    pub kept: u64,
    /// Entries dropped: by a write, a failure, a stop, a latched loss or [`ReadTier::forget`], and by a kept read that took another range's entry.
    pub dropped: u64,
}

/// One driver with a RAM tier in front of it; the module states what an entry is and the invariants each call keeps.
pub struct ReadTier<D: Disk> {
    inner: D,
    config: ReadTierConfig,
    /// The inner driver's queue depth, read once at construction (I7).
    depth: usize,
    /// Tokens accepted and neither delivered to a sink nor ended by a proven stop.
    outstanding: usize,
    /// The table: `WAYS` entries a set, a set's entries adjacent.
    entries: Vec<Entry>,
    /// Entry `at` owns the bytes from `at * entry_len`, of which its first `len` hold its read.
    bytes: Vec<u8>,
    /// The ranges asked for that found no entry, one record a hashed place.
    seen: Vec<Seen>,
    /// Reads the inner driver holds that are due to become entries.
    fills: Vec<Fill>,
    /// Writes the inner driver holds and has not reported.
    writes: Vec<(CommandToken, DeviceRange)>,
    /// Completions the inner driver reported and answered reads' completions that no sink has accepted, oldest first.
    ready: VecDeque<Completion>,
    /// Scratch for one pick from the inner driver; empty between picks that return.
    picked: Vec<Completion>,
    counts: ReadTierCounts,
    /// Set by a request to stop, a latched loss or a deposing status, each of which also empties the table; a closed value answers no read and records none to be kept.
    closed: bool,
}

/// Whether two device ranges share a byte.
fn overlap(a: DeviceRange, b: DeviceRange) -> bool {
    a.start() < b.end() && b.start() < a.end()
}

/// A range's start in units, multiplied out over 64 bits; each table takes a range's place from the product's bits above its lowest 24.
fn mix(start: u64) -> usize {
    ((start / UNIT).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 24) as usize
}

/// Whether `status` reports an error whatever length its command asked for.
fn errs(status: DeviceStatus) -> bool {
    match status {
        DeviceStatus::Nvme(_) => status.classify(0) != Classification::Success,
        DeviceStatus::Kernel(result) => result < 0,
    }
}

impl ReadTierConfig {
    /// The entries of the table and the bytes a value over a driver of `depth` commands allocates.
    fn sized(&self, depth: usize) -> Result<(usize, usize), ReadTierError> {
        if self.area_start > self.area_end || !self.area_start.is_multiple_of(UNIT) {
            return Err(ReadTierError::Area);
        }
        if self.entry_len == 0 || !u64::from(self.entry_len).is_multiple_of(UNIT) {
            return Err(ReadTierError::EntryLen);
        }
        if !self.sets.is_power_of_two() {
            return Err(ReadTierError::Sets);
        }
        let entries = self.sets.checked_mul(WAYS).ok_or(ReadTierError::Sets)?;
        let table = [
            (entries, std::mem::size_of::<Entry>()),
            (entries, self.entry_len as usize),
            (entries, SEEN_PER_ENTRY * std::mem::size_of::<Seen>()),
            (depth, std::mem::size_of::<Fill>()),
            (depth, std::mem::size_of::<(CommandToken, DeviceRange)>()),
            (depth, 3 * std::mem::size_of::<Completion>()),
        ];
        let bytes = table.iter().try_fold(0usize, |sum, &(count, size)| {
            sum.checked_add(count.checked_mul(size)?)
        });
        Ok((entries, bytes.ok_or(ReadTierError::Sets)?))
    }
}

/// A vector of `len` copies of `value`, or `Memory` where the allocator refuses it.
fn filled<T: Clone>(len: usize, value: T) -> Result<Vec<T>, ReadTierError> {
    let mut out = Vec::new();
    out.try_reserve_exact(len)
        .map_err(|_| ReadTierError::Memory)?;
    out.resize(len, value);
    Ok(out)
}

/// An empty vector with room for `capacity` values, or `Memory` where the allocator refuses it.
fn roomy<T>(capacity: usize) -> Result<Vec<T>, ReadTierError> {
    let mut out = Vec::new();
    out.try_reserve_exact(capacity)
        .map_err(|_| ReadTierError::Memory)?;
    Ok(out)
}

impl<D: Disk> ReadTier<D> {
    /// Wraps `inner`, which holds no command, and charges the table's memory to `budget`.
    ///
    /// # Errors
    ///
    /// The driver back with the first rule of [`ReadTierError`] the configuration breaks, or with `Memory`; the budget is then unchanged.
    pub fn new(
        inner: D,
        config: ReadTierConfig,
        budget: &mut EngineBudget,
    ) -> Result<Self, (D, ReadTierError)> {
        let depth = inner.geometry().queue_depth as usize;
        let built = (|| {
            let (entries, bytes) = config.sized(depth)?;
            let mut charged = *budget;
            (charged.charge(bytes)).map_err(|_| ReadTierError::Memory)?;
            let tables = (
                filled(entries, EMPTY)?,
                filled(entries * config.entry_len as usize, 0u8)?,
                filled(
                    entries * SEEN_PER_ENTRY,
                    Seen {
                        start: 0,
                        len: 0,
                        at: 0,
                    },
                )?,
                roomy(depth)?,
                roomy(depth)?,
                roomy::<Completion>(2 * depth)?,
                roomy(depth)?,
            );
            Ok((tables, charged))
        })();
        let ((entries, bytes, seen, fills, writes, ready, picked), charged) = match built {
            Ok(built) => built,
            Err(refusal) => return Err((inner, refusal)),
        };
        *budget = charged;
        Ok(Self {
            inner,
            config,
            depth,
            outstanding: 0,
            entries,
            bytes,
            seen,
            fills,
            writes,
            ready: VecDeque::from(ready),
            picked,
            counts: ReadTierCounts::default(),
            closed: false,
        })
    }

    /// The counts since construction.
    pub fn counts(&self) -> ReadTierCounts {
        self.counts
    }

    /// Empties the table and the record of ranges asked for, and bars every outstanding read from becoming an entry. The next read of every range reaches the inner driver.
    pub fn forget(&mut self) {
        for entry in &mut self.entries {
            self.counts.dropped += u64::from(entry.len != 0);
            entry.len = 0;
        }
        for seen in &mut self.seen {
            seen.len = 0;
        }
        for fill in &mut self.fills {
            fill.spoiled = true;
        }
    }

    /// `Ok` while fewer tokens than the queue depth are outstanding, and the `QueueFull` refusal otherwise.
    fn admit(&self) -> Result<(), SubmitRefusal> {
        if self.outstanding < self.depth {
            return Ok(());
        }
        Err(SubmitRefusal {
            reason: RefusalReason::QueueFull,
            code: None,
        })
    }

    /// Counts one token as outstanding ahead of `submit` and takes the count back where the inner driver refuses it. A submit that unwinds stays counted, as its command may be accepted (I10).
    fn counted(
        &mut self,
        submit: impl FnOnce(&mut D) -> Result<(), SubmitRefusal>,
    ) -> Result<(), SubmitRefusal> {
        self.outstanding += 1;
        let submitted = submit(&mut self.inner);
        if submitted.is_err() {
            self.outstanding -= 1;
        }
        submitted
    }

    /// Whether a read of `device` into `memory` may be answered or kept: an open value, a memory range as long as the device range, inside the area and at most an entry long. A latched loss closes the value here.
    fn eligible(&mut self, device: DeviceRange, memory: DmaRange) -> bool {
        if !self.closed && self.inner.lost() {
            self.forget();
            self.closed = true;
        }
        !self.closed
            && memory.byte_len() == device.byte_len()
            && device.byte_len() <= self.config.entry_len
            && device.start() >= self.config.area_start
            && device.end() <= self.config.area_end
    }

    /// The entries of the set `start` hashes to.
    fn set(&self, start: u64) -> std::ops::Range<usize> {
        let first = (mix(start) & (self.config.sets - 1)) * WAYS;
        first..first + WAYS
    }

    /// The entry that holds exactly `device`.
    fn find(&self, device: DeviceRange) -> Option<usize> {
        self.set(device.start()).find(|&at| {
            let entry = &self.entries[at];
            entry.len == device.byte_len() && entry.start == device.start()
        })
    }

    /// Records that `device` was asked for and found no entry, and returns whether it was asked for within its break-even interval before (DUE).
    fn due(&mut self, device: DeviceRange) -> bool {
        let at = mix(device.start()) & (self.seen.len() - 1);
        let (seen, now) = (&mut self.seen[at], self.counts.asked);
        let units = u64::from(device.byte_len()).div_ceil(UNIT);
        let due = seen.len == device.byte_len()
            && seen.start == device.start()
            && now - seen.at <= self.config.gap / units;
        *seen = Seen {
            start: device.start(),
            len: device.byte_len(),
            at: now,
        };
        due
    }

    /// Copies entry `at` into `memory` and queues the read's completion with the entry's status.
    ///
    /// # Safety
    ///
    /// `memory` is as long as the entry's range, mapped, and neither referenced nor read or written by any other path until `token`'s completion is picked.
    unsafe fn answer(&mut self, at: usize, token: CommandToken, memory: DmaRange) {
        self.counts.asked += 1;
        self.counts.answered += 1;
        let entry = &mut self.entries[at];
        entry.used = self.counts.asked;
        let held = &self.bytes[at * self.config.entry_len as usize..][..entry.len as usize];
        // SAFETY: `held` is `entry.len` bytes of this value's own allocation, which no caller's memory overlaps, and the caller keeps `memory`, of the same length, mapped and untouched by any other path, as this function requires.
        unsafe {
            std::ptr::copy_nonoverlapping(held.as_ptr(), memory.addr().as_ptr(), held.len());
        }
        self.ready.push_back(Completion {
            token,
            status: entry.status,
        });
    }

    /// Makes `fill`'s bytes the entry of its range: the entry that already holds the range, else an empty entry of its set, else the one kept or answered longest ago.
    fn keep(&mut self, fill: &Fill, status: DeviceStatus) {
        let oldest = || {
            (self.set(fill.device.start()))
                .min_by_key(|&at| (self.entries[at].len != 0, self.entries[at].used))
        };
        let same = self.find(fill.device);
        let at = same.or_else(oldest).unwrap_or_default();
        let len = fill.device.byte_len() as usize;
        let held = &mut self.bytes[at * self.config.entry_len as usize..][..len];
        // SAFETY: a fill is recorded only for a memory range as long as its device range, so `fill.memory` holds `len` bytes, which the caller keeps mapped and unreferenced until the completion is picked; the inner driver reported the read, so the device's access ended and its writes are visible here (I4), and the completion has reached no sink. `held` is this value's own allocation, which no caller's memory overlaps.
        unsafe {
            std::ptr::copy_nonoverlapping(
                fill.memory.addr().as_ptr().cast_const(),
                held.as_mut_ptr(),
                len,
            );
        }
        let entry = &mut self.entries[at];
        self.counts.dropped += u64::from(same.is_none() && entry.len != 0);
        self.counts.kept += 1;
        *entry = Entry {
            start: fill.device.start(),
            len: fill.device.byte_len(),
            status,
            used: self.counts.asked,
        };
    }

    /// Drops every entry `device` overlaps and bars every outstanding read it overlaps from becoming one (WRITE-DROPS).
    fn drop_overlapped(&mut self, device: DeviceRange) {
        for fill in &mut self.fills {
            fill.spoiled |= overlap(fill.device, device);
        }
        // An entry that overlaps starts less than an entry's length ahead of the write and inside the area.
        let reach = u64::from(self.config.entry_len) - UNIT;
        let from = (device.start().saturating_sub(reach)).max(self.config.area_start);
        let to = device.end().min(self.config.area_end);
        let starts = to.saturating_sub(from).div_ceil(UNIT);
        let shed = |entry: &mut Entry, counts: &mut ReadTierCounts| {
            let held =
                entry.start < device.end() && device.start() < entry.start + u64::from(entry.len);
            if entry.len != 0 && held {
                entry.len = 0;
                counts.dropped += 1;
            }
        };
        // A write that names more starts than the table has sets reads the whole table once.
        if starts as usize >= self.config.sets {
            for entry in &mut self.entries {
                shed(entry, &mut self.counts);
            }
            return;
        }
        for step in 0..starts {
            for at in self.set(from + step * UNIT) {
                shed(&mut self.entries[at], &mut self.counts);
            }
        }
    }

    /// Queues `completion`, which the inner driver just reported: a write's ends its record, a due read's bytes become an entry when the read ended whole with no write across it, and a completion that is no success empties the table (FAILURE-FORGETS).
    fn report(&mut self, completion: Completion) {
        let status = completion.status;
        let by_token = |token: &CommandToken| *token == completion.token;
        let requested = if let Some(at) = self.writes.iter().position(|(token, _)| by_token(token))
        {
            Some(self.writes.swap_remove(at).1.byte_len())
        } else if let Some(at) = self.fills.iter().position(|fill| by_token(&fill.token)) {
            let fill = self.fills.swap_remove(at);
            let whole = status.classify(fill.device.byte_len()) == Classification::Success;
            if whole && !fill.spoiled {
                self.keep(&fill, status);
            }
            Some(fill.device.byte_len())
        } else {
            None
        };
        let sound = match requested {
            Some(len) => status.classify(len) == Classification::Success,
            None => !errs(status),
        };
        if !sound {
            self.forget();
            self.closed |= status.deposes();
        }
        self.ready.push_back(completion);
    }

    /// Queues every completion in the scratch, each through [`report`](Self::report), and empties the scratch.
    fn absorb(&mut self) {
        for at in 0..self.picked.len() {
            self.report(self.picked[at]);
        }
        self.picked.clear();
    }

    /// Moves queued completions into `sink`, oldest first, until it refuses one. A delivered token is outstanding no longer; the count saturates for a driver that reports a token it never accepted.
    fn deliver(&mut self, sink: &mut CompletionSink<'_>) {
        while let Some(&completion) = self.ready.front() {
            if sink.push(completion).is_err() {
                break;
            }
            self.ready.pop_front();
            self.outstanding = self.outstanding.saturating_sub(1);
        }
    }
}

// SAFETY: every command but an answered read passes to the inner driver unchanged or is refused `QueueFull` here, and every answer of the inner driver passes back unchanged, so I1 to I12 hold for those commands as they hold for `D`. For an answered read, for a kept read and for a refusal made here:
// - I1 and I2: a refusal made here reaches no driver and leaves no token outstanding; a write refused here has dropped what it overlaps (WRITE-DROPS), which touches no memory of a caller. An answered read is accepted with `Ok` and its completion queued in the same call, so a later pick reports it once unless a proven stop comes first, which drops the queue.
// - I3 and I4: the one write to an answered read's memory is the copy in `answer`, inside the range and ended before the submit returns. A kept read's memory is only read, after the inner driver reported the read and before its completion reaches a sink.
// - I5 and I12: a completion taken from the inner driver or made for an answered read stays in `ready` until a sink accepts it, and the scratch keeps what an unwound inner pick pushed.
// - I6: `quiesce` closes the table at its first call, so no read is answered behind a request to stop, forwards the inner driver's answer and on `Stopped` drops every record and queued completion, so nothing accepted before the stop is reported or written afterwards, and every later submit reaches the stopped driver, which refuses it.
// - I7: an answered read's status is the one the device produced for a read of the same range, kept unchanged.
// - I8: the tables hold tokens and ranges of outstanding commands and no record of who owns a buffer; the entries' bytes are this value's own memory.
// - I9 and I11: this value owns `inner`, and with it the one command queue.
// - I10: a submit that unwinds in the inner driver leaves its token counted and, for a write, recorded, as for a command the device may hold: the record bars every read of its range from being kept until the driver reports the write or a stop is proven. A read whose submit unwinds is recorded as no read to be kept, and its completion, if one comes, passes through like any other.
unsafe impl<D: Disk> Disk for ReadTier<D> {
    fn geometry(&self) -> DeviceGeometry {
        self.inner.geometry()
    }

    /// Answers the read from the entry that holds exactly `device`, and otherwise submits it to the inner driver and, when the driver accepts it and the range is due, records it to become an entry.
    ///
    /// # Safety
    ///
    /// As for [`Disk::submit_read`]. An answered read's memory is written by this value, not by the device, and under the same obligation.
    ///
    /// # Errors
    ///
    /// `QueueFull` with the queue depth of tokens outstanding, answered reads included; otherwise the inner driver's refusal.
    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.admit()?;
        let eligible = self.eligible(device, memory);
        if eligible && let Some(at) = self.find(device) {
            // SAFETY: `eligible` holds only for a memory range as long as the device range, which is the entry's, and the caller's obligations for an accepted submit are the ones `answer` asks for.
            unsafe { self.answer(at, token, memory) };
            self.outstanding += 1;
            return Ok(());
        }
        // SAFETY: the caller's obligations for this submit are the ones the inner submit asks for.
        self.counted(|inner| unsafe { inner.submit_read(token, device, memory) })?;
        if !eligible {
            return Ok(());
        }
        self.counts.asked += 1;
        let quiet = !(self.writes.iter()).any(|&(_, write)| overlap(write, device));
        // The records of due reads and of writes hold outstanding tokens alone, which DEPTH keeps below the room each was built with.
        if self.due(device) && quiet {
            self.fills.push(Fill {
                token,
                device,
                memory,
                spoiled: false,
            });
        }
        Ok(())
    }

    /// Drops what `device` overlaps (WRITE-DROPS), then submits the write to the inner driver and records it until the driver reports it.
    ///
    /// # Safety
    ///
    /// As for [`Disk::submit_write`].
    ///
    /// # Errors
    ///
    /// `QueueFull` with the queue depth of tokens outstanding, answered reads included; otherwise the inner driver's refusal.
    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.drop_overlapped(device);
        self.admit()?;
        // The record stands ahead of the submit, so a submit that unwinds leaves it: the device may hold that write (I10), and no read of its range is kept while it may.
        self.writes.push((token, device));
        // SAFETY: the caller's obligations for this submit are the ones the inner submit asks for.
        let submitted = self.counted(|inner| unsafe { inner.submit_write(token, device, memory) });
        if submitted.is_err() {
            self.writes.pop();
        }
        submitted
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.inner.reservation_limits()
    }

    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.inner.single_reach()
    }

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.inner.check_reservation_report(bytes)
    }

    /// # Safety
    ///
    /// As for [`Disk::submit_reservation`].
    ///
    /// # Errors
    ///
    /// `QueueFull` with the queue depth of tokens outstanding, answered reads included; otherwise the inner driver's refusal.
    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.admit()?;
        // SAFETY: the caller's obligations for this submit are the ones the inner submit asks for.
        self.counted(|inner| unsafe { inner.submit_reservation(token, command, memory) })
    }

    /// Takes what the inner driver has ready into the queue, each completion through the table's rules, and delivers the queue oldest first. The inner driver is asked at every pick, whatever room `sink` has, so answered reads that fill the sink keep no device completion waiting behind them for good.
    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        // A pick of the inner driver that unwound left what it had pushed in the scratch.
        self.absorb();
        // DEPTH keeps the queue and the scratch within the room each was built with.
        self.inner
            .pick_completions(&mut CompletionSink::new(&mut self.picked, self.depth));
        self.absorb();
        self.deliver(sink);
    }

    fn admit_medium(&mut self, gate: &crate::storage::Fenced) {
        self.inner.admit_medium(gate);
    }

    /// Forwards the request, whose first call empties the table and closes it: a driver asked to stop may refuse every later submit, so no later read is answered here. A `Stopped` answer also drops every record and queued completion, which the stop leaves unreported (I6).
    fn quiesce(&mut self) -> QuiesceStatus {
        if !self.closed {
            self.forget();
            self.closed = true;
        }
        let status = self.inner.quiesce();
        if status == QuiesceStatus::Stopped {
            self.fills.clear();
            self.writes.clear();
            self.ready.clear();
            self.picked.clear();
            self.outstanding = 0;
        }
        status
    }

    fn service(&mut self) {
        self.inner.service();
    }

    fn lost(&self) -> bool {
        self.inner.lost()
    }

    fn loss_word(&self) -> Option<LossWord> {
        self.inner.loss_word()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.inner.attach_facts()
    }
}
