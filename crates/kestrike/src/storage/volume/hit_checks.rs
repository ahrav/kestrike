//! The owner queues hit chunks in the job ring for the checking thread to checksum with CRC32C. A [`Lent`] keeps the read buffer in place while the job is outstanding.

use std::cell::Cell;
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::ops::Range;
use std::sync::atomic::Ordering;

#[cfg(all(test, loom))]
use loom::sync::{
    Arc,
    atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64},
};
#[cfg(not(all(test, loom)))]
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64},
};

use super::super::geometry::UNIT_BYTES;
use super::super::prefetch::{LINE, hint_read};
use super::super::record::Crc32c;

pub(super) const HAND_LEAST: usize = 4096;

const DONE_BITS: u32 = 16;

pub(super) fn hands(range: &Range<usize>) -> bool {
    let unit = UNIT_BYTES as usize;
    range.len() >= HAND_LEAST && range.start / unit != (range.end - 1) / unit
}

pub(super) trait Rules {
    const SUM_FIRST: bool;
    const ONE_JOB: bool;
    const HELD: bool;
}

pub(super) struct Kept;

impl Rules for Kept {
    const SUM_FIRST: bool = true;
    const ONE_JOB: bool = true;
    const HELD: bool = true;
}

#[repr(align(128))]
struct Job {
    base: AtomicPtr<u8>,
    total: AtomicU32,
    first: AtomicU32,
    chunk: AtomicU32,
    done: AtomicU64,
}

#[repr(align(128))]
struct Told(AtomicU64);

struct Ring {
    told: Told,
    ended: AtomicBool,
    order: Box<[AtomicU32]>,
    jobs: Box<[Job]>,
    sums: Box<[AtomicU32]>,
    parts: usize,
}

fn parts_of(total: u32, first: u32, chunk: u32) -> u32 {
    if total <= first {
        1
    } else {
        1 + (total - first).div_ceil(chunk)
    }
}

fn span_of(part: u32, total: u32, first: u32, chunk: u32) -> (usize, usize) {
    if part == 0 {
        return (0, first.min(total) as usize);
    }
    let start = first + (part - 1) * chunk;
    (start as usize, chunk.min(total - start) as usize)
}

impl Ring {
    fn new(reads: u32, parts: u32) -> Self {
        let job = || Job {
            base: AtomicPtr::new(std::ptr::null_mut()),
            total: AtomicU32::new(0),
            first: AtomicU32::new(0),
            chunk: AtomicU32::new(0),
            done: AtomicU64::new(0),
        };
        let order = (reads as usize).next_power_of_two();
        Self {
            told: Told(AtomicU64::new(0)),
            ended: AtomicBool::new(false),
            order: (0..order).map(|_| AtomicU32::new(0)).collect(),
            jobs: (0..reads).map(|_| job()).collect(),
            sums: (0..reads as usize * parts as usize)
                .map(|_| AtomicU32::new(0))
                .collect(),
            parts: parts as usize,
        }
    }
}

pub(super) struct Ticket {
    slot: u32,
    parts: u32,
    seq: u64,
}

pub(super) enum Settled<'h> {
    Free,
    Out,
    Back(&'h [AtomicU32]),
    Ended,
}

pub(super) struct HitChecks {
    ring: Arc<Ring>,
    told: u64,
    out: u32,
    free: Vec<u32>,
}

impl HitChecks {
    pub(super) fn charge(reads: u32, parts: u32) -> Option<usize> {
        if reads == 0 || parts == 0 || u64::from(parts) >> DONE_BITS != 0 {
            return None;
        }
        let reads = reads as usize;
        let order = reads.checked_next_power_of_two()?;
        let sums = reads.checked_mul(parts as usize)?;
        size_of::<Ring>()
            .checked_add(order.checked_mul(size_of::<AtomicU32>())?)?
            .checked_add(reads.checked_mul(size_of::<Job>())?)?
            .checked_add(sums.checked_mul(size_of::<AtomicU32>())?)?
            .checked_add(reads.checked_mul(size_of::<u32>())?)
    }

    pub(super) fn start(reads: u32, parts: u32, crc: Crc32c) -> Option<(Self, HitTaker)> {
        Self::charge(reads, parts)?;
        let ring = Arc::new(Ring::new(reads, parts));
        let taker = HitTaker {
            ring: Arc::clone(&ring),
            crc,
            next: 0,
            part: 0,
        };
        let checks = Self {
            ring,
            told: 0,
            out: 0,
            free: (0..reads).rev().collect(),
        };
        Some((checks, taker))
    }

    pub(super) fn out(&self) -> u32 {
        self.out
    }
}

impl HitChecks {
    fn hand<R: Rules>(&mut self, bytes: &[u8], first: u32, chunk: u32) -> Option<Ticket> {
        let ring = &*self.ring;
        let total = u32::try_from(bytes.len()).ok().filter(|&total| total > 0)?;
        let parts = parts_of(total, first, chunk.max(1));
        if chunk == 0 || parts as usize > ring.parts || ring.ended.load(Ordering::Acquire) {
            return None;
        }
        let slot = *self.free.last()?;
        if R::ONE_JOB {
            self.free.pop();
        }
        let job = &ring.jobs[slot as usize];
        job.base.store(bytes.as_ptr().cast_mut(), Ordering::Relaxed);
        job.total.store(total, Ordering::Relaxed);
        job.first.store(first, Ordering::Relaxed);
        job.chunk.store(chunk, Ordering::Relaxed);
        ring.order[self.told as usize & (ring.order.len() - 1)].store(slot, Ordering::Relaxed);
        self.told += 1;
        ring.told.0.store(self.told, Ordering::Release);
        self.out += 1;
        Some(Ticket {
            slot,
            parts,
            seq: self.told,
        })
    }

    fn back(&self, ticket: &Ticket) -> Option<bool> {
        let ring = &*self.ring;
        let back = ticket.seq << DONE_BITS | u64::from(ticket.parts);
        let done = &ring.jobs[ticket.slot as usize].done;
        if done.load(Ordering::Acquire) == back {
            Some(true)
        } else if ring.ended.load(Ordering::Acquire) {
            Some(done.load(Ordering::Acquire) == back)
        } else {
            None
        }
    }

    fn give_back<R: Rules>(&mut self, ticket: Ticket) {
        if R::ONE_JOB {
            self.free.push(ticket.slot);
        }
        self.out -= 1;
    }
}

pub struct HitTaker {
    ring: Arc<Ring>,
    crc: Crc32c,
    next: u64,
    part: u32,
}

impl HitTaker {
    pub(super) fn step<R: Rules>(&mut self, fold: impl FnOnce(*const u8, usize) -> u32) -> bool {
        let ring = &*self.ring;
        let told = ring.told.0.load(Ordering::Acquire);
        if self.next == told {
            return false;
        }
        let mask = ring.order.len() - 1;
        let place = |job: &Job| {
            (
                job.base.load(Ordering::Relaxed).cast_const(),
                job.total.load(Ordering::Relaxed),
                job.first.load(Ordering::Relaxed),
                job.chunk.load(Ordering::Relaxed),
            )
        };
        let slot = ring.order[self.next as usize & mask].load(Ordering::Relaxed) as usize;
        let job = &ring.jobs[slot];
        let (base, total, first, chunk) = place(job);
        let parts = parts_of(total, first, chunk);
        let ahead = if self.part + 1 < parts {
            let (start, len) = span_of(self.part + 1, total, first, chunk);
            Some((base.wrapping_add(start), len))
        } else if self.next + 1 < told {
            let next = ring.order[(self.next + 1) as usize & mask].load(Ordering::Relaxed);
            let (base, total, first, chunk) = place(&ring.jobs[next as usize]);
            Some((base, span_of(0, total, first, chunk).1))
        } else {
            None
        };
        if let Some((from, len)) = ahead {
            for line in (0..len).step_by(LINE) {
                hint_read(from.wrapping_add(line));
            }
        }
        let (start, len) = span_of(self.part, total, first, chunk);
        let sum = fold(base.wrapping_add(start), len);
        self.part += 1;
        let done = (self.next + 1) << DONE_BITS | u64::from(self.part);
        let slot_sum = &ring.sums[slot * ring.parts + self.part as usize - 1];
        if R::SUM_FIRST {
            slot_sum.store(sum, Ordering::Relaxed);
            job.done.store(done, Ordering::Release);
        } else {
            job.done.store(done, Ordering::Release);
            slot_sum.store(sum, Ordering::Relaxed);
        }
        if self.part == parts {
            self.part = 0;
            self.next += 1;
        }
        true
    }
}

impl Drop for HitTaker {
    fn drop(&mut self) {
        self.ring.ended.store(true, Ordering::Release);
    }
}

pub(super) struct Lent<B, R: Rules = Kept> {
    held: ManuallyDrop<B>,
    ticket: Cell<Option<Ticket>>,
    rules: PhantomData<R>,
}

impl<B: Arrived, R: Rules> Lent<B, R> {
    pub(super) fn new(held: B) -> Self {
        Self {
            held: ManuallyDrop::new(held),
            ticket: Cell::new(None),
            rules: PhantomData,
        }
    }

    pub(super) fn held(&self) -> &B {
        &self.held
    }

    pub(super) fn is_out(&self) -> bool {
        let ticket = self.ticket.take();
        let out = ticket.is_some();
        self.ticket.set(ticket);
        out
    }

    pub(super) fn hand(
        &self,
        hits: &mut HitChecks,
        range: Range<usize>,
        first: u32,
        chunk: u32,
    ) -> bool {
        if self.is_out() {
            return false;
        }
        let ticket =
            (self.held.arrived().get(range)).and_then(|bytes| hits.hand::<R>(bytes, first, chunk));
        let handed = ticket.is_some();
        self.ticket.set(ticket);
        handed
    }

    pub(super) fn settle<'h>(&self, hits: &'h mut HitChecks) -> Settled<'h> {
        let Some(ticket) = self.ticket.take() else {
            return Settled::Free;
        };
        let Some(back) = hits.back(&ticket) else {
            self.ticket.set(Some(ticket));
            return Settled::Out;
        };
        let (slot, parts) = (ticket.slot as usize, ticket.parts as usize);
        hits.give_back::<R>(ticket);
        if back {
            Settled::Back(&hits.ring.sums[slot * hits.ring.parts..][..parts])
        } else {
            Settled::Ended
        }
    }

    pub(super) fn into_held(self) -> B {
        assert!(
            !self.is_out(),
            "a hold gives its bytes up with its job back"
        );
        let mut hold = ManuallyDrop::new(self);
        // SAFETY: `ManuallyDrop` suppresses `Lent::drop`, so this call takes sole ownership of `held`.
        unsafe { ManuallyDrop::take(&mut hold.held) }
    }
}

impl<B, R: Rules> Drop for Lent<B, R> {
    fn drop(&mut self) {
        if !R::HELD || self.ticket.get_mut().is_none() {
            // SAFETY: `into_held` suppresses this drop for the hold it empties, so `held` is dropped once.
            unsafe { ManuallyDrop::drop(&mut self.held) }
        }
    }
}

/// # Safety
///
/// The bytes `arrived` returns stay at one address, unchanged, for the value's whole life, wherever the value moves.
pub(super) unsafe trait Arrived {
    fn arrived(&self) -> &[u8];
}

// SAFETY: a read's bytes lie in its pool buffer, which the device has finished writing and which stays the read's until the value drops.
unsafe impl Arrived for super::super::device::ReadDone<'_> {
    fn arrived(&self) -> &[u8] {
        self.bytes()
    }
}

impl HitTaker {
    pub fn take_one(&mut self) -> bool {
        let crc = self.crc;
        self.step::<Kept>(|base, len| {
            // SAFETY: the owner took `base..base + len` from the arrived bytes of a `Lent`, which keeps them in place and unchanged until it sees this job's last count or this taker's drop.
            crc.checksum(unsafe { std::slice::from_raw_parts(base, len) })
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksApartRefusal {
    Given,
    Shape,
    Budget(super::super::ledger::EngineBudgetExceeded),
}

impl<P: super::super::os::Platform, D: super::super::device::Disk> super::Volume<'_, '_, P, D> {
    pub fn check_hits_apart(
        &mut self,
        budget: &mut super::super::ledger::EngineBudget,
    ) -> Result<HitTaker, ChecksApartRefusal> {
        if self.hits.is_some() {
            return Err(ChecksApartRefusal::Given);
        }
        let buffers = self
            .arena
            .report(super::super::device::PoolKind::ReadResponse)
            .count;
        let parts = self.read_windows;
        let bytes = HitChecks::charge(buffers, parts).ok_or(ChecksApartRefusal::Shape)?;
        budget.charge(bytes).map_err(ChecksApartRefusal::Budget)?;
        let (checks, taker) =
            HitChecks::start(buffers, parts, self.crc).ok_or(ChecksApartRefusal::Shape)?;
        self.hits = Some(checks);
        Ok(taker)
    }

    pub fn hit_jobs_out(&self) -> u32 {
        self.hits.as_ref().map_or(0, HitChecks::out)
    }
}
