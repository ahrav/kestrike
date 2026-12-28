use std::cell::UnsafeCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::JoinHandle;

use super::super::record::{Crc32c, ZeroRuns};
use super::read::Verifying;

pub(super) const WINDOWS: usize = 64;
const FRAGMENTS: usize = WINDOWS + 1;
const WORDS: usize = 2 + WINDOWS + FRAGMENTS + 4 * FRAGMENTS;
const UNWOUND: u32 = u32::MAX;

pub type Digester = Box<dyn FnMut(&[u8; 16], &[u8]) -> [u8; 16] + Send>;

#[repr(align(128))]
struct Line<T>(T);

#[derive(Clone, Copy)]
#[repr(C, align(64))]
struct Job {
    addr: usize,
    len: u32,
    row: u32,
    window: u32,
    window_cut: u32,
    fragment: u32,
    fragment_cut: u32,
    ends: u32,
    key: [u8; 16],
}

const IDLE: Job = Job {
    addr: 0,
    len: 0,
    row: 0,
    window: 0,
    window_cut: 0,
    fragment: 0,
    fragment_cut: 0,
    ends: 0,
    key: [0; 16],
};

struct Ring<T> {
    tail: Line<AtomicU32>,
    slots: Box<[UnsafeCell<T>]>,
    mask: u32,
}

impl<T: Copy> Ring<T> {
    fn new(len: usize, idle: T) -> Self {
        debug_assert!(len.is_power_of_two());
        Self {
            tail: Line(AtomicU32::new(0)),
            slots: (0..len).map(|_| UnsafeCell::new(idle)).collect(),
            mask: len as u32 - 1,
        }
    }

    fn push(&self, tail: u32, value: T) {
        // SAFETY: the consumer reads slot `tail` after the store below publishes it, and the jobs out stay below
        // the ring's length, so the consumer has read the record that stood in this slot.
        unsafe { *self.slots[(tail & self.mask) as usize].get() = value };
        self.tail.0.store(tail.wrapping_add(1), Ordering::Release);
    }

    fn take(&self, head: u32) -> Option<T> {
        if self.tail.0.load(Ordering::Acquire) == head {
            return None;
        }
        // SAFETY: the load above read a tail past `head`, so the producer finished writing this slot, and its
        // next write of the slot follows the owner's adoption of this record.
        Some(unsafe { *self.slots[(head & self.mask) as usize].get() })
    }
}

#[repr(align(64))]
struct Row(UnsafeCell<[u32; WORDS]>);

#[derive(Clone, Copy)]
struct Done {
    row: u32,
    ran: u32,
}

struct Shared {
    jobs: Ring<Job>,
    done: Ring<Done>,
    rows: Box<[Row]>,
    stop: AtomicBool,
    gone: AtomicBool,
}

// SAFETY: a ring's slot is written by its one producer before the tail's `Release` store and read by its one
// consumer behind the `Acquire` load. A row is written by the worker between its take of the row's job and
// its push of that job's done record, and read by the owner behind the adoption of that record.
unsafe impl Sync for Shared {}

fn counts(job: &Job) -> (usize, usize) {
    let (len, cut) = (job.len as usize, job.window_cut as usize);
    let windows = match len {
        0 => 0,
        len if len <= cut => 1,
        len => 1 + (len - cut).div_ceil(job.window as usize),
    };
    let fragments = match len.checked_sub(job.fragment_cut as usize) {
        Some(rest) if job.fragment > 0 => {
            let fragment = job.fragment as usize;
            rest / fragment + usize::from(job.ends != 0 && !rest.is_multiple_of(fragment))
        }
        _ => 0,
    };
    (windows, fragments)
}

fn run(
    job: &Job,
    words: &mut [u32; WORDS],
    crc: Crc32c,
    runs: &mut ZeroRuns,
    digest: &mut Digester,
) {
    let (windows, fragments) = counts(job);
    // SAFETY: the owner pushed the job from a read the device completed, with a range inside that read's
    // buffer, and its lent table holds the buffer's one handle until it adopts this job's done record.
    let bytes = unsafe { std::slice::from_raw_parts(job.addr as *const u8, job.len as usize) };
    let (window, fragment, len) = (job.window as usize, job.fragment as usize, bytes.len());
    let (mut at, mut closed, mut digested) = (0, 0, 0);
    let (mut window_end, mut window_crc) = (job.window_cut as usize, 0);
    let mut span_end = match fragment {
        0 => len,
        _ => (job.fragment_cut as usize).min(len),
    };
    let mut whole = false;
    loop {
        let span = at..span_end;
        let mut span_crc = 0;
        while at < span_end {
            let end = span_end.min(window_end);
            let piece = crc.checksum(&bytes[at..end]);
            let run = runs.run(crc, (end - at) as u64);
            window_crc = crc.combine(window_crc, &run, piece);
            span_crc = crc.combine(span_crc, &run, piece);
            at = end;
            if at == window_end {
                words[2 + closed] = window_crc;
                closed += 1;
                window_crc = 0;
                window_end += window;
            }
        }
        if whole {
            let value = digest(&job.key, &bytes[span]);
            words[2 + windows + digested] = span_crc;
            let base = 2 + windows + fragments + 4 * digested;
            for (word, part) in words[base..base + 4]
                .iter_mut()
                .zip(value.as_chunks::<4>().0)
            {
                *word = u32::from_le_bytes(*part);
            }
            digested += 1;
        }
        if at == len {
            break;
        }
        (span_end, whole) = if len - at >= fragment {
            (at + fragment, true)
        } else {
            (len, job.ends != 0)
        };
    }
    if closed < windows {
        words[2 + closed] = window_crc;
    }
    words[0] = windows as u32;
    words[1] = fragments as u32;
}

fn work(shared: &Shared, crc: Crc32c, mut digest: Digester) {
    let mut runs = ZeroRuns::new();
    let (mut taken, mut pushed) = (0_u32, 0_u32);
    loop {
        let Some(job) = shared.jobs.take(taken) else {
            if shared.stop.load(Ordering::Relaxed) {
                break;
            }
            std::hint::spin_loop();
            continue;
        };
        taken = taken.wrapping_add(1);
        let from = crate::probe::ticks();
        // SAFETY: the row is the worker's from its job's take above to the push of that job's done record
        // below, and the owner reads it behind its adoption of that record.
        let words = unsafe { &mut *shared.rows[job.row as usize].0.get() };
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(&job, words, crc, &mut runs, &mut digest);
        }));
        if ran.is_err() {
            words[0] = UNWOUND;
        }
        let spent = crate::probe::ticks().wrapping_sub(from);
        crate::probe::byte_worked(spent, u64::from(job.len));
        let done = Done {
            row: job.row,
            ran: spent.min(u64::from(u32::MAX)) as u32,
        };
        shared.done.push(pushed, done);
        pushed = pushed.wrapping_add(1);
    }
    shared.gone.store(true, Ordering::Release);
}

pub(super) struct Lent<'a> {
    pub(super) slot: u32,
    pub(super) generation: u64,
    pub(super) verifying: Verifying<'a>,
}

type Keyed = (u64, [u8; 16], u32);

#[derive(Clone, Copy, Default)]
struct Pushed {
    at: u64,
    model: u64,
    turn: u64,
}

#[derive(Clone)]
pub(super) struct Cuts {
    pub(super) span: std::ops::Range<usize>,
    pub(super) window: u32,
    pub(super) window_cut: u32,
    pub(super) payload: u64,
    pub(super) ends: bool,
}

#[derive(Clone, Copy, Default)]
struct Meta {
    key: [u8; 16],
    fragment: u32,
    fragment_cut: u32,
}

pub struct Worked<'w> {
    words: &'w [u32; WORDS],
    meta: Meta,
}

impl Worked<'_> {
    pub fn key(&self) -> &[u8; 16] {
        &self.meta.key
    }

    pub fn fragment(&self, offset: usize) -> Option<(u32, [u8; 16])> {
        let (windows, fragments) = (self.words[0] as usize, self.words[1] as usize);
        let fragment = self.meta.fragment as usize;
        let rest = offset.checked_sub(self.meta.fragment_cut as usize)?;
        if fragment == 0 || !rest.is_multiple_of(fragment) || rest / fragment >= fragments {
            return None;
        }
        let at = rest / fragment;
        let base = 2 + windows + fragments + 4 * at;
        let mut digest = [0; 16];
        for (part, word) in digest
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(&self.words[base..])
        {
            *part = word.to_le_bytes();
        }
        Some((self.words[2 + windows + at], digest))
    }
}

pub(super) struct ByteWork<'a> {
    shared: Arc<Shared>,
    handle: Option<JoinHandle<()>>,
    inline: Option<(Crc32c, ZeroRuns, Digester)>,
    free: u64,
    pushed: u32,
    adopted: u32,
    least: usize,
    lent: Box<[Option<Lent<'a>>]>,
    stamps: Box<[Pushed]>,
    meta: Box<[Meta]>,
    keys: Box<[Option<Keyed>]>,
}

impl<'a> ByteWork<'a> {
    pub(super) fn start(
        (buffers, reads): (usize, usize),
        crc: Crc32c,
        digest: Digester,
        (cpu, inline): (Option<usize>, bool),
        least: usize,
    ) -> std::io::Result<Self> {
        let ring = buffers.next_power_of_two() * 2;
        let idle = Done { row: 0, ran: 0 };
        let shared = Arc::new(Shared {
            jobs: Ring::new(ring, IDLE),
            done: Ring::new(ring, idle),
            rows: (0..buffers)
                .map(|_| Row(UnsafeCell::new([0; WORDS])))
                .collect(),
            stop: AtomicBool::new(false),
            gone: AtomicBool::new(false),
        });
        let (handle, inline) = if inline {
            (None, Some((crc, ZeroRuns::new(), digest)))
        } else {
            let worker = Arc::clone(&shared);
            let builder = std::thread::Builder::new().name("byte-worker".to_owned());
            #[expect(
                clippy::disallowed_methods,
                reason = "the byte worker reads DMA memory by address and is joined by its owner's drop"
            )]
            let handle = builder.spawn(move || {
                if let Some(cpu) = cpu
                    && let Some(set) = super::CpuSet::from_cpus(&[cpu])
                {
                    let _ = set.apply_current();
                }
                work(&worker, crc, digest);
            })?;
            (Some(handle), None)
        };
        Ok(Self {
            shared,
            handle,
            inline,
            free: 0,
            pushed: 0,
            adopted: 0,
            least,
            lent: (0..buffers).map(|_| None).collect(),
            stamps: vec![Pushed::default(); buffers].into_boxed_slice(),
            meta: vec![Meta::default(); buffers].into_boxed_slice(),
            keys: vec![None; reads].into_boxed_slice(),
        })
    }

    pub(super) fn set_key(&mut self, slot: u32, generation: u64, key: [u8; 16], fragment: u32) {
        self.keys[slot as usize] = Some((generation, key, fragment));
    }

    pub(super) fn takes(&self, len: usize, windows: usize) -> bool {
        len >= self.least
            && windows <= WINDOWS
            && (self.inline.is_some() || !self.shared.gone.load(Ordering::Acquire))
    }

    pub(super) fn walks(&self) -> bool {
        self.inline.is_some()
    }

    fn job(
        &mut self,
        cuts: Cuts,
        (slot, generation): (u32, u64),
        verifying: &Verifying<'a>,
    ) -> Job {
        let (key, fragment) = match self.keys[slot as usize] {
            Some((named, key, fragment)) if named == generation => (key, fragment),
            _ => ([0; 16], 0),
        };
        let fragment_cut = match fragment {
            0 => 0,
            fragment => {
                let fragment = u64::from(fragment);
                ((fragment - cuts.payload % fragment) % fragment) as u32
            }
        };
        let row = verifying.done.buffer_index();
        let bytes = &verifying.done.bytes()[cuts.span];
        self.meta[row] = Meta {
            key,
            fragment,
            fragment_cut,
        };
        Job {
            addr: bytes.as_ptr() as usize,
            len: bytes.len() as u32,
            row: row as u32,
            window: cuts.window,
            window_cut: cuts.window_cut,
            fragment,
            fragment_cut,
            ends: u32::from(cuts.ends),
            key,
        }
    }

    pub(super) fn lend(&mut self, cuts: Cuts, lent: Lent<'a>) {
        let job = self.job(cuts, (lent.slot, lent.generation), &lent.verifying);
        let row = job.row as usize;
        self.stamps[row] = Pushed {
            at: crate::probe::ticks(),
            model: crate::probe::vnow(),
            turn: crate::probe::turns().1,
        };
        debug_assert!(self.lent[row].is_none(), "a buffer holds one job");
        self.lent[row] = Some(lent);
        self.shared.jobs.push(self.pushed, job);
        self.pushed = self.pushed.wrapping_add(1);
    }

    pub(super) fn walk(&mut self, cuts: Cuts, read: (u32, u64), verifying: &mut Verifying<'a>) {
        let job = self.job(cuts, read, verifying);
        let Some((crc, runs, digest)) = self.inline.as_mut() else {
            return;
        };
        // SAFETY: a `ByteWork` that walks started no worker thread, so the owner thread alone reaches the rows.
        let words = unsafe { &mut *self.shared.rows[job.row as usize].0.get() };
        run(&job, words, *crc, runs, digest);
        verifying.worked = true;
    }

    pub(super) fn out(&self) -> u32 {
        self.pushed.wrapping_sub(self.adopted)
    }

    pub(super) fn adopt(&mut self) -> Option<(Lent<'a>, bool)> {
        if self.out() == 0 {
            return None;
        }
        let done = self.shared.done.take(self.adopted)?;
        let row = done.row as usize;
        let pushed = self.stamps[row];
        let ran = u64::from(done.ran);
        let out = if crate::probe::model() {
            let ends = pushed.model.max(self.free) + ran;
            if crate::probe::vnow() < ends {
                return None;
            }
            self.free = ends;
            crate::probe::vnow() - pushed.model
        } else {
            crate::probe::ticks().saturating_sub(pushed.at)
        };
        self.adopted = self.adopted.wrapping_add(1);
        crate::probe::byte_span(crate::probe::turns().1 - pushed.turn, out, ran);
        let lent = self.lent[row].take()?;
        Some((lent, self.words(row)[0] == UNWOUND))
    }

    fn words(&self, row: usize) -> &[u32; WORDS] {
        debug_assert!(
            self.lent[row].is_none(),
            "the owner reads a row behind its adoption"
        );
        // SAFETY: the row's job is adopted, so the worker finished writing the row, and the owner pushes the
        // row's next job through `&mut self`, which ends this borrow first.
        unsafe { &*self.shared.rows[row].0.get() }
    }

    pub(super) fn windows(&self, row: usize) -> &[u32] {
        let words = self.words(row);
        &words[2..2 + (words[0] as usize).min(WINDOWS)]
    }

    pub(super) fn worked(&self, row: usize) -> Worked<'_> {
        Worked {
            words: self.words(row),
            meta: self.meta[row],
        }
    }
}

impl Drop for ByteWork<'_> {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
