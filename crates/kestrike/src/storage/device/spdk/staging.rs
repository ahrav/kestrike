//! Completion staging for the SPDK driver: one preallocated record per
//! accepted command and a FIFO of terminals, filled only by native callbacks.
//!
//! - A record holds an accepted command's token until its terminal is
//!   delivered or a proven stop supersedes it, so a new submit never
//!   overwrites a pending terminal.
//! - The FIFO holds one entry per accepted command at most, so any burst of
//!   callbacks, including failure and abort fanout past the native polling
//!   limit, fits without loss.
//! - A staged terminal is deliverable only after the driver certifies it: a
//!   terminal staged during a completion poll that returned success on a
//!   healthy controller. A terminal staged during a failing poll, a submit,
//!   admin processing, or teardown may be a software abort with the device
//!   still able to reach the buffer, so it stays held until a proven stop
//!   discards it.
//! - Callbacks write only into this state, never allocate, and never panic.
//! - The state and the callback contexts live in allocations [`Slots`] owns
//!   through raw pointers, so moving the driver never invalidates a pointer
//!   native code holds. They are freed only by [`Slots::free`].

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::ptr::NonNull;

use spdk_sys as sys;

use super::super::parts::{PartEnd, Parts};
use super::super::shape::AttachShape;
use super::super::status::{Classification, ControllerEvent, DeviceStatus};
use super::certify::{self, Record};
use super::completion_ring::Ring;
use crate::storage::IO_UNIT;

const NO_READ: (u64, u64) = (u64::MAX, u64::MAX);

const PINS: usize = 256;

/// A power-of-two `EDGE_SLOTS` above 1 lets [`edge_slot`] select the full slot range from the high product bits.
const EDGE_SLOTS: usize = 4096;

const _: () = assert!(EDGE_SLOTS.is_power_of_two() && EDGE_SLOTS > 1);

/// Selecting high product bits lets lower offset bits influence the slot even when offsets share trailing zeros.
fn edge_slot(edge: u64) -> usize {
    (edge.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (u64::BITS - EDGE_SLOTS.trailing_zeros())) as usize
}

/// `Edges` counts the read ranges that [`Staging`] holds, each a half-open `start..end` of byte offsets: `begins`
/// by the slot of `start` and `ends` by the slot of `end`. A count is exact while it is below `u8::MAX`, and one
/// that reached `u8::MAX` stays there until [`clear`](Self::clear). A zero in `begins` rules out a held range
/// that starts at an offset of that slot, and a zero in `ends` one that ends there.
struct Edges {
    begins: Box<[u8; EDGE_SLOTS]>,
    ends: Box<[u8; EDGE_SLOTS]>,
}

impl Edges {
    fn new() -> Self {
        Self {
            begins: Box::new([0; EDGE_SLOTS]),
            ends: Box::new([0; EDGE_SLOTS]),
        }
    }

    fn keep(&mut self, (began, ended): (u64, u64)) {
        for count in [
            &mut self.begins[edge_slot(began)],
            &mut self.ends[edge_slot(ended)],
        ] {
            *count = count.saturating_add(1);
        }
    }

    fn forget(&mut self, (began, ended): (u64, u64)) {
        for count in [
            &mut self.begins[edge_slot(began)],
            &mut self.ends[edge_slot(ended)],
        ] {
            if *count != u8::MAX {
                *count = count.saturating_sub(1);
            }
        }
    }

    /// `false` guarantees that no held range ends at `start` or begins at `end`. `true` holds for such a range,
    /// when a held end collides with `start` or a held start collides with `end`, and when either queried count
    /// remains at `u8::MAX`.
    fn may_touch(&self, (start, end): (u64, u64)) -> bool {
        self.ends[edge_slot(start)] != 0 || self.begins[edge_slot(end)] != 0
    }

    fn clear(&mut self) {
        self.begins.fill(0);
        self.ends.fill(0);
    }
}

#[cfg(test)]
thread_local! {
    /// `LOOKED` counts the read ranges that placements of new reads compared on this thread.
    pub(super) static LOOKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `out` counts the qpair's commands that await a terminal, and `rung` counts those of them whose entry a
/// submission doorbell covered: `out` as the qpair's last ordinary completion poll left it, less the terminals its
/// reaping polls staged for the qpair since. An ordinary completion poll rings the submission doorbell and a
/// reaping poll rings none, so `out > rung` means unsent commands.
#[derive(Clone, Copy)]
pub(crate) struct Queue {
    pub(crate) ring: Ring,
    pub(crate) out: u32,
    pub(crate) rung: u32,
}

pub(crate) const LIST_PIECES: usize = crate::storage::device::LIST_HOLDS + 2;

/// The driver holds an accepted read pending native submission.
#[derive(Clone, Copy)]
pub(crate) struct Held {
    pub(crate) index: u32,
    pub(crate) pair: usize,
    pub(crate) lba: u64,
    pub(crate) count: u32,
    pub(crate) payload: *mut c_void,
}

/// `UNSENT` encodes the generic NVMe Invalid Field in Command status with Do Not Retry set.
const UNSENT: u16 = 0x8000 | (0x02 << 1);

/// The staging state. Native callbacks reach it through the pointers in the
/// per-record contexts while the driver is inside a native call, so the
/// driver reaches it only between native calls and through [`Slots::staging`].
pub(crate) struct Staging {
    records: Box<[Record]>,
    fifo: Box<[u32]>,
    head: usize,
    len: usize,
    certified: usize,
    free: Vec<u32>,
    placed: Box<[u32]>,
    queues: Box<[Queue]>,
    /// Each record's read range, or [`NO_READ`]. [`keep_read`](Self::keep_read),
    /// [`forget_read`](Self::forget_read) and [`discard`](Self::discard) update `ranges` and `edges` together.
    ranges: Box<[(u64, u64)]>,
    edges: Edges,
    /// `follows` marks, among the records that hold a read at the device, those of a volume's following reads. Every read sets its record's mark anew.
    follows: Box<[bool]>,
    commands: u32,
    first: usize,
    second_at: u32,
    pieces: Box<[(*mut c_void, u32)]>,
    listed: Box<[u8]>,
    cursors: Box<[(u8, u32)]>,
    pins: Box<[((u32, u64), u32)]>,
    /// The cell retains accepted reads pending native submission so `drop_held` can release their records.
    pub(crate) held: Vec<Held>,
    /// `failed_write` is `true` once a write accepted since the last `discard` staged an error status.
    pub(crate) failed_write: bool,
    /// `polled` identifies the active completion poll's qpair.
    polled: Option<u32>,
    pub(crate) crossed: u64,
    /// Completions for records that were not accepted, and completions with no
    /// completion entry, which a correct native layer never produces.
    pub(crate) strays: u64,
    /// Timeout reports and the last `(qpair, command ID)` reported.
    pub(crate) timeouts: u64,
    pub(crate) last_timeout: Option<(usize, u16)>,
    /// `event` retains the first controller event reported by a staged status.
    pub(crate) event: Option<ControllerEvent>,
    pub(crate) parts: Parts,
}

/// One record's callback argument: the staging cell and the record index.
/// A callback names its command by record index alone, so it stages into whichever command holds the record when it runs.
/// The driver trusts the finality of SPDK v25.05.1 that [`Native`](super::native::Native)'s contract states: an accepted command gets exactly one callback and none after it, so its record is reusable once its terminal is delivered.
pub(crate) struct Context {
    staging: *const UnsafeCell<Staging>,
    index: u32,
}

/// The owner of the staging cell and the contexts. Dropping it leaks both,
/// so a pointer native code still holds never dangles; only [`free`](Self::free) releases them.
pub(crate) struct Slots {
    cell: NonNull<UnsafeCell<Staging>>,
    contexts: NonNull<[Context]>,
}

impl Slots {
    /// Staging for `depth` accepted commands, with each record's stable callback context.
    #[cfg(test)]
    pub(crate) fn new(depth: u32) -> Self {
        Self::over(depth, &[Ring::new(std::ptr::null(), 1)], depth)
    }

    /// Staging accepts `depth` commands across the qpairs served by `rings`. Each qpair holds `commands` commands, and
    /// `depth` is at most `rings.len() * commands`.
    pub(crate) fn over(depth: u32, rings: &[Ring], commands: u32) -> Self {
        Self::preferring(depth, rings, commands, (0, 0))
    }

    pub(crate) fn preferring(
        depth: u32,
        rings: &[Ring],
        commands: u32,
        (first, second_at): (usize, u32),
    ) -> Self {
        debug_assert!(u64::from(depth) <= rings.len() as u64 * u64::from(commands));
        let staging = Staging {
            records: vec![Record::Free; depth as usize].into_boxed_slice(),
            fifo: vec![0; depth as usize].into_boxed_slice(),
            head: 0,
            len: 0,
            certified: 0,
            free: (0..depth).rev().collect(),
            placed: vec![0; depth as usize].into_boxed_slice(),
            queues: (rings.iter())
                .map(|&ring| Queue {
                    ring,
                    out: 0,
                    rung: 0,
                })
                .collect(),
            ranges: vec![NO_READ; depth as usize].into_boxed_slice(),
            edges: Edges::new(),
            follows: vec![false; depth as usize].into_boxed_slice(),
            commands,
            first,
            second_at: second_at.min(commands),
            pieces: vec![(std::ptr::null_mut(), 0); depth as usize * LIST_PIECES]
                .into_boxed_slice(),
            listed: vec![0; depth as usize].into_boxed_slice(),
            cursors: vec![(0, 0); depth as usize].into_boxed_slice(),
            pins: vec![((u32::MAX, u64::MAX), 0); PINS].into_boxed_slice(),
            held: Vec::with_capacity(depth as usize),
            failed_write: false,
            polled: None,
            crossed: 0,
            strays: 0,
            timeouts: 0,
            last_timeout: None,
            event: None,
            parts: Parts::holding(depth as usize),
        };
        let cell = NonNull::from(Box::leak(Box::new(UnsafeCell::new(staging))));
        let contexts: Box<[Context]> = (0..depth)
            .map(|index| Context {
                staging: cell.as_ptr(),
                index,
            })
            .collect();
        Self {
            cell,
            contexts: NonNull::from(Box::leak(contexts)),
        }
    }

    /// The staging state.
    ///
    /// # Safety
    ///
    /// No native call that can run a callback is in progress, and no other
    /// reference from this method is live.
    pub(crate) unsafe fn staging(&mut self) -> &mut Staging {
        // SAFETY: the caller's contract; the cell lives until `free`.
        unsafe { &mut *self.cell.as_ref().get() }
    }

    /// The completion callback argument for record `index`.
    pub(crate) fn context(&self, index: u32) -> *mut c_void {
        // SAFETY: `index` is below the depth `new` built, and the contexts live until `free`.
        unsafe {
            (&raw const (*self.contexts.as_ptr())[index as usize])
                .cast_mut()
                .cast()
        }
    }

    /// A second handle to the same cell and contexts. The holders of the two handles agree which one of
    /// them uses the cell at a time.
    pub(crate) fn share(&self) -> Self {
        Self {
            cell: self.cell,
            contexts: self.contexts,
        }
    }

    /// The timeout callback argument.
    pub(crate) fn timeout_arg(&self) -> *mut c_void {
        self.cell.as_ptr().cast()
    }

    /// Frees the state and contexts.
    ///
    /// # Safety
    ///
    /// Native code holds no pointer from [`context`](Self::context) or
    /// [`timeout_arg`](Self::timeout_arg) and will run no callback with one.
    pub(crate) unsafe fn free(self) {
        // SAFETY: both allocations came from `Box::leak` in `new` and nothing else reaches them.
        unsafe {
            drop(Box::from_raw(self.contexts.as_ptr()));
            drop(Box::from_raw(self.cell.as_ptr()));
        }
    }
}

impl Staging {
    pub(crate) fn accepted(&self) -> usize {
        self.records.len() - self.free.len()
    }

    /// Takes a free record for `token`, or `None` when every record is accepted.
    pub(crate) fn accept(&mut self, token: u64) -> Option<u32> {
        let pair = match self.queues[self.first].out < self.commands {
            true => self.first,
            false => self.least(),
        };
        self.accept_on(token, pair)
    }

    /// `accept_write` reuses a lane's qpair while its pin matches. On a pin mismatch, it chooses a qpair with the fewest outstanding commands. It returns `None` if the chosen qpair has at least `commands` outstanding commands or all records are in use. For `lane == None`, it delegates to `accept`.
    pub(crate) fn accept_write(&mut self, token: u64, lane: Option<(u32, u64)>) -> Option<u32> {
        let Some(lane) = lane else {
            return self.accept(token);
        };
        let at = lane.0 as usize % PINS;
        let (pinned, kept) = self.pins[at];
        let pair = match pinned == lane {
            true => kept as usize,
            false => self.least(),
        };
        if self.queues[pair].out >= self.commands {
            return None;
        }
        let index = self.accept_on(token, pair)?;
        self.pins[at] = (lane, pair as u32);
        Some(index)
    }

    /// With multiple qpairs, a read uses the first touching held range's qpair that has room, and otherwise the
    /// qpair [`open`](Self::open) selects. `accept_read` scans held ranges only when
    /// `edges.may_touch((start, end))` returns `true`.
    pub(crate) fn accept_read(&mut self, token: u64, (start, end): (u64, u64)) -> Option<u32> {
        if self.queues.len() == 1 {
            return self.accept_on(token, 0);
        }
        if !self.edges.may_touch((start, end)) {
            let pair = self.open(end - start);
            return self.accept_on(token, pair);
        }
        let joins = |&(began, ended): &(u64, u64)| {
            #[cfg(test)]
            LOOKED.set(LOOKED.get() + 1);
            ended == start || began == end
        };
        let beside = (self.ranges.iter().zip(&self.placed))
            .find(|&(range, &pair)| joins(range) && self.queues[pair as usize].out < self.commands);
        let pair = beside.map_or_else(|| self.open(end - start), |(_, &pair)| pair as usize);
        self.accept_on(token, pair)
    }

    fn open(&self, bytes: u64) -> usize {
        let short = bytes <= AttachShape::SHORT_BLOCKS * IO_UNIT as u64;
        match short && self.queues[self.first].out < self.second_at {
            true => self.first,
            false => self.least(),
        }
    }

    pub(crate) fn keep_read(&mut self, index: u32, range: (u64, u64), follows: bool) {
        self.forget_read(index);
        if range != NO_READ {
            self.ranges[index as usize] = range;
            self.follows[index as usize] = follows;
            self.edges.keep(range);
        }
    }

    fn forget_read(&mut self, index: u32) {
        let range = std::mem::replace(&mut self.ranges[index as usize], NO_READ);
        if range != NO_READ {
            self.edges.forget(range);
        }
    }

    /// How many reads are at the device, `most` at the most, and how many records are free. A following read counts here: behind a short queue it holds commands and the place of a read.
    pub(crate) fn reading(&self, most: u32) -> (u32, u32) {
        (self.tokens(most, |read, _| read), self.free.len() as u32)
    }

    /// How many reads, or writes, are at the device, `most` at the most. A command in parts counts once. A start's read and a checkpoint's count among the reads, and a following read counts as neither.
    pub(crate) fn standing(&self, reads: bool, most: u32) -> u32 {
        self.tokens(most, |read, follows| read == reads && !(read && follows))
    }

    /// The distinct tokens at the device, `most` at the most, of the records for which `counts` holds. It is given whether the record holds a read and whether the record bears a following read's mark, which has a meaning for a read alone.
    fn tokens(&self, most: u32, counts: impl Fn(bool, bool) -> bool) -> u32 {
        let mut seen = [0; 8];
        let most = seen.len().min(most as usize);
        let mut count = 0;
        for ((record, range), follows) in (self.records.iter().zip(&self.ranges)).zip(&self.follows)
        {
            let Record::Accepted { token } = *record else {
                continue;
            };
            let counted = counts(*range != NO_READ, *follows) && !seen[..count].contains(&token);
            if counted && count < most {
                seen[count] = token;
                count += 1;
            }
        }
        count as u32
    }

    pub(crate) fn list(&mut self, index: u32, pieces: impl Iterator<Item = (*mut c_void, u32)>) {
        let first = index as usize * LIST_PIECES;
        let mut count = 0;
        for (place, piece) in self.pieces[first..first + LIST_PIECES]
            .iter_mut()
            .zip(pieces)
        {
            *place = piece;
            count += 1;
        }
        self.listed[index as usize] = count;
        self.cursors[index as usize] = (0, 0);
    }

    fn reset(&mut self, index: u32, offset: u32) {
        let Some(&count) = self.listed.get(index as usize) else {
            return;
        };
        let first = index as usize * LIST_PIECES;
        let (mut piece, mut within) = (0, offset);
        while piece < count && within >= self.pieces[first + usize::from(piece)].1 {
            within -= self.pieces[first + usize::from(piece)].1;
            piece += 1;
        }
        self.cursors[index as usize] = (piece, within);
    }

    fn next(&mut self, index: u32) -> Option<(*mut c_void, u32)> {
        let (piece, within) = *self.cursors.get(index as usize)?;
        if piece >= self.listed[index as usize] {
            return None;
        }
        let (address, len) = self.pieces[index as usize * LIST_PIECES + usize::from(piece)];
        self.cursors[index as usize] = (piece + 1, 0);
        Some((address.wrapping_byte_add(within as usize), len - within))
    }

    fn least(&self) -> usize {
        let mut least = self.first;
        for pair in 0..self.queues.len() {
            if self.queues[pair].out < self.queues[least].out {
                least = pair;
            }
        }
        least
    }

    /// `long_pair` returns the first qpair with room for `parts` commands while the ledger has room and `parts`
    /// records are free.
    pub(crate) fn long_pair(&self, parts: u32) -> Option<usize> {
        if !self.parts.room() || self.free.len() < parts as usize {
            return None;
        }
        (self.queues.iter()).position(|queue| queue.out.saturating_add(parts) <= self.commands)
    }

    pub(crate) fn accept_on(&mut self, token: u64, pair: usize) -> Option<u32> {
        let index = self.free.pop()?;
        debug_assert!(
            certify::takes(self.records[index as usize]),
            "a free-list record holds no command"
        );
        debug_assert!(self.queues[pair].out < self.commands, "the qpair has room");
        self.records[index as usize] = Record::Accepted { token };
        self.placed[index as usize] = pair as u32;
        self.queues[pair].out += 1;
        Some(index)
    }

    pub(crate) fn placed(&self, index: u32) -> usize {
        self.placed[index as usize] as usize
    }

    pub(crate) fn out(&self, pair: usize) -> u32 {
        self.queues[pair].out
    }

    #[inline(always)]
    pub(crate) fn queue(&self, pair: usize) -> &Queue {
        &self.queues[pair]
    }

    pub(crate) fn rings(&self) -> Box<[Ring]> {
        self.queues.iter().map(|queue| queue.ring).collect()
    }

    /// `took` records a completion poll of `pair` that returned `entries`.
    #[inline(always)]
    pub(crate) fn took(&mut self, pair: usize, entries: i32) {
        let queue = &mut self.queues[pair];
        queue.rung = queue.out;
        if entries > 0 {
            queue.ring.advance(entries.cast_unsigned());
        }
    }

    /// `reaped` records a reaping poll of `pair` that returned `entries`, where `before` is the qpair's `out` ahead
    /// of the poll. The poll rang no submission doorbell and each terminal it staged for the qpair ended a rung
    /// command, so `rung` falls by those terminals, `before - out`, and stops at 0. The poll took its entries from
    /// the completion ring as an ordinary poll does, so the ring's position moves as [`took`](Self::took) moves it.
    #[inline(always)]
    pub(crate) fn reaped(&mut self, pair: usize, entries: i32, before: u32) {
        let queue = &mut self.queues[pair];
        queue.rung = queue.rung.saturating_sub(before - queue.out);
        if entries > 0 {
            queue.ring.advance(entries.cast_unsigned());
        }
    }

    pub(crate) fn poll(&mut self, pair: Option<u32>) {
        self.polled = pair;
    }

    /// Returns a record whose submission the native layer refused.
    pub(crate) fn refuse(&mut self, index: u32) {
        if matches!(self.records[index as usize], Record::Accepted { .. }) {
            self.queues[self.placed[index as usize] as usize].out -= 1;
        }
        self.records[index as usize] = Record::Free;
        self.forget_read(index);
        self.free.push(index);
    }

    /// `drop_held` releases records for reads pending native submission.
    pub(crate) fn drop_held(&mut self) {
        while let Some(read) = self.held.pop() {
            self.refuse(read.index);
        }
    }

    /// Stages a terminal for `index`; called from the completion callback.
    fn stage(&mut self, index: u32, status: u16) {
        let Some(record) = self.records.get_mut(index as usize) else {
            self.strays += 1;
            return;
        };
        let Some(staged) = certify::stage(*record, status) else {
            self.strays += 1;
            return;
        };
        if status == UNSENT {
            // The record stays accepted until a proven stop.
            self.event.get_or_insert(ControllerEvent::Reset);
            return;
        }
        *record = staged;
        if DeviceStatus::Nvme(status).classify(0) != Classification::Success {
            self.note_event(index, status);
        }
        self.forget_read(index);
        let pair = self.placed[index as usize];
        self.crossed += u64::from(self.polled != Some(pair));
        let out = &mut self.queues[pair as usize].out;
        *out = out.saturating_sub(1);
        let mut slot = self.head + self.len;
        if slot >= self.fifo.len() {
            slot -= self.fifo.len();
        }
        self.fifo[slot] = index;
        self.len += 1;
    }

    /// `stage` calls `note_event` before clearing the range so `note_event` can use `NO_READ` to identify a failed write.
    #[cold]
    #[inline(never)]
    fn note_event(&mut self, index: u32, status: u16) {
        self.failed_write |= self.ranges[index as usize] == NO_READ;
        self.event = self
            .event
            .or(ControllerEvent::of_status(DeviceStatus::Nvme(status)));
    }

    /// Terminals staged and not yet delivered.
    pub(crate) fn staged(&self) -> usize {
        self.len
    }

    /// Certified terminals awaiting delivery.
    pub(crate) fn certified(&self) -> usize {
        self.certified
    }

    /// Makes every staged terminal deliverable.
    pub(crate) fn certify(&mut self) {
        self.certified = self.len;
    }

    /// Delivers at most `limit` certified terminals, oldest first, freeing their records.
    #[inline(always)]
    pub(crate) fn deliver(
        &mut self,
        limit: usize,
        mut push: impl FnMut(u64, DeviceStatus),
    ) -> usize {
        let count = certify::deliverable(limit, self.certified);
        for _ in 0..count {
            let index = self.fifo[self.head];
            let next = self.head + 1;
            self.head = if next == self.fifo.len() { 0 } else { next };
            self.len -= 1;
            self.certified -= 1;
            if let Some((token, status)) = certify::terminal(self.records[index as usize]) {
                let status = DeviceStatus::Nvme(status);
                let end = match self.parts.idle() {
                    true => PartEnd::Single,
                    false => {
                        let success = status.classify(0) == Classification::Success;
                        self.parts.ended(token, status, success)
                    }
                };
                match end {
                    PartEnd::Single | PartEnd::Whole => push(token, status),
                    PartEnd::Out => {}
                    PartEnd::Posted(posted) => push(token, posted),
                    PartEnd::Unsent => push(token, DeviceStatus::Unsent),
                }
            }
            self.records[index as usize] = Record::Free;
            self.free.push(index);
        }
        count
    }

    /// Forgets every staged terminal and accepted record after a proven stop.
    pub(crate) fn discard(&mut self) {
        self.records.fill(Record::Free);
        self.free.clear();
        self.free.extend((0..self.records.len() as u32).rev());
        for queue in &mut self.queues {
            (queue.out, queue.rung) = (0, 0);
        }
        self.ranges.fill(NO_READ);
        self.edges.clear();
        self.held.clear();
        self.parts.clear();
        self.failed_write = false;
        (self.head, self.len, self.certified) = (0, 0, 0);
    }
}

/// The NVMe completion callback: copies the complete 16-bit status into the record's staging.
/// SPDK runs each accepted command's callback once, on the driver's thread, inside a native call the driver makes; only a completion poll's terminals can certify, and a poll may run callbacks and still return a negative result, so certification follows the poll's return.
///
/// # Safety
///
/// `arg` is a [`Slots::context`] whose slots are alive, and `cpl` is null or
/// a valid completion; the driver is inside the native call that runs this
/// callback and holds no reference into the staging.
pub(crate) unsafe extern "C" fn complete(arg: *mut c_void, cpl: *const sys::spdk_nvme_cpl) {
    // SAFETY: the caller's contract.
    unsafe {
        let Some(context) = arg.cast::<Context>().as_ref() else {
            return;
        };
        let staging = &mut *(*context.staging).get();
        // A missing completion cannot prove the command's end, so the record stays accepted.
        let Some(cpl) = cpl.as_ref() else {
            staging.strays += 1;
            return;
        };
        staging.stage(context.index, cpl.__bindgen_anon_1.status_raw);
    }
}

/// SPDK calls `reset_list` to set the read position to byte `offset` in the write list identified by `arg`.
///
/// # Safety
///
/// `arg` is a [`Slots::context`] whose slots are alive. The driver is inside the native call that runs this callback and holds no reference into the staging.
pub(crate) unsafe extern "C" fn reset_list(arg: *mut c_void, offset: u32) {
    // SAFETY: `arg` points at a live context, its staging cell is alive, and the driver holds no reference into the cell during the native call.
    unsafe {
        let Some(context) = arg.cast::<Context>().as_ref() else {
            return;
        };
        (*(*context.staging).get()).reset(context.index, offset);
    }
}

/// On success, `next_piece` stores the address at the read position and the number of bytes remaining in that piece, advances to the next piece, and returns 0. It returns -1 if any pointer argument is null or the cursor identifies no piece.
///
/// # Safety
///
/// `arg` meets the requirements of [`reset_list`], and `address` and `length` are null or valid for one write each.
pub(crate) unsafe extern "C" fn next_piece(
    arg: *mut c_void,
    address: *mut *mut c_void,
    length: *mut u32,
) -> std::ffi::c_int {
    // SAFETY: `arg` points at a live context whose staging cell the driver leaves unreferenced during the native call, and the null checks precede the two writes.
    unsafe {
        let Some(context) = arg.cast::<Context>().as_ref() else {
            return -1;
        };
        if address.is_null() || length.is_null() {
            return -1;
        }
        let Some((piece, len)) = (*(*context.staging).get()).next(context.index) else {
            return -1;
        };
        address.write(piece);
        length.write(len);
        0
    }
}

/// The controller timeout callback: records the report and nothing else.
///
/// # Safety
///
/// `arg` is a [`Slots::timeout_arg`] whose slots are alive, under the same contract as [`complete`].
pub(crate) unsafe extern "C" fn timed_out(
    arg: *mut c_void,
    _ctrlr: *mut sys::spdk_nvme_ctrlr,
    qpair: *mut sys::spdk_nvme_qpair,
    cid: u16,
) {
    // SAFETY: the caller's contract.
    unsafe {
        let Some(cell) = arg.cast::<UnsafeCell<Staging>>().cast_const().as_ref() else {
            return;
        };
        let staging = &mut *cell.get();
        staging.timeouts = staging.timeouts.wrapping_add(1);
        staging.last_timeout = Some((qpair.addr(), cid));
    }
}
