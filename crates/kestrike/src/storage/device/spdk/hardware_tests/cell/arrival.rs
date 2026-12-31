//! Under `Word::Fragments`, the word `fragments` of `KESTRIKE_CELL_BODIES`, a fill takes its body in wire fragments.

use super::inputs::Reader;
use super::ops::{BLOCK, Class};
use crate::net::FRAGMENT_LEN;
use crate::storage::IO_UNIT;

pub(crate) const FRAGMENT: usize = FRAGMENT_LEN as usize;
pub(crate) const AT: usize = IO_UNIT;
pub(crate) const PLACES: usize = 1024;
pub(crate) const LIES: &str = "the volume's arena, pool packet-receive";
pub(crate) const TAGGED: &str = "tag and crc32c";
pub(crate) const EDGED: [bool; 2] = [true, true];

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
    (turn, checks): (Batch, Checks),
) -> Result<Option<(Turn, u64)>, String> {
    let pace = paced(var)?;
    let refused = |rule| Reader::refused(Word::VARIABLE, word.word(), rule);
    match (word, pace, turn) {
        (Word::Whole, None, _) => Ok(None),
        (Word::Whole, Some(us), _) => Err(Reader::refused(PACE, &us.to_string(), PACE_WHOLE)),
        (Word::Fragments, ..) if !edges => Err(refused(POOLED)),
        (Word::Fragments, _, None) => Err(refused(PLANNED)),
        (Word::Fragments, pace, Some((fragments, copy_bytes))) => {
            let (jobs, threaded) = checks.unwrap_or((fragments, false));
            let turn = Turn {
                fragments,
                copy_bytes,
                jobs,
                threaded,
                edged: EDGED,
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

pub(crate) type Batch = Option<(u32, usize)>;
pub(crate) type Checks = Option<(u32, bool)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Turn {
    pub(crate) fragments: u32,
    pub(crate) copy_bytes: usize,
    pub(crate) jobs: u32,
    pub(crate) threaded: bool,
    pub(crate) edged: [bool; 2],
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
    pub(crate) fn first(&self) -> usize {
        self.first
    }

    pub(crate) fn tail(&self) -> usize {
        self.tail
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lent {
    Pending,
    Failed,
    Wrong,
}

super::binding::head_form! {
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::ptr::NonNull;

use serde_json::{Value, json};

use super::ops::{Pool, STEP, Slice};
use super::owner::CHUNK_LEN;
use crate::net::body_check::{Checkers, Held, Job};
use crate::net::{
    Direction, HEADER_LEN, HEADER_TAG_LEN, Header, KeyEntry, KeyRing, Kind, PeerId, encode, seal,
};
use crate::storage::record::header_bytes;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::RigVolume;
use crate::storage::{
    Buffer, BufferArena, CpuSet, Crc32c, Disk, EngineBudget, Part, PoolKind, ReceiveError,
    WorkBudget, WritableFill,
};

const ENTRY: usize = size_of::<u32>();
const BODY_AT: usize = HEADER_LEN + HEADER_TAG_LEN;
const RUN: usize = 32;
const PEER: PeerId = PeerId(0);
const PRINCIPAL: u32 = 1;
const EPOCH: u32 = 1;
const ENDPOINT: u32 = 1;
const KEY: [u8; 32] = [0x6b; 32];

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    slot: u32,
    at: u32,
    seq: u64,
}

struct Lies {
    packet: NonNull<u8>,
    lead: usize,
    len: usize,
}

// SAFETY: Each `Lies` range must lie within a buffer in `Buffers::held`. `Buffers` must drop `checks` before dropping any backing handle.
unsafe impl Held for Lies {
    fn bytes(&self) -> &[u8] {
        // SAFETY: The range must lie within a buffer whose handle outlives the `Lies` instance.
        unsafe { std::slice::from_raw_parts(self.packet.as_ptr().add(self.lead), self.len) }
    }

    fn ahead(&self, lead: u32) -> Option<NonNull<u8>> {
        let back = self.lead.checked_sub(lead as usize)?;
        // SAFETY: `packet` starts `self.lead` bytes before the range in the same buffer, and `back` is at most `self.lead`.
        Some(unsafe { self.packet.add(back) })
    }
}

/// Whether a case withholds the buffers' verdicts. Outside a test build the member holds no value: a member behind `#[cfg(test)]` among a macro's tokens is an element whose end the receipt verifier's census cannot read, so the member stands in both builds and its type differs. [`Steps`] and [`Turned`] follow the same rule.
#[cfg(test)]
pub(crate) type Withheld = bool;
#[cfg(not(test))]
pub(crate) type Withheld = ();

/// The steps a case records, once it asked for them.
#[cfg(test)]
type Steps = Option<Vec<Step>>;
#[cfg(not(test))]
type Steps = ();

/// The bytes a case flips, each by its buffer and its offset.
#[cfg(test)]
type Turned = Vec<(usize, usize)>;
#[cfg(not(test))]
type Turned = ();

pub(crate) struct Buffers<'a> {
    checks: Checkers<Lies, Place>,
    cpu: Option<usize>,
    held: Vec<Buffer<'a>>,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "a case sets the member and a test build reads it; outside one it holds no value"
        )
    )]
    pub(crate) withheld: Withheld,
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

    fn lies(
        &self,
        buffer: usize,
        at: usize,
        len: usize,
        place: Place,
    ) -> Option<(Lies, Job<Place>)> {
        let from = AT - BODY_AT;
        let lead = at.checked_sub(from)?;
        let packet = self.bytes(buffer, from, lead.checked_add(len)?)?;
        let lies = Lies {
            packet: NonNull::from(packet).cast(),
            lead,
            len,
        };
        let lead = u32::try_from(lead).ok()?;
        let job = Job::new(place, PEER, EPOCH, ENDPOINT, lead, &lies)?;
        Some((lies, job))
    }

    fn push(&mut self, (buffer, at, len): (usize, usize, usize), place: Place) -> Pushed {
        let Some((lies, job)) = self.lies(buffer, at, len, place) else {
            return Pushed::Unread;
        };
        match self.checks.push(lies, job) {
            Ok(()) => Pushed::Out,
            Err(refused) => match self.checks.check_here(&refused) {
                Some(verdict) => Pushed::Here(verdict.passed.then_some(verdict.checksum)),
                None => Pushed::Unread,
            },
        }
    }
}

enum Pushed {
    Out,
    Here(Option<u32>),
    Unread,
}

fn ring() -> Result<KeyRing, String> {
    let entry = KeyEntry {
        principal: PRINCIPAL,
        key: &KEY,
    };
    let ring = KeyRing::load(
        &[PRINCIPAL],
        &[entry],
        EPOCH,
        &mut EngineBudget::new(1 << 20),
    );
    ring.map_err(|error| format!("arrival: the checker's key: {error:?}"))
}

fn sealed(ring: &KeyRing, crc: Crc32c, body: &[u8]) -> Option<[u8; HEADER_LEN]> {
    let header = Header {
        kind: Kind::PutData,
        flags: 0,
        put_ahead: 0,
        cut_ahead: 0,
        principal: PRINCIPAL,
        key_epoch: EPOCH,
        owner_nonce: [0x6f; 16],
        client_nonce: [0x63; 16],
        request: 1,
        sequence: 1,
        allocation: 1,
        total: body.len() as u64,
        metadata_len: 0,
        body_len: u32::try_from(body.len()).ok()?,
        index: 0,
        count: 1,
        offset: 0,
        datagram_len: u32::try_from(body.len()).ok()?,
        grant: 0,
        status: 0,
        remaining_ms: 0,
        key: [0; 32],
        epoch: 1,
        tag: [0; 16],
    };
    let mut encoded = [0u8; HEADER_LEN];
    encode(crc, &header, [body, &[]], &mut encoded).ok()?;
    let unsealed = encoded;
    let mut digest = [0; 16];
    let travels = (ENDPOINT, Direction::ClientToOwner);
    let input = ring.mac_input(PEER, &unsealed, [body, &[]], travels, &mut digest)?;
    seal(&mut encoded, ring.tag(PEER, &input)?);
    Some(encoded)
}

fn put(buffer: &mut Buffer<'_>, at: usize, bytes: &[u8], (crc, ring): (Crc32c, &KeyRing)) -> bool {
    let Some(frame) = sealed(ring, crc, bytes) else {
        return false;
    };
    let to = buffer.bytes_mut();
    to[AT - BODY_AT..AT].fill(0);
    to[AT - BODY_AT..][..HEADER_LEN].copy_from_slice(&frame);
    to[at..at + bytes.len()].copy_from_slice(bytes);
    let end = at + bytes.len();
    to[end..end.next_multiple_of(IO_UNIT)].fill(0);
    to[AT - ENTRY..AT].copy_from_slice(&crc.checksum(bytes).to_le_bytes());
    true
}

struct Inbound {
    id: u64,
    object: (u64, u64, usize),
    slice: Slice,
    seq: u64,
    start_us: Option<u64>,
    passed: Vec<bool>,
    judged: usize,
    wrong: bool,
    taken: usize,
    counted: usize,
    offset: usize,
    lists: u64,
    refused: bool,
    unlent: bool,
    edges: [Option<bool>; 2],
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
    pub(crate) by_checker: u64,
    pub(crate) by_owner: u64,
    pub(crate) waited: u64,
    pub(crate) edges: [[u64; 2]; 2],
    pub(crate) turns: u64,
    pub(crate) out_turns: u64,
}

struct State {
    laid: Option<usize>,
    checker: Option<usize>,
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
    /// `handing` retains each landing's buffer index, offset, length, and `Place` until [`Arrival::hand_over`] processes the batch.
    handing: Vec<((usize, usize, usize), Place)>,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "a case asks for the steps and a test build records them; outside one the member holds no value"
        )
    )]
    steps: Steps,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "a case names the bytes and a test build flips them; outside one the member holds no value"
        )
    )]
    turned: Turned,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Lent(usize),
    Handed(usize),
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
                checker: None,
                inbound: Vec::new(),
                free: Vec::new(),
                due: BinaryHeap::new(),
                seq: 0,
                pending: Vec::new(),
                now_us: 0,
                copy_left: 0,
                counts: Counts::default(),
                phases: Vec::new(),
                handing: Vec::with_capacity(turn.fragments as usize),
                steps: Steps::default(),
                turned: Turned::default(),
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
        recovery: Option<CpuSet>,
    ) -> Result<Buffers<'a>, String> {
        let spare = recovery.filter(|_| self.turn.threaded);
        let cpu = spare.and_then(|cpus| cpus.cpus().skip(1).last());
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
        let ring = ring()?;
        if !lies {
            let keyed = (self.crc, &ring);
            let mut sealed = true;
            for (at, buffer) in held.iter_mut().enumerate().take(self.chunks) {
                sealed &= put(buffer, AT, whole(at), keyed);
            }
            let lasts = self.classes.len() * self.places;
            for (class, parts) in self.classes.iter().enumerate() {
                for place in 0..self.places {
                    let first = self.chunks + class * self.places + place;
                    let from = &whole(place)[..parts.first];
                    sealed &= put(&mut held[first], AT + parts.front, from, keyed);
                    let from = &whole(place)[FRAGMENT - parts.tail..];
                    sealed &= from.is_empty() || put(&mut held[first + lasts], AT, from, keyed);
                }
            }
            if !sealed {
                return Err("arrival: a fragment's frame takes no tag".to_owned());
            }
            #[cfg(test)]
            for &(buffer, at) in &state.turned {
                held[buffer].bytes_mut()[at] ^= 1;
            }
            state.laid = Some(base);
        }
        state.checker = cpu;
        let cpus = cpu.as_slice();
        let checks = Checkers::start(self.turn.jobs.max(1), cpus, &ring);
        let checks = checks.map_err(|error| format!("arrival: the body checker: {error}"))?;
        Ok(Buffers {
            checks,
            cpu,
            held,
            withheld: Withheld::default(),
        })
    }
    /// Offers fill `id` of `object`, its key, version and class, with no part in the storage. With no pace its fragments are ready from this call; under a pace they land behind `begins`. Returns `false` for a body the arena holds no buffers for.
    pub(crate) fn offer(&self, pool: &Pool, id: u64, object: (u64, u64, usize)) -> Option<usize> {
        let state = &mut *self.state.borrow_mut();
        let (key, version, class) = object;
        let body = self.classes.get(class).and_then(|parts| {
            let slice = pool.slice(key, version, parts.len)?;
            let last = slice.start() / FRAGMENT + parts.count.saturating_sub(2);
            let held = slice.start().is_multiple_of(FRAGMENT) && last < self.chunks;
            held.then_some((slice, parts.count))
        });
        let (slice, count) = body?;
        state.seq += 1;
        let inbound = Some(Inbound {
            id,
            object,
            slice,
            seq: state.seq,
            start_us: None,
            passed: Vec::with_capacity(count),
            judged: 0,
            wrong: false,
            taken: 0,
            counted: 0,
            offset: 0,
            lists: 0,
            refused: false,
            unlent: false,
            edges: [None; 2],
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
        Some(slot)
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
        state.copy_left = self.turn.copy_bytes;
        for at in 0..state.pending.len() {
            if self.gap_ns > 0 {
                self.paced(state, state.pending[at], at_us);
            }
        }
        state.pending.clear();
    }

    /// `receive` queues landings in `handing` for [`Arrival::hand_over`].
    pub(crate) fn receive(&self) {
        let state = &mut *self.state.borrow_mut();
        let now_ns = state.now_us.saturating_mul(1000);
        for _ in 0..self.turn.fragments {
            let Some(&Reverse((due_ns, seq, slot))) = state.due.peek() else {
                break;
            };
            if due_ns > now_ns {
                break;
            }
            state.due.pop();
            let named = state.inbound[slot].as_mut();
            let Some(inbound) = named.filter(|inbound| inbound.seq == seq) else {
                continue;
            };
            let (at, class) = (inbound.passed.len(), inbound.object.2);
            let parts = &self.classes[class];
            let (buffer, offset) = self.buffer(class, &inbound.slice, at);
            let place = Place {
                slot: slot as u32,
                at: at as u32,
                seq,
            };
            inbound.passed.push(false);
            let started = inbound.start_us.unwrap_or(state.now_us);
            state.counts.ahead += u64::from(at == 0 && state.now_us < started);
            if at + 1 < parts.count {
                let next_ns = due_ns.saturating_add(self.gap_ns);
                state.due.push(Reverse((next_ns, seq, slot)));
            }
            state
                .handing
                .push(((buffer, offset, parts.len_at(at)), place));
        }
    }

    /// `hand_over` passes landings whose `Place` still matches a live fill to `buffers.push` in landing order, then publishes the check ring once per call.
    pub(crate) fn hand_over(&self, buffers: &mut Buffers<'_>) {
        let state = &mut *self.state.borrow_mut();
        let mut handing = std::mem::take(&mut state.handing);
        #[cfg(test)]
        if let (Some(steps), false) = (state.steps.as_mut(), handing.is_empty()) {
            steps.push(Step::Handed(handing.len()));
        }
        for (lies, place) in handing.drain(..) {
            let named = state.inbound.get(place.slot as usize);
            let live = named.and_then(Option::as_ref);
            if live.is_none_or(|inbound| inbound.seq != place.seq) {
                continue;
            }
            match buffers.push(lies, place) {
                Pushed::Out => {}
                Pushed::Here(checksum) => {
                    state.counts.by_owner += 1;
                    self.judge(state, buffers, place, checksum);
                }
                Pushed::Unread => self.judge(state, buffers, place, None),
            }
        }
        state.handing = handing;
        buffers.checks.publish();
    }

    pub(crate) fn verdicts(&self, buffers: &mut Buffers<'_>) {
        #[cfg(test)]
        if buffers.withheld {
            return;
        }
        let state = &mut *self.state.borrow_mut();
        state.counts.turns += 1;
        state.counts.out_turns += u64::from(buffers.cpu.is_some() && buffers.checks.out() > 0);
        while let Some(verdict) = buffers.checks.take() {
            match buffers.cpu {
                Some(_) => state.counts.by_checker += 1,
                None => state.counts.by_owner += 1,
            }
            let checksum = verdict.passed.then_some(verdict.checksum);
            self.judge(state, buffers, verdict.place, checksum);
        }
    }

    fn judge(&self, state: &mut State, buffers: &Buffers<'_>, place: Place, checksum: Option<u32>) {
        let (slot, at) = (place.slot as usize, place.at as usize);
        let named = state.inbound.get_mut(slot).and_then(Option::as_mut);
        let Some(inbound) = named.filter(|inbound| inbound.seq == place.seq) else {
            return;
        };
        let class = inbound.object.2;
        let (buffer, _) = self.buffer(class, &inbound.slice, at);
        let same = checksum.is_some() && checksum == buffers.stated(buffer);
        state.counts.fragments += 1;
        inbound.judged += 1;
        match same {
            true => inbound.passed[at] = true,
            false => {
                inbound.wrong = true;
                state.counts.mismatched += 1;
            }
        }
        if inbound.judged == self.classes[class].count && !inbound.wrong {
            let started = inbound.start_us.unwrap_or(state.now_us);
            let wait_us = state.now_us.saturating_sub(started);
            let counts = &mut state.counts;
            counts.bodies += 1;
            counts.wait_us = counts.wait_us.saturating_add(wait_us);
            counts.wait_max_us = counts.wait_max_us.max(wait_us);
        }
    }

    pub(crate) fn lend<'s, 'a, D: Disk>(
        &self,
        slot: usize,
        buffers: &Buffers<'a>,
        fill: &mut WritableFill<'s, 'a, TestPlatform>,
        volume: &mut RigVolume<'s, 'a, D>,
    ) -> Lent {
        let state = &mut *self.state.borrow_mut();
        let copy_left = &mut state.copy_left;
        let Some(inbound) = state.inbound.get_mut(slot).and_then(Option::as_mut) else {
            return Lent::Failed;
        };
        if inbound.wrong {
            fill.refuted();
            return Lent::Wrong;
        }
        let parts = self.classes[inbound.object.2];
        let mut io = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        #[cfg(test)]
        let taken = inbound.taken;
        let before = (
            volume.counters().write_lists,
            volume.counters().write_lists_copied,
        );
        let failed = match fill.lends(volume) {
            Some(first) if first == parts.first => {
                let budgets = (copy_left, &mut io);
                let lent = self.lent(budgets, buffers, &parts, inbound, fill, volume);
                let edges = &mut state.counts.edges;
                for (edge, lent) in edges.iter_mut().zip(std::mem::take(&mut inbound.edges)) {
                    match lent {
                        Some(true) => edge[0] += 1,
                        Some(false) => edge[1] += 1,
                        None => {}
                    }
                }
                lent
            }
            Some(_) => true,
            None => {
                inbound.unlent = true;
                self.copied((copy_left, &mut io), buffers, &parts, inbound, fill, volume)
            }
        };
        let counters = volume.counters();
        inbound.lists += counters.write_lists - before.0;
        inbound.refused |= counters.write_lists_copied > before.1;
        #[cfg(test)]
        if let (Some(steps), true) = (state.steps.as_mut(), inbound.taken > taken) {
            steps.push(Step::Lent(inbound.taken - taken));
        }
        match failed {
            true => Lent::Failed,
            false => Lent::Pending,
        }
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
        (copy_left, io): (&mut usize, &mut WorkBudget),
        buffers: &Buffers<'a>,
        parts: &Parts,
        inbound: &mut Inbound,
        fill: &mut WritableFill<'s, 'a, TestPlatform>,
        volume: &mut RigVolume<'s, 'a, D>,
    ) -> bool {
        let (class, slice) = (inbound.object.2, inbound.slice);
        let ends = [0, parts.count - 1].map(|at| self.buffer(class, &slice, at).0);
        let held = |at: usize| buffers.held.get(ends[at]).is_some_and(Buffer::device_held);
        while inbound.taken < inbound.passed.len() {
            let from = inbound.taken;
            let to = match from {
                0 => 1,
                from => inbound.passed.len().min(from + RUN),
            };
            if from == 0 && *copy_left < parts.first {
                break;
            }
            let before = [held(0), held(1)];
            let mut at = from;
            let mut pieces = std::iter::from_fn(|| {
                if at >= to {
                    return None;
                }
                let (buffer, offset) = self.buffer(class, &slice, at);
                let range = offset..offset + parts.len_at(at);
                let source = buffers.held.get(buffer)?.source(range)?;
                let edged = match at {
                    0 => self.turn.edged[0].then_some(parts.front as u32),
                    at if parts.last_apart(at) => self.turn.edged[1].then_some(0),
                    _ => None,
                };
                let hold = match edged {
                    // SAFETY: Every borrow of this buffer's bytes must end before the edged hold begins or start after it ends.
                    Some(front) => unsafe { source.hold_edged(front) },
                    None => source.hold(),
                };
                let piece = (hold.ok()?, buffers.stated(buffer)?);
                at += 1;
                Some(piece)
            });
            let (taken, refusal) = match fill.lend_offer(volume, &mut pieces, io) {
                Ok(taken) => (taken, None),
                Err((taken, _, refusal)) => (taken, Some(refusal)),
            };
            inbound.taken += taken;
            if from == 0 && taken == 1 {
                inbound.edges[0] = Some(!before[0] && held(0));
                *copy_left -= parts.first;
            }
            if from > 0 && taken > 0 && inbound.taken == parts.count {
                inbound.edges[1] = Some(!before[1] && held(1));
            }
            match refusal {
                Some(refusal) if !Self::stands(&refusal) => return true,
                Some(_) => break,
                None if taken < to - from => break,
                None => {}
            }
        }
        while inbound.counted < inbound.taken && inbound.passed[inbound.counted] {
            let (buffer, _) = self.buffer(class, &slice, inbound.counted);
            let stated = buffers.stated(buffer);
            let counted =
                stated.is_some_and(|sum| fill.verified(parts.place(inbound.counted), sum));
            if !counted {
                return true;
            }
            inbound.counted += 1;
        }
        if inbound.counted < parts.count {
            return false;
        }
        let staged = fill.progress(volume);
        if staged.failed || staged.submitted_units == staged.len_units {
            return false;
        }
        let retried = fill.receive(volume, &[], io);
        retried.is_err_and(|refusal| !Self::stands(&refusal))
    }

    fn copied<'s, 'a, D: Disk>(
        &self,
        (copy_left, io): (&mut usize, &mut WorkBudget),
        buffers: &Buffers<'a>,
        parts: &Parts,
        inbound: &mut Inbound,
        fill: &mut WritableFill<'s, 'a, TestPlatform>,
        volume: &mut RigVolume<'s, 'a, D>,
    ) -> bool {
        let failed = |taken: &Result<usize, ReceiveError>| {
            taken.as_ref().is_err_and(|refusal| !Self::stands(refusal))
        };
        if inbound.taken == parts.count {
            return failed(&fill.receive(volume, &[], io));
        }
        while inbound.taken < inbound.passed.len() && inbound.passed[inbound.taken] {
            let (at, done) = (inbound.taken, inbound.offset);
            let len = parts.len_at(at);
            let room = (*copy_left).min(len - done);
            if room == 0 {
                break;
            }
            let (buffer, offset) = self.buffer(inbound.object.2, &inbound.slice, at);
            let read = (
                buffers.bytes(buffer, offset + done, room),
                buffers.stated(buffer),
            );
            let (Some(bytes), Some(stated)) = read else {
                return true;
            };
            let part = Part {
                checksum: stated,
                taken: done,
                behind: len - done - room,
            };
            let taken = fill.receive_verified(volume, bytes, part, io);
            let Ok(taken) = taken else {
                return failed(&taken);
            };
            *copy_left -= taken;
            inbound.offset += taken;
            if inbound.offset == len {
                (inbound.taken, inbound.offset) = (at + 1, 0);
            }
            if taken < room {
                break;
            }
        }
        false
    }

    pub(crate) fn dropped(&self, slot: usize) {
        let state = &mut *self.state.borrow_mut();
        if state.inbound.get_mut(slot).and_then(Option::take).is_some() {
            state.free.push(slot);
        }
    }

    pub(crate) fn ended(&self, slot: usize) {
        let state = &mut *self.state.borrow_mut();
        let Some(inbound) = state.inbound.get_mut(slot).and_then(Option::take) else {
            return;
        };
        state.free.push(slot);
        let counts = &mut state.counts;
        counts.lists += inbound.lists;
        let copied = inbound.refused || inbound.unlent;
        counts.copied += u64::from(copied);
        counts.unlisted += u64::from(!copied && inbound.lists == 0);
    }
    /// Ends `phase`: its counts are kept under its name, and every fill still short of its checks is dropped.
    pub(crate) fn waited(&self, fills: u64) {
        self.state.borrow_mut().counts.waited += fills;
    }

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
            "check": TAGGED,
            "edged": self.turn.edged,
            "checker_cpu": state.checker,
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
                "by_checker": counts.by_checker,
                "by_owner": counts.by_owner,
                "waited": counts.waited,
                "first_lent": counts.edges[0][0],
                "first_copied": counts.edges[0][1],
                "last_lent": counts.edges[1][0],
                "last_copied": counts.edges[1][1],
                "turns": counts.turns,
                "checker_turns": counts.out_turns,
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

    /// The first call to `steps()` starts recording and returns an empty vector. Each later call returns the steps recorded since the previous call.
    #[cfg(test)]
    pub(crate) fn steps(&self) -> Vec<Step> {
        let steps = &mut self.state.borrow_mut().steps;
        steps.replace(Vec::new()).unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn flip(&self, buffer: usize, at: usize) {
        self.state.borrow_mut().turned.push((buffer, at));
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

    pub(crate) fn out(&self) -> u32 {
        self.checks.out()
    }

    pub(crate) fn cpu(&self) -> Option<usize> {
        self.cpu
    }
}
}
