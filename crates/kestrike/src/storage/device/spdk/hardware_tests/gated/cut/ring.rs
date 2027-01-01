//! [`Ring::set`] writes through `MAP_SHARED`, so completed writes remain visible through the file after a signal
//! terminates the process.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::ptr::NonNull;

use crate::storage::{Completion, ControllerEvent, DeviceStatus};

const FORM: u64 = 0x6b63_7574_0000_0002;
pub(crate) const ENTRIES: usize = 4096;
const HEAD: usize = 24;
pub(crate) const LEN: usize = (HEAD + 2 * ENTRIES) * 8;
pub(crate) const UNSET: u64 = u64::MAX;
const FULL: usize = 1;
const NEXT: usize = 2;
const SHUT_AT: usize = 3;
const SHUT_WORD: usize = 4;
const LOOK_NS: usize = 5;
const OPEN: usize = 6;
const SIGNAL_NS: usize = 7;
const TOLD_AT: usize = 8;
const CYCLE: usize = 9;
const TOLD_NS: usize = 10;
const TOLD_OPEN: usize = 11;
/// A stretch of full polls goes on over polls below the full load where a full poll follows the first of them
/// within `GAP_NS`.
const GAP_NS: u64 = 80_000;
/// The run's name stands in the header's last eight words, padded with zero bytes.
const RUN: usize = 16;

/// The run and the cycle that a record of a cut states.
pub(crate) type Named = (String, u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Read,
    Write,
    /// A read or a write below the metadata prefix of the layout the tenure runs on.
    Metadata,
    Reservation,
}

pub(crate) type Hook = Box<dyn FnMut()>;

/// `due` is the end's count of full polls, and for the word the nanoseconds of the standing stretch of full polls.
pub(crate) struct At {
    pub(crate) due: u64,
    pub(crate) hook: Hook,
}

pub(crate) struct Ring {
    words: NonNull<u64>,
    full: Held,
    tell: RefCell<Option<At>>,
    end: RefCell<Option<At>>,
    open: RefCell<HashMap<u64, Kind>>,
    held: Cell<Held>,
    prefix: Cell<u64>,
    next: Cell<u64>,
    fulls: Cell<u64>,
    /// The time of the first poll of the standing stretch, [`UNSET`] ahead of the first full poll, and of the first
    /// poll below the full load behind its last full one, [`UNSET`] where that one is the last poll.
    stretch: Cell<(u64, u64)>,
    shut: Cell<bool>,
}

pub(crate) fn now_ns() -> u64 {
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC).unwrap_or(UNSET)
}

impl Ring {
    pub(crate) fn mapped(
        file: &File,
        (full, named): (Held, &Named),
        (tell, end): (Option<At>, Option<At>),
    ) -> Result<Self, String> {
        let mut run = [0; 64];
        (run.get_mut(..named.0.len()))
            .ok_or_else(|| format!("ring: the run {:?} passes 64 bytes", named.0))?
            .copy_from_slice(named.0.as_bytes());
        (file.set_len(LEN as u64)).map_err(|error| format!("ring length: {error}"))?;
        // SAFETY: The kernel selects an available address range for the `LEN`-byte shared mapping, so every
        // existing mapping of the process stays in place.
        let base = unsafe {
            let access = libc::PROT_READ | libc::PROT_WRITE;
            let shared = libc::MAP_SHARED;
            libc::mmap(
                std::ptr::null_mut(),
                LEN,
                access,
                shared,
                file.as_raw_fd(),
                0,
            )
        };
        let words = (base != libc::MAP_FAILED)
            .then(|| NonNull::new(base.cast::<u64>()))
            .flatten()
            .ok_or_else(|| format!("ring mapping: {}", std::io::Error::last_os_error()))?;
        let ring = Self {
            words,
            full,
            tell: RefCell::new(tell),
            end: RefCell::new(end),
            open: RefCell::new(HashMap::new()),
            held: Cell::new(Held::default()),
            prefix: Cell::new(0),
            next: Cell::new(0),
            fulls: Cell::new(0),
            stretch: Cell::new((UNSET, UNSET)),
            shut: Cell::new(false),
        };
        for (at, word) in [(0, FORM), (FULL, full.word()), (NEXT, 0), (CYCLE, named.1)] {
            ring.set(at, word);
        }
        for (at, word) in run.as_chunks::<8>().0.iter().enumerate() {
            ring.set(RUN + at, u64::from_le_bytes(*word));
        }
        let unset = [SHUT_AT, SHUT_WORD, LOOK_NS, OPEN, SIGNAL_NS];
        for at in unset.into_iter().chain([TOLD_AT, TOLD_NS, TOLD_OPEN]) {
            ring.set(at, UNSET);
        }
        Ok(ring)
    }

    fn set(&self, at: usize, word: u64) {
        assert!(at < LEN / 8, "a ring word lies inside the mapping");
        // SAFETY: The mapping holds `LEN` writable bytes from a page-aligned base for the ring's life, and the
        // assertion above keeps word `at` inside it.
        unsafe { self.words.add(at).write_volatile(word.to_le()) };
    }

    pub(crate) fn lay(&self, prefix: u64) {
        self.prefix.set(prefix);
    }

    /// `kind` for a command that starts at or beyond the prefix, and a metadata command below it.
    pub(crate) fn at(&self, start: u64, kind: Kind) -> Kind {
        match start < self.prefix.get() {
            true => Kind::Metadata,
            false => kind,
        }
    }

    pub(crate) fn submitted(&self, token: u64, kind: Kind) {
        if self.open.borrow_mut().insert(token, kind).is_none() {
            self.held.set(self.held.get().with(kind, 1));
        }
    }

    /// `entered` writes the entry of a poll, and the shut-out's words where the poll shows one. It returns the open
    /// commands and the entry's index of a poll at the full load. A poll below it is noted for the standing stretch. It
    /// counts no full poll and runs no hook, so a pick of the driver that unwound stands in the ring and ends no cut.
    pub(crate) fn entered(
        &self,
        at_ns: u64,
        picked: &[Completion],
        lost: bool,
    ) -> Option<(Held, u64)> {
        let mut deposed = None;
        for completion in picked {
            if let Some(kind) = self.open.borrow_mut().remove(&completion.token.raw()) {
                self.held.set(self.held.get().with(kind, -1));
            }
            let status = completion.status;
            let shuts = status.deposes() || ControllerEvent::of_status(status).is_some();
            deposed = deposed.or(shuts.then_some(status));
        }
        if self.shut.get() {
            return None;
        }
        let (held, index) = (self.held.get(), self.next.get());
        let slot = HEAD + 2 * (index as usize % ENTRIES);
        for (at, word) in [(slot, at_ns), (slot + 1, held.word()), (NEXT, index + 1)] {
            self.set(at, word);
        }
        self.next.set(index + 1);
        if deposed.is_some() || lost {
            self.shut.set(true);
            let word = match deposed {
                Some(DeviceStatus::Nvme(raw)) => u64::from(raw),
                Some(DeviceStatus::Kernel(result)) => (1 << 32) | u64::from(result.unsigned_abs()),
                Some(DeviceStatus::Unsent) => unreachable!("an unsent command deposes no owner"),
                None => 2 << 32,
            };
            self.set(SHUT_AT, index);
            self.set(SHUT_WORD, word);
            return None;
        }
        if !held.holds(self.full) {
            let (begun, below) = self.stretch.get();
            self.stretch.set((begun, below.min(at_ns)));
            return None;
        }
        Some((held, index))
    }

    /// `looked` is [`entered`](Self::entered) for a pick that returned: a full poll counts, and runs the hook that is due.
    pub(crate) fn looked(&self, at_ns: u64, picked: &[Completion], lost: bool) {
        let Some((held, index)) = self.entered(at_ns, picked, lost) else {
            return;
        };
        let (mut begun, below) = self.stretch.get();
        if begun == UNSET || at_ns.saturating_sub(below) > GAP_NS {
            begun = at_ns;
        }
        self.stretch.set((begun, UNSET));
        self.fulls.set(self.fulls.get() + 1);
        let stood = at_ns.saturating_sub(begun);
        if let Some(mut tell) = (self.tell.borrow_mut()).take_if(|tell| stood >= tell.due) {
            for (at, word) in [(TOLD_AT, index), (TOLD_NS, at_ns), (TOLD_OPEN, held.word())] {
                self.set(at, word);
            }
            (tell.hook)();
        }
        let mut end = self.end.borrow_mut();
        if let Some(end) = (end.as_mut()).filter(|end| self.fulls.get() >= end.due) {
            self.set(LOOK_NS, at_ns);
            self.set(OPEN, held.word());
            self.set(SIGNAL_NS, now_ns());
            (end.hook)();
        }
    }
}

impl Drop for Ring {
    fn drop(&mut self) {
        // SAFETY: `mapped` created this `LEN`-byte mapping, and the ring holds its only pointer.
        unsafe { libc::munmap(self.words.as_ptr().cast(), LEN) };
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) reads: u16,
    pub(crate) writes: u16,
    pub(crate) metadata: u16,
    pub(crate) reservations: u16,
}

impl Held {
    /// Whether the reads and the payload writes each stand at `full`'s or above.
    pub(crate) fn holds(self, full: Self) -> bool {
        self.reads >= full.reads && self.writes >= full.writes
    }

    fn with(mut self, kind: Kind, by: i16) -> Self {
        let count = match kind {
            Kind::Read => &mut self.reads,
            Kind::Write => &mut self.writes,
            Kind::Metadata => &mut self.metadata,
            Kind::Reservation => &mut self.reservations,
        };
        *count = count.saturating_add_signed(by);
        self
    }

    pub(crate) fn word(self) -> u64 {
        let [reads, writes, metadata, reservations] =
            [self.reads, self.writes, self.metadata, self.reservations].map(u64::from);
        reads | writes << 16 | metadata << 32 | reservations << 48
    }

    pub(crate) fn of(word: u64) -> Self {
        let part = |shift: u32| (word >> shift) as u16;
        Self {
            reads: part(0),
            writes: part(16),
            metadata: part(32),
            reservations: part(48),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stated {
    pub(crate) named: Named,
    pub(crate) full: Held,
    pub(crate) first: u64,
    pub(crate) entries: Vec<(u64, Held)>,
    /// The shut-out's entry and its status word.
    pub(crate) shut: Option<(u64, u64)>,
    pub(crate) end: Option<(u64, Held, u64)>,
    /// The entry at which the owner sent its word, that entry's time and its open commands. The header
    /// keeps them behind the ring's wrap.
    pub(crate) told: Option<(u64, u64, Held)>,
}

impl Stated {
    pub(crate) fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != LEN {
            return Err(format!("ring: {} bytes, expected {LEN}", bytes.len()));
        }
        let word = |at: usize| {
            let mut raw = [0; 8];
            raw.copy_from_slice(&bytes[at * 8..at * 8 + 8]);
            u64::from_le_bytes(raw)
        };
        if word(0) != FORM {
            return Err(format!("ring: form {:#x}, expected {FORM:#x}", word(0)));
        }
        let next = word(NEXT);
        let first = next.saturating_sub(ENTRIES as u64);
        let entry = |index: u64| {
            let slot = HEAD + 2 * (index as usize % ENTRIES);
            (word(slot), Held::of(word(slot + 1)))
        };
        let end = match [LOOK_NS, OPEN, SIGNAL_NS].map(word) {
            [UNSET, UNSET, UNSET] => None,
            [look, open, signal] if look != UNSET && open != UNSET && signal != UNSET => {
                Some((look, Held::of(open), signal))
            }
            partial => return Err(format!("ring: the end's words are partial: {partial:?}")),
        };
        let shut = match [SHUT_AT, SHUT_WORD].map(word) {
            [UNSET, UNSET] => None,
            [at, status] if at != UNSET && status != UNSET => Some((at, status)),
            partial => {
                return Err(format!(
                    "ring: the shut-out's words are partial: {partial:?}"
                ));
            }
        };
        if shut.is_some_and(|(at, _)| at < first || at >= next) {
            return Err(format!(
                "ring: the shut-out's entry {shut:?} lies outside {first}..{next}"
            ));
        }
        let told = match [TOLD_AT, TOLD_NS, TOLD_OPEN].map(word) {
            [UNSET, UNSET, UNSET] => None,
            [at, at_ns, open] if at != UNSET && at_ns != UNSET && open != UNSET => {
                Some((at, at_ns, Held::of(open)))
            }
            partial => return Err(format!("ring: the word's words are partial: {partial:?}")),
        };
        let run: Vec<u8> = (bytes[RUN * 8..HEAD * 8].iter().copied())
            .take_while(|byte| *byte != 0)
            .collect();
        let run = String::from_utf8(run).map_err(|_| "ring: the run's name".to_owned())?;
        Ok(Self {
            named: (run, word(CYCLE)),
            full: Held::of(word(FULL)),
            first,
            entries: (first..next).map(entry).collect(),
            shut,
            end,
            told,
        })
    }
}
