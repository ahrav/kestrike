//! Under `Word::Fragments`, the word `fragments` of `KESTRIKE_CELL_BODIES`, a fill takes its body in wire fragments.

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

use serde_json::{Value, json};

use super::inputs::Reader;
use super::ops::{BLOCK, Class, Pool, STEP, Slice};
use super::owner::CHUNK_LEN;
use crate::net::FRAGMENT_LEN;
use crate::storage::record::header_bytes;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::RigVolume;
use crate::storage::{
    Buffer, BufferArena, Crc32c, Disk, IO_UNIT, PoolKind, ReceiveError, WorkBudget, WritableFill,
};

pub(crate) const FRAGMENT: usize = FRAGMENT_LEN as usize;
pub(crate) const AT: usize = IO_UNIT;
const ENTRY: usize = size_of::<u32>();
pub(crate) const PLACES: usize = 1024;
pub(crate) const LIES: &str = "the volume's arena, pool packet-receive";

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
pub(crate) const HELD: &str =
    "fragments beside a workload whose classes and run a packet pool of the arena holds";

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

pub(crate) fn packets(classes: &[Class], run: usize) -> Option<u32> {
    let longest = classes.iter().map(Class::staged).max()?;
    let held = run.checked_add(longest.saturating_sub(BLOCK))?;
    let apart = 2 * classes.len() * PLACES.min(run / FRAGMENT);
    u32::try_from(held.div_ceil(FRAGMENT).checked_add(apart)?).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Turn {
    pub(crate) fragments: u32,
    pub(crate) copy_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Parts {
    len: usize,
    front: usize,
    first: usize,
    count: usize,
    tail: usize,
}

impl Parts {
    fn of(len: usize) -> Option<Self> {
        let front = usize::try_from(header_bytes(len as u64, u64::from(CHUNK_LEN))).ok()?;
        let first = FRAGMENT.checked_sub(front)?.min(len);
        let rest = len - first;
        (first > 0).then_some(Self {
            len,
            front,
            first,
            count: 1 + rest.div_ceil(FRAGMENT),
            tail: rest % FRAGMENT,
        })
    }

    pub(crate) fn first(&self) -> usize {
        self.first
    }

    pub(crate) fn tail(&self) -> usize {
        self.tail
    }

    fn last_apart(&self, at: usize) -> bool {
        at > 0 && at + 1 == self.count && self.tail > 0
    }

    fn len_at(&self, at: usize) -> usize {
        match at {
            0 => self.first,
            at if self.last_apart(at) => self.tail,
            _ => FRAGMENT,
        }
    }

    fn place(&self, at: usize) -> u64 {
        match at {
            0 => 0,
            at => (self.first + (at - 1) * FRAGMENT) as u64,
        }
    }
}

pub(crate) struct Buffers<'a> {
    held: Vec<Buffer<'a>>,
}

impl Buffers<'_> {
    fn bytes(&self, buffer: usize, at: usize, len: usize) -> Option<&[u8]> {
        let source = self.held.get(buffer)?.source(at..at.checked_add(len)?)?;
        Some(source.bytes())
    }

    fn stated(&self, buffer: usize) -> Option<u32> {
        let entry = self.bytes(buffer, AT - ENTRY, ENTRY)?;
        Some(u32::from_le_bytes(entry.try_into().ok()?))
    }
}

fn put(buffer: &mut Buffer<'_>, at: usize, bytes: &[u8], crc: Crc32c) {
    let to = buffer.bytes_mut();
    to[at..at + bytes.len()].copy_from_slice(bytes);
    to[AT - ENTRY..AT].copy_from_slice(&crc.checksum(bytes).to_le_bytes());
}
/// An offered fill whose fragments await their checks. `sums` holds the checksum a turn folded for each checked fragment, in fragment order. `seq` orders fills by their offers, and `start_us` is the instant the fill's sample starts at, once `begins` stated it.
struct Inbound {
    id: u64,
    object: (u64, u64, usize),
    slice: Slice,
    sums: Vec<u32>,
    seq: u64,
    start_us: Option<u64>,
}

pub(crate) struct Fragments {
    object: (u64, u64, usize),
    slice: Slice,
    sums: Vec<u32>,
    taken: usize,
    counted: usize,
    offset: usize,
    lists: u64,
    refused: bool,
    unlent: bool,
}

impl Fragments {
    /// The object's key, version and class.
    pub(crate) fn object(&self) -> (u64, u64, usize) {
        self.object
    }

    pub(crate) fn slice(&self) -> Slice {
        self.slice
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
    pub(crate) lists: u64,
    pub(crate) copied: u64,
    pub(crate) unlisted: u64,
}

struct State {
    laid: Option<usize>,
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
    classes: Vec<Parts>,
    chunks: usize,
    places: usize,
    stride: usize,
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
    pub(crate) fn laid(
        pool: &Pool,
        classes: &[Class],
        stride: usize,
        turn: Turn,
        pace_us: u64,
    ) -> Result<Self, String> {
        let crc = Crc32c::detect();
        if FRAGMENT != CHUNK_LEN as usize || FRAGMENT != STEP {
            return Err(format!(
                "arrival: a fragment of {FRAGMENT} bytes beside a chunk of {CHUNK_LEN} and a pool step of {STEP}"
            ));
        }
        if stride < AT + FRAGMENT || !stride.is_multiple_of(IO_UNIT) {
            return Err(format!(
                "arrival: a buffer of {stride} bytes holds no fragment of {FRAGMENT} at byte {AT} in units of {IO_UNIT}"
            ));
        }
        if turn.fragments == 0 || turn.copy_bytes < FRAGMENT {
            return Err(format!(
                "arrival: a turn of {} fragments and {} copy bytes takes no whole fragment",
                turn.fragments, turn.copy_bytes
            ));
        }
        let parts = classes.iter().map(|class| Parts::of(class.staged()));
        let classes: Option<Vec<Parts>> = parts.collect();
        let classes = classes
            .filter(|classes| !classes.is_empty())
            .ok_or("arrival: no class, or a record with no payload byte in its first chunk")?;
        let longest = classes.iter().map(|class| class.count).max().unwrap_or(1);
        let gap_ns = pace_us.saturating_mul(1000) / longest as u64;
        if pace_us > 0 && gap_ns == 0 {
            return Err(format!(
                "arrival: {pace_us} us leave no nanosecond between the {longest} fragments of the longest record"
            ));
        }
        let run = pool.run().len();
        let places = PLACES.min(pool.run_bytes() as usize / FRAGMENT);
        if places == 0 {
            return Err(format!("arrival: a run of {run} bytes holds no fragment"));
        }
        Ok(Self {
            crc,
            turn,
            pace_us,
            gap_ns,
            classes,
            chunks: run.div_ceil(FRAGMENT),
            places,
            stride,
            state: RefCell::new(State {
                laid: None,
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

    pub(crate) fn buffers(&self) -> usize {
        self.chunks + 2 * self.classes.len() * self.places
    }

    pub(crate) fn cut(&self, len: usize) -> Option<(Parts, usize)> {
        let parts = self.classes.iter().find(|parts| parts.len == len)?;
        Some((*parts, self.places))
    }

    fn buffer(&self, class: usize, slice: &Slice, at: usize) -> (usize, usize) {
        let parts = &self.classes[class];
        let apart = self.chunks + class * self.places + slice.place();
        match at {
            0 => (apart, AT + parts.front),
            at if parts.last_apart(at) => (apart + self.classes.len() * self.places, AT),
            at => (slice.start() / FRAGMENT + at - 1, AT),
        }
    }

    pub(crate) fn lay<'a>(
        &self,
        pool: &Pool,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<Buffers<'a>, String> {
        let spec = arena.config().pool(PoolKind::PacketReceive);
        let wanted = self.buffers();
        if (spec.count as usize, spec.buffer_len as usize) != (wanted, self.stride) {
            return Err(format!(
                "arrival: the arena's packet pool holds {} buffers of {} bytes, and the fragments lie in {wanted} of {}",
                spec.count, spec.buffer_len, self.stride
            ));
        }
        let mut held = Vec::new();
        if held.try_reserve_exact(wanted).is_err() {
            return Err("arrival: no memory for the buffers' handles".to_owned());
        }
        while let Ok(buffer) = arena.acquire(PoolKind::PacketReceive) {
            held.push(buffer);
        }
        if held.len() != wanted {
            return Err(format!(
                "arrival: {} of the {wanted} fragment buffers are free",
                held.len()
            ));
        }
        held.sort_unstable_by_key(Buffer::offset);
        let run = pool.run();
        let whole = |at: usize| &run[at * FRAGMENT..run.len().min((at + 1) * FRAGMENT)];
        let base = held[0].bytes().as_ptr() as usize;
        let state = &mut *self.state.borrow_mut();
        let lies = state.laid == Some(base) && held[0].bytes()[AT..].starts_with(whole(0));
        if !lies {
            for (at, buffer) in held.iter_mut().enumerate().take(self.chunks) {
                put(buffer, AT, whole(at), self.crc);
            }
            let lasts = self.classes.len() * self.places;
            for (class, parts) in self.classes.iter().enumerate() {
                for place in 0..self.places {
                    let first = self.chunks + class * self.places + place;
                    let from = &whole(place)[..parts.first];
                    put(&mut held[first], AT + parts.front, from, self.crc);
                    let from = &whole(place)[FRAGMENT - parts.tail..];
                    put(&mut held[first + lasts], AT, from, self.crc);
                }
            }
            state.laid = Some(base);
        }
        Ok(Buffers { held })
    }
    /// Offers fill `id` of `object`, its key, version and class, with no part in the storage. With no pace its fragments are ready from this call; under a pace they land behind `begins`. Returns `false` for a body the arena holds no buffers for.
    pub(crate) fn offer(&self, pool: &Pool, id: u64, object: (u64, u64, usize)) -> bool {
        let state = &mut *self.state.borrow_mut();
        let (key, version, class) = object;
        let body = self.classes.get(class).and_then(|parts| {
            let slice = pool.slice(key, version, parts.len)?;
            let last = slice.start() / FRAGMENT + parts.count.saturating_sub(2);
            let held = slice.start().is_multiple_of(FRAGMENT) && last < self.chunks;
            held.then_some((slice, parts.count))
        });
        let Some((slice, count)) = body else {
            return false;
        };
        state.seq += 1;
        let inbound = Some(Inbound {
            id,
            object,
            slice,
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

    /// A turn's checks: the turn's copy bytes are whole again, and the fragments that landed by the turn's reading are checked in the order of their landings, a fill's ahead of a later offer's at one landing, at most `Turn::fragments` of them. A check folds the fragment's crc32c where it lies and compares it with the laid one. `through` takes each fill whose last fragment passed, with its fragments, and each fill whose fragment differed, with none.
    pub(crate) fn check(&self, buffers: &Buffers<'_>, through: &mut Vec<Checked>) {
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
            let parts = &self.classes[class];
            let (buffer, offset) = self.buffer(class, &inbound.slice, at);
            let bytes = buffers.bytes(buffer, offset, parts.len_at(at));
            let folded = bytes.map(|bytes| self.crc.checksum(bytes));
            let stated = buffers.stated(buffer);
            state.counts.fragments += 1;
            let started = inbound.start_us.unwrap_or(state.now_us);
            state.counts.ahead += u64::from(at == 0 && state.now_us < started);
            let same = folded.is_some() && folded == stated;
            if let Some(folded) = folded.filter(|_| same) {
                inbound.sums.push(folded);
                if at + 1 < parts.count {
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
            let fragments = same.then(|| {
                let wait_us = state.now_us.saturating_sub(started);
                let counts = &mut state.counts;
                counts.bodies += 1;
                counts.wait_us = counts.wait_us.saturating_add(wait_us);
                counts.wait_max_us = counts.wait_max_us.max(wait_us);
                Fragments {
                    object: inbound.object,
                    slice: inbound.slice,
                    sums: inbound.sums,
                    taken: 0,
                    counted: 0,
                    offset: 0,
                    lists: 0,
                    refused: false,
                    unlent: false,
                }
            });
            through.push(Checked { id, fragments });
        }
    }

    pub(crate) fn lend<'s, 'a, D: Disk>(
        &self,
        buffers: &Buffers<'a>,
        fragments: &mut Fragments,
        fill: &mut WritableFill<'s, 'a, TestPlatform>,
        volume: &mut RigVolume<'s, 'a, D>,
    ) -> bool {
        let parts = self.classes[fragments.object.2];
        let mut io = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        let before = (
            volume.counters().write_lists,
            volume.counters().write_lists_copied,
        );
        let failed = match fill.lends(volume) {
            Some(first) if first == parts.first => {
                self.lent(buffers, &parts, fragments, fill, volume, &mut io)
            }
            Some(_) => true,
            None => {
                fragments.unlent = true;
                self.copied(buffers, &parts, fragments, fill, volume, &mut io)
            }
        };
        let counters = volume.counters();
        fragments.lists += counters.write_lists - before.0;
        fragments.refused |= counters.write_lists_copied > before.1;
        failed
    }

    fn stands(refusal: &ReceiveError) -> bool {
        use ReceiveError::{Bootstrapping, Budget, Owed, PoolExhausted, TableFull};
        matches!(
            refusal,
            PoolExhausted | TableFull | Bootstrapping | Budget(_) | Owed
        )
    }

    fn lent<'s, 'a, D: Disk>(
        &self,
        buffers: &Buffers<'a>,
        parts: &Parts,
        fragments: &mut Fragments,
        fill: &mut WritableFill<'s, 'a, TestPlatform>,
        volume: &mut RigVolume<'s, 'a, D>,
        io: &mut WorkBudget,
    ) -> bool {
        if fragments.taken < parts.count {
            let (class, slice, sums) = (fragments.object.2, fragments.slice, &fragments.sums);
            let mut at = fragments.taken;
            let mut pieces = std::iter::from_fn(|| {
                if at >= parts.count {
                    return None;
                }
                let (buffer, offset) = self.buffer(class, &slice, at);
                let range = offset..offset + parts.len_at(at);
                let source = buffers.held.get(buffer)?.source(range)?;
                let hold = match at {
                    // SAFETY: Every borrow of this buffer's bytes must end before the edged hold begins or start after it ends.
                    0 => unsafe { source.hold_edged(parts.front as u32) },
                    // SAFETY: Every borrow of this buffer's bytes must end before the edged hold begins or start after it ends.
                    at if parts.last_apart(at) => unsafe { source.hold_edged(0) },
                    _ => source.hold(),
                };
                let piece = (hold.ok()?, sums[at]);
                at += 1;
                Some(piece)
            });
            let (taken, refusal) = match fill.lend_offer(volume, &mut pieces, io) {
                Ok(taken) => (taken, None),
                Err((taken, _, refusal)) => (taken, Some(refusal)),
            };
            fragments.taken += taken;
            if refusal.is_some_and(|refusal| !Self::stands(&refusal)) {
                return true;
            }
        }
        while fragments.counted < fragments.taken {
            let at = fragments.counted;
            if !fill.verified(parts.place(at), fragments.sums[at]) {
                return true;
            }
            fragments.counted += 1;
        }
        if fragments.counted < parts.count {
            return false;
        }
        let retried = fill.receive(volume, &[], io);
        retried.is_err_and(|refusal| !Self::stands(&refusal))
    }

    fn copied<'s, 'a, D: Disk>(
        &self,
        buffers: &Buffers<'a>,
        parts: &Parts,
        fragments: &mut Fragments,
        fill: &mut WritableFill<'s, 'a, TestPlatform>,
        volume: &mut RigVolume<'s, 'a, D>,
        io: &mut WorkBudget,
    ) -> bool {
        let state = &mut *self.state.borrow_mut();
        let failed = |taken: &Result<usize, ReceiveError>| {
            taken.as_ref().is_err_and(|refusal| !Self::stands(refusal))
        };
        if fragments.taken == parts.count {
            return failed(&fill.receive(volume, &[], io));
        }
        while fragments.taken < parts.count {
            let (at, done) = (fragments.taken, fragments.offset);
            let len = parts.len_at(at);
            let room = state.copy_left.min(len - done);
            if room == 0 {
                break;
            }
            let (buffer, offset) = self.buffer(fragments.object.2, &fragments.slice, at);
            let Some(bytes) = buffers.bytes(buffer, offset + done, room) else {
                return true;
            };
            let taken = match done == 0 && room == len {
                true => fill.receive_verified(volume, bytes, fragments.sums[at], io),
                false => fill.receive(volume, bytes, io),
            };
            let Ok(taken) = taken else {
                return failed(&taken);
            };
            state.copy_left -= taken;
            fragments.offset += taken;
            if fragments.offset == len {
                (fragments.taken, fragments.offset) = (at + 1, 0);
            }
            if taken < room {
                break;
            }
        }
        false
    }

    pub(crate) fn ended(&self, fragments: &Fragments) {
        let counts = &mut self.state.borrow_mut().counts;
        counts.lists += fragments.lists;
        let copied = fragments.refused || fragments.unlent;
        counts.copied += u64::from(copied);
        counts.unlisted += u64::from(!copied && fragments.lists == 0);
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
            "buffer_bytes": self.stride,
            "arena_bytes": self.buffers() * self.stride,
            "lies": LIES,
            "fragment_at": AT,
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
                "lists": counts.lists,
                "copied": counts.copied,
                "unlisted": counts.unlisted,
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

    #[cfg(test)]
    pub(crate) fn place(&self, class: usize, slice: &Slice, at: usize) -> (usize, usize) {
        self.buffer(class, slice, at)
    }

    #[cfg(test)]
    pub(crate) fn fragments(
        &self,
        buffers: &Buffers<'_>,
        class: usize,
        slice: &Slice,
    ) -> Vec<Vec<u8>> {
        let parts = &self.classes[class];
        let read = |at| {
            let (buffer, offset) = self.buffer(class, slice, at);
            buffers.read(buffer, offset, parts.len_at(at))
        };
        (0..parts.count).map(read).collect()
    }
}

#[cfg(test)]
impl Buffers<'_> {
    pub(crate) fn flip(&mut self, buffer: usize, at: usize) {
        self.held[buffer].bytes_mut()[at] ^= 1;
    }

    pub(crate) fn read(&self, buffer: usize, at: usize, len: usize) -> Vec<u8> {
        self.bytes(buffer, at, len).unwrap_or_default().to_vec()
    }

    pub(crate) fn device_held(&self, buffer: usize) -> bool {
        self.held[buffer].device_held()
    }
}
