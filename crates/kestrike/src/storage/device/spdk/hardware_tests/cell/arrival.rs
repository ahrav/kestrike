//! Under `Word::Fragments`, the word `fragments` of `KESTRIKE_CELL_BODIES`, a fill takes its body in wire fragments.
//!
//! Per turn, `Arrival::check` folds at most `Turn::fragments` fragments, and `Arrival::copy` copies at most `Turn::copy_bytes` bytes to storage.

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

use serde_json::{Value, json};

use super::inputs::Reader;
use super::ops::{BLOCK, Class, Pool, Slice};
use crate::net::{FRAGMENT_LEN, HEADER_LEN};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::RigVolume;
use crate::storage::{Crc32c, Disk, ReceiveError, WorkBudget, WritableFill, ZeroRun};

pub(crate) const FRAGMENT: usize = FRAGMENT_LEN as usize;
const PAGE: usize = 4096;
const WHOLE: usize = 0;
const TAIL: usize = 1;
const FIXED: usize = 2;
const ENTRY: usize = size_of::<u32>();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    Whole,
    Fragments,
}

impl Word {
    pub(crate) const VARIABLE: &'static str = "BODIES";
    pub(crate) const RULE: &'static str = "whole or fragments";

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Whole => "whole",
            Self::Fragments => "fragments",
        }
    }

    pub(crate) fn named(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<Self, String> {
        match Reader(var).set(Self::VARIABLE)?.as_deref() {
            None | Some("whole") => Ok(Self::Whole),
            Some("fragments") => Ok(Self::Fragments),
            Some(other) => Err(Reader::refused(Self::VARIABLE, other, Self::RULE)),
        }
    }
}

pub(crate) const PACE: &str = "ARRIVAL_US";
pub(crate) const PACE_RULE: &str = "a whole number of digits alone, 0 to 1000000";
const PACE_MAX: u64 = 1_000_000;

pub(crate) const PACE_WHOLE: &str = "unset beside whole bodies, which arrive in no fragment";
pub(crate) const SEALED: &str = "unset or whole beside the classes candidate, baseline and noise, whose runs give a sealed row its values, and a sealed row is read from fills of a whole body";
pub(crate) const POOLED: &str =
    "fragments beside KESTRIKE_CELL_COMPARE=edges, whose pool the fragments are laid from";
pub(crate) const PLANNED: &str =
    "fragments beside a workload of a kind whose host plan states the owner's turn";

/// The record's words for where a fill's latency begins and for how its fragments arrive: with every fragment ready at the offer, and at a pace.
pub(crate) const AT_OFFER: &str = "at the offer, every fragment ready";
pub(crate) const AT_LANDING: &str = "when the last fragment landed";
pub(crate) const IN_TURN: &str = "in the turn";
pub(crate) const PACED: &str = "paced, a diagnostic";

pub(crate) fn paced(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<Option<u64>, String> {
    let Some(word) = Reader(var).set(PACE)? else {
        return Ok(None);
    };
    let plain = !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());
    let stated = plain.then(|| word.parse::<u64>().ok()).flatten();
    let stated = stated.filter(|us| *us <= PACE_MAX);
    (stated.map(Some)).ok_or_else(|| Reader::refused(PACE, &word, PACE_RULE))
}

/// The turn and the pace of a run under `word`, `None` under `whole`. `edges` says whether the run draws the edges pool, and `turn` is the host plan's turn for the workload's kind: its fragments and its copy bytes. An unset pace is 0: every fragment is ready at the offer.
///
/// # Errors
///
/// A pace beside `whole`; `fragments` with no edges pool; `fragments` with no planned turn.
pub(crate) fn asked(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    word: Word,
    edges: bool,
    turn: Option<(u32, usize)>,
) -> Result<Option<(Turn, u64)>, String> {
    let pace = paced(var)?;
    let refused = |rule| Reader::refused(Word::VARIABLE, word.word(), rule);
    match (word, pace, turn) {
        (Word::Whole, None, _) => Ok(None),
        (Word::Whole, Some(us), _) => Err(Reader::refused(PACE, &us.to_string(), PACE_WHOLE)),
        (Word::Fragments, ..) if !edges => Err(refused(POOLED)),
        (Word::Fragments, _, None) => Err(refused(PLANNED)),
        (Word::Fragments, pace, Some((fragments, copy_bytes))) => {
            let turn = Turn {
                fragments,
                copy_bytes,
            };
            Ok(Some((turn, pace.unwrap_or(0))))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Turn {
    pub(crate) fragments: u32,
    pub(crate) copy_bytes: usize,
}

#[derive(Debug, Clone, Copy)]
struct Laid {
    len: usize,
    count: usize,
    last: usize,
    behind: ZeroRun,
}

impl Laid {
    fn len_at(&self, at: usize) -> usize {
        match at + 1 == self.count {
            true => self.last,
            false => FRAGMENT,
        }
    }
}

struct Arena {
    bytes: Vec<u8>,
    base: usize,
    stride: usize,
    buffers: usize,
}

impl Arena {
    fn header_at(&self, buffer: usize) -> usize {
        self.base + buffer * self.stride
    }

    fn entry(&self, buffer: usize, entry: usize) -> u32 {
        let at = self.header_at(buffer) + entry * ENTRY;
        let mut bytes = [0u8; ENTRY];
        bytes.copy_from_slice(&self.bytes[at..at + ENTRY]);
        u32::from_le_bytes(bytes)
    }

    /// `read` sees the first `len` bytes of `buffer`'s body. With `block`, those bytes begin with the block for the length of the call, and the buffer holds its own bytes again when `read` returns.
    fn read<T>(
        &mut self,
        buffer: usize,
        len: usize,
        block: Option<&[u8]>,
        read: impl FnOnce(&[u8]) -> T,
    ) -> T {
        let at = self.header_at(buffer) + HEADER_LEN;
        let Some(block) = block else {
            return read(&self.bytes[at..at + len]);
        };
        let body = &mut self.bytes[at..at + len.max(BLOCK)];
        let mut kept = [0u8; BLOCK];
        kept.copy_from_slice(&body[..BLOCK]);
        body[..BLOCK].copy_from_slice(block);
        let out = read(&body[..len]);
        body[..BLOCK].copy_from_slice(&kept);
        out
    }

    /// Buffer `j` takes the run's bytes from `j * FRAGMENT - BLOCK` on, so a slice that starts at run byte `s * FRAGMENT` finds its bytes behind the block at byte `BLOCK` of buffer `s`, and every later fragment at byte 0 of the next buffer. Each header takes the body's checksum, the checksum behind the body's first `BLOCK` bytes, and for each class the checksum of its last fragment's bytes, behind the block where that fragment is its only one.
    fn laid(crc: Crc32c, run: &[u8], classes: &[Laid], stride: usize) -> Option<Self> {
        let buffers = run.len().checked_add(BLOCK)?.div_ceil(FRAGMENT);
        let len = buffers.checked_mul(stride)?.checked_add(PAGE)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).ok()?;
        bytes.resize(len, 0);
        let base = bytes.as_ptr().align_offset(PAGE);
        let mut arena = Self {
            bytes,
            base,
            stride,
            buffers,
        };
        for buffer in 0..buffers {
            let (from, skipped) = match (buffer * FRAGMENT).checked_sub(BLOCK) {
                Some(from) => (from, 0),
                None => (0, BLOCK),
            };
            let to = run.len().min(from + FRAGMENT - skipped);
            let head = arena.header_at(buffer);
            let body = head + HEADER_LEN;
            arena.bytes[body + skipped..][..to - from].copy_from_slice(&run[from..to]);
            let body = &arena.bytes[body..body + FRAGMENT];
            let mut entries = [0u32; HEADER_LEN / ENTRY];
            entries[WHOLE] = crc.checksum(body);
            entries[TAIL] = crc.checksum(&body[BLOCK..]);
            for (entry, class) in entries[FIXED..].iter_mut().zip(classes) {
                let from = if class.count == 1 { BLOCK } else { 0 };
                *entry = crc.checksum(&body[from..class.last]);
            }
            for (at, entry) in entries.iter().enumerate() {
                arena.bytes[head + at * ENTRY..][..ENTRY].copy_from_slice(&entry.to_le_bytes());
            }
        }
        Some(arena)
    }
}

/// An offered fill whose fragments await their checks. `sums` holds the checksum a turn folded for each checked fragment, in fragment order. `seq` orders fills by their offers, and `start_us` is the instant the fill's sample starts at, once `begins` stated it.
struct Inbound {
    id: u64,
    object: (u64, u64, usize),
    slice: Slice,
    block: u32,
    sums: Vec<u32>,
    seq: u64,
    start_us: Option<u64>,
}

/// A checked fill's fragments. The storage holds `copied` whole fragments and `offset` bytes of the next.
pub(crate) struct Fragments {
    object: (u64, u64, usize),
    slice: Slice,
    sums: Vec<u32>,
    copied: usize,
    offset: usize,
}

impl Fragments {
    /// The object's key, version and class.
    pub(crate) fn object(&self) -> (u64, u64, usize) {
        self.object
    }

    pub(crate) fn slice(&self) -> Slice {
        self.slice
    }

    pub(crate) fn handed(&self) -> (usize, usize) {
        (self.copied, self.offset)
    }
}

/// A fill that is through its checks: with its fragments where the last of them passed, and with none where a fragment differed from its laid checksum.
pub(crate) struct Checked {
    pub(crate) id: u64,
    pub(crate) fragments: Option<Fragments>,
}

/// `ahead` counts the fills whose first check ran at a reading below their start. `wait_us` sums, and `wait_max_us` is the longest of, the times from a fill's start to the turn that checked its last fragment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) bodies: u64,
    pub(crate) fragments: u64,
    pub(crate) mismatched: u64,
    pub(crate) ahead: u64,
    pub(crate) wait_us: u64,
    pub(crate) wait_max_us: u64,
}

struct State {
    arena: Arena,
    inbound: Vec<Option<Inbound>>,
    free: Vec<usize>,
    /// Each scheduled fill's next fragment: its landing in nanoseconds, the fill's `seq` and its place in `inbound`.
    due: BinaryHeap<Reverse<(u64, u64, usize)>>,
    seq: u64,
    /// The places of the fills offered since the last turn whose start `begins` has not stated.
    pending: Vec<usize>,
    now_us: u64,
    copy_left: usize,
    counts: Counts,
    phases: Vec<(&'static str, Counts)>,
}

pub(crate) struct Arrival {
    crc: Crc32c,
    turn: Turn,
    pace_us: u64,
    gap_ns: u64,
    classes: Vec<Laid>,
    state: RefCell<State>,
}

/// `pool` with an arrival laid over it where the input check asked for one: `asked` holds the turn and the pace, and `stride` is the buffer length.
///
/// # Errors
///
/// As [`Arrival::laid`].
pub(crate) fn over(
    mut pool: Option<Pool>,
    classes: &[Class],
    stride: usize,
    asked: Option<(Turn, u64)>,
) -> Result<Option<Pool>, String> {
    if let (Some(pool), Some((turn, us))) = (pool.as_mut(), asked) {
        pool.arrival = Some(Arrival::laid(pool, classes, stride, turn, us)?);
    }
    Ok(pool)
}

impl Arrival {
    /// Lays the arena from `pool`'s run in buffers of `stride` bytes. With a pace of 0 every fragment of a fill is ready at its offer; above 0, a fragment follows the one before it by `pace_us` microseconds over the fragment count of the longest class.
    ///
    /// # Errors
    ///
    /// A `stride` below a header and a fragment or outside whole blocks, no class or more classes than a header has entries for, a class below two blocks, a turn of no fragment or of fewer copy bytes than a fragment, a pace of less than a nanosecond a fragment, and an arena the allocator refuses.
    pub(crate) fn laid(
        pool: &Pool,
        classes: &[Class],
        stride: usize,
        turn: Turn,
        pace_us: u64,
    ) -> Result<Self, String> {
        let crc = Crc32c::detect();
        if stride < HEADER_LEN + FRAGMENT || !stride.is_multiple_of(BLOCK) {
            return Err(format!(
                "arrival: a buffer of {stride} bytes holds no header of {HEADER_LEN} and fragment of {FRAGMENT} in blocks of {BLOCK}"
            ));
        }
        let entries = HEADER_LEN / ENTRY - FIXED;
        if classes.is_empty() || classes.len() > entries {
            return Err(format!(
                "arrival: {} classes, and a buffer's header holds 1 to {entries}",
                classes.len()
            ));
        }
        if turn.fragments == 0 || turn.copy_bytes < FRAGMENT {
            return Err(format!(
                "arrival: a turn of {} fragments and {} copy bytes takes no whole fragment",
                turn.fragments, turn.copy_bytes
            ));
        }
        let laid = |class: &Class| {
            let len = class.staged();
            let count = len.div_ceil(FRAGMENT);
            (len >= 2 * BLOCK).then(|| Laid {
                len,
                count,
                last: len - (count - 1) * FRAGMENT,
                behind: crc.zero_run((len.min(FRAGMENT) - BLOCK) as u64),
            })
        };
        let classes: Option<Vec<Laid>> = classes.iter().map(laid).collect();
        let classes =
            classes.ok_or_else(|| format!("arrival: a record below {} bytes", 2 * BLOCK))?;
        let longest = classes.iter().map(|class| class.count).max().unwrap_or(1);
        let gap_ns = pace_us.saturating_mul(1000) / longest as u64;
        if pace_us > 0 && gap_ns == 0 {
            return Err(format!(
                "arrival: {pace_us} us leave no nanosecond between the {longest} fragments of the longest record"
            ));
        }
        let arena = Arena::laid(crc, pool.run(), &classes, stride)
            .ok_or("arrival: no memory for the fragments")?;
        Ok(Self {
            crc,
            turn,
            pace_us,
            gap_ns,
            classes,
            state: RefCell::new(State {
                arena,
                inbound: Vec::new(),
                free: Vec::new(),
                due: BinaryHeap::new(),
                seq: 0,
                pending: Vec::new(),
                now_us: 0,
                copy_left: 0,
                counts: Counts::default(),
                phases: Vec::new(),
            }),
        })
    }

    /// Offers fill `id` of `object`, its key, version and class, with no part in the storage. With no pace its fragments are ready from this call; under a pace they land behind `begins`. Returns `false` for a body the arena holds no buffers for.
    pub(crate) fn offer(&self, pool: &Pool, id: u64, object: (u64, u64, usize)) -> bool {
        let state = &mut *self.state.borrow_mut();
        let (key, version, class) = object;
        let body = self.classes.get(class).and_then(|laid| {
            let slice = pool.slice(key, version, laid.len)?;
            let first = slice.start() / FRAGMENT;
            let held = slice.start().is_multiple_of(FRAGMENT)
                && first.saturating_add(laid.count) <= state.arena.buffers;
            held.then_some((slice, laid.count))
        });
        let Some((slice, count)) = body else {
            return false;
        };
        state.seq += 1;
        let inbound = Some(Inbound {
            id,
            object,
            slice,
            block: self.crc.checksum(slice.piece(pool, 0)),
            sums: Vec::with_capacity(count),
            seq: state.seq,
            start_us: None,
        });
        let slot = match state.free.pop() {
            Some(slot) => {
                state.inbound[slot] = inbound;
                slot
            }
            None => {
                state.inbound.push(inbound);
                state.inbound.len() - 1
            }
        };
        state.pending.push(slot);
        if self.gap_ns == 0 {
            state.due.push(Reverse((0, state.seq, slot)));
        }
        true
    }

    /// Under a pace, schedules the landings of the fill at `slot` behind an offer at `at_us` and returns the microsecond its last fragment lands in.
    fn paced(&self, state: &mut State, slot: usize, at_us: u64) -> Option<u64> {
        let inbound = state.inbound[slot].as_mut()?;
        let count = self.classes[inbound.object.2].count as u64;
        let offered_ns = at_us.saturating_mul(1000);
        let landed_ns = offered_ns.saturating_add(self.gap_ns.saturating_mul(count));
        let start_us = landed_ns.div_ceil(1000);
        inbound.start_us = Some(start_us);
        let first_ns = offered_ns.saturating_add(self.gap_ns);
        state.due.push(Reverse((first_ns, inbound.seq, slot)));
        Some(start_us)
    }

    /// States the instant at which the latest offered fill, `id`, begins, for an offer at the caller's reading `at_us`: `at_us` with no pace, and under a pace the landing of its last fragment, whose first lands one gap behind `at_us`. A call for another fill answers `at_us`.
    pub(crate) fn begins(&self, id: u64, at_us: u64) -> u64 {
        let state = &mut *self.state.borrow_mut();
        let named = |slot: &usize| {
            let inbound = state.inbound[*slot].as_ref();
            inbound.is_some_and(|inbound| inbound.id == id)
        };
        let Some(slot) = state.pending.pop_if(|slot| named(slot)) else {
            return at_us;
        };
        if self.gap_ns > 0 {
            return self.paced(state, slot, at_us).unwrap_or(at_us);
        }
        if let Some(inbound) = state.inbound[slot].as_mut() {
            inbound.start_us = Some(at_us);
        }
        at_us
    }

    /// Takes the reading ahead of a turn: the turn checks the fragments that landed by it. A fill offered since the last turn whose start no `begins` stated is paced from this reading.
    pub(crate) fn turn(&self, at_us: u64) {
        let state = &mut *self.state.borrow_mut();
        state.now_us = at_us;
        for at in 0..state.pending.len() {
            if self.gap_ns > 0 {
                self.paced(state, state.pending[at], at_us);
            }
        }
        state.pending.clear();
    }

    /// The fills offered and not yet through their checks.
    pub(crate) fn unchecked(&self) -> usize {
        let state = self.state.borrow();
        state.inbound.len() - state.free.len()
    }

    /// `revoked` removes all unchecked fills matching `key`, cancels their scheduled landings, and returns their IDs.
    pub(crate) fn revoked(&self, key: u64) -> Vec<u64> {
        let State {
            inbound,
            free,
            due,
            pending,
            ..
        } = &mut *self.state.borrow_mut();
        let mut ids = Vec::new();
        for (slot, held) in inbound.iter_mut().enumerate() {
            if held.as_ref().is_some_and(|fill| fill.object.0 == key) {
                ids.extend(held.take().map(|fill| fill.id));
                free.push(slot);
            }
        }
        due.retain(|Reverse((_, _, slot))| inbound[*slot].is_some());
        pending.retain(|slot| inbound[*slot].is_some());
        ids
    }

    /// The checksum laid for fragment `at` of a body of `class` in `buffer`, with the body's block checksum `block` joined ahead of a first fragment's.
    fn stated(&self, arena: &Arena, buffer: usize, (at, class): (usize, usize), block: u32) -> u32 {
        let laid = &self.classes[class];
        let entry = match at + 1 == laid.count {
            true => FIXED + class,
            false if at == 0 => TAIL,
            false => WHOLE,
        };
        let behind = arena.entry(buffer, entry);
        match at {
            0 => self.crc.combine(block, &laid.behind, behind),
            _ => behind,
        }
    }

    /// A turn's checks: the turn's copy bytes are whole again, and the fragments that landed by the turn's reading are checked in the order of their landings, a fill's ahead of a later offer's at one landing, at most `Turn::fragments` of them. A check folds the fragment's crc32c where it lies and compares it with the laid one. `through` takes each fill whose last fragment passed, with its fragments, and each fill whose fragment differed, with none.
    pub(crate) fn check(&self, pool: &Pool, through: &mut Vec<Checked>) {
        let state = &mut *self.state.borrow_mut();
        state.copy_left = self.turn.copy_bytes;
        let now_ns = state.now_us.saturating_mul(1000);
        for _ in 0..self.turn.fragments {
            let Some(&Reverse((due_ns, seq, slot))) = state.due.peek() else {
                break;
            };
            if due_ns > now_ns {
                break;
            }
            state.due.pop();
            let Some(inbound) = state.inbound[slot].as_mut() else {
                continue;
            };
            let (id, at, class) = (inbound.id, inbound.sums.len(), inbound.object.2);
            let laid = &self.classes[class];
            let buffer = inbound.slice.start() / FRAGMENT + at;
            let block = (at == 0).then(|| inbound.slice.piece(pool, 0));
            let len = laid.len_at(at);
            let folded = (state.arena).read(buffer, len, block, |bytes| self.crc.checksum(bytes));
            let stated = self.stated(&state.arena, buffer, (at, class), inbound.block);
            state.counts.fragments += 1;
            let started = inbound.start_us.unwrap_or(state.now_us);
            state.counts.ahead += u64::from(at == 0 && state.now_us < started);
            if folded == stated {
                inbound.sums.push(folded);
                if at + 1 < laid.count {
                    let next_ns = due_ns.saturating_add(self.gap_ns);
                    state.due.push(Reverse((next_ns, seq, slot)));
                    continue;
                }
            } else {
                state.counts.mismatched += 1;
            }
            let Some(inbound) = state.inbound[slot].take() else {
                continue;
            };
            state.free.push(slot);
            let fragments = (folded == stated).then(|| {
                let wait_us = state.now_us.saturating_sub(started);
                let counts = &mut state.counts;
                counts.bodies += 1;
                counts.wait_us = counts.wait_us.saturating_add(wait_us);
                counts.wait_max_us = counts.wait_max_us.max(wait_us);
                Fragments {
                    object: inbound.object,
                    slice: inbound.slice,
                    sums: inbound.sums,
                    copied: 0,
                    offset: 0,
                }
            });
            through.push(Checked { id, fragments });
        }
    }

    /// Hands `fill` the fragments it still lacks, in order, within the turn's copy bytes: a whole fragment through `receive_verified` with the checksum its check folded, and the rest of a fragment the storage took in part through `receive`. Once every byte is taken, a call retries a staged submit. Returns whether the fill failed; a refusal for a buffer, the pool gate, the bootstrap or the budget ends the call with the fill pending.
    pub(crate) fn copy<'s, 'a, D: Disk>(
        &self,
        pool: &Pool,
        fragments: &mut Fragments,
        fill: &mut WritableFill<'s, 'a, TestPlatform>,
        volume: &mut RigVolume<'s, 'a, D>,
    ) -> bool {
        let state = &mut *self.state.borrow_mut();
        let laid = &self.classes[fragments.object.2];
        let mut io = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        let failed = |taken: &Result<usize, ReceiveError>| {
            use ReceiveError::{Bootstrapping, Budget, PoolExhausted, TableFull};
            !matches!(
                taken,
                Ok(_) | Err(PoolExhausted | TableFull | Bootstrapping | Budget(_))
            )
        };
        if fragments.copied == laid.count {
            return failed(&fill.receive(volume, &[], &mut io));
        }
        while fragments.copied < laid.count {
            let (at, offset) = (fragments.copied, fragments.offset);
            let len = laid.len_at(at);
            let room = state.copy_left.min(len - offset);
            if room == 0 {
                break;
            }
            let buffer = fragments.slice.start() / FRAGMENT + at;
            let block = (at == 0 && offset < BLOCK).then(|| fragments.slice.piece(pool, 0));
            let sum = fragments.sums[at];
            let taken = (state.arena).read(buffer, offset + room, block, |bytes| {
                match offset == 0 && room == len {
                    true => fill.receive_verified(volume, bytes, sum, &mut io),
                    false => fill.receive(volume, &bytes[offset..], &mut io),
                }
            });
            let Ok(taken) = taken else {
                return failed(&taken);
            };
            state.copy_left -= taken;
            fragments.offset += taken;
            if fragments.offset == len {
                (fragments.copied, fragments.offset) = (at + 1, 0);
            }
            if taken < room {
                break;
            }
        }
        false
    }

    /// Ends `phase`: its counts are kept under its name, and every fill still short of its checks is dropped.
    pub(crate) fn closed(&self, phase: &'static str) {
        let state = &mut *self.state.borrow_mut();
        let counts = std::mem::take(&mut state.counts);
        state.phases.push((phase, counts));
        state.inbound.clear();
        state.free.clear();
        state.due.clear();
        state.pending.clear();
    }

    /// The record's `bodies` member under this word, and its `fragments` member: the counts of each closed phase. `begins` is stated from what the run did: with no pace it reads [`AT_OFFER`] only where no fill's first check ran below its start, and null otherwise.
    pub(crate) fn record(&self) -> (Value, Value) {
        let state = self.state.borrow();
        let arena = &state.arena;
        let ahead: u64 = state.phases.iter().map(|(_, counts)| counts.ahead).sum();
        let (begins, arrival) = match (self.gap_ns, ahead) {
            (0, 0) => (Some(AT_OFFER), IN_TURN),
            (0, _) => (None, IN_TURN),
            _ => (Some(AT_LANDING), PACED),
        };
        let settings = json!({
            "word": Word::Fragments.word(),
            "begins": begins,
            "arrival": arrival,
            "pace_us": self.pace_us,
            "gap_ns": self.gap_ns,
            "buffer_bytes": arena.stride,
            "arena_bytes": arena.buffers * arena.stride,
            "turn_fragments": self.turn.fragments,
            "turn_copy_bytes": self.turn.copy_bytes,
        });
        let counted = |&(phase, counts): &(&str, Counts)| {
            let counts = json!({
                "bodies": counts.bodies,
                "checked": counts.fragments,
                "mismatched": counts.mismatched,
                "ahead": counts.ahead,
                "checks_us": counts.wait_us,
                "checks_us_max": counts.wait_max_us,
            });
            (phase.to_owned(), counts)
        };
        let phases = state.phases.iter().map(counted);
        (settings, Value::Object(phases.collect()))
    }

    #[cfg(test)]
    pub(crate) fn counts(&self) -> Counts {
        self.state.borrow().counts
    }

    /// Flips one bit of byte `at` of `buffer`'s body.
    #[cfg(test)]
    pub(crate) fn flip(&self, buffer: usize, at: usize) {
        let arena = &mut self.state.borrow_mut().arena;
        let byte = arena.header_at(buffer) + HEADER_LEN + at;
        arena.bytes[byte] ^= 1;
    }
}
