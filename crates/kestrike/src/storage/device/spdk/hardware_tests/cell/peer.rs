//! [`Peer`] dispatches the load's planned sends to the owner over two sessions and returns one [`Answer`] per send.

super::binding::head_form! {
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{Scope, ScopedJoinHandle};

use super::loads::{self, Answer, Begins, Bound, End, Planned};
use super::memory::{Far, PEERS, Port, Posted, Watcher};
use super::ops::{Class, Op};
use crate::net::{
    Caps, Client, ClientConfig, ClientMemory, ClientRequest, DatagramError, Datagrams,
    EndpointConfig, FRAGMENT_LEN, FRAME_OVERHEAD, FetchConfig, FragmentGeometry, HEADER_LEN,
    KIND_AT, KeyEntry, Kind, Outcome, Outgoing, OwnerConfig, PacketLease, PacketPool, PeerId,
    PrepareRefused, REQUEST_AT, Received, Releases, RequestId, SMALL_FRAGMENTS, SessionState,
    ShardRoutes, Status, SupplyRefused, UploadConfig, UploadOutcome, sources,
};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{
    BufferArena, BufferConfig, CacheVersion, CpuSet, EngineBudget, HugepageSize, NodeMask,
    PoolKind, PoolSpec,
};

#[derive(Clone, Copy)]
pub(crate) struct Wire {
    pub(crate) endpoint: u32,
    pub(crate) peers: [(u32, [u8; 32]); PEERS],
    pub(crate) epoch: u32,
    pub(crate) config: OwnerConfig,
}

/// Common GET places that each peer leaves free, at most a quarter of its part. A finished get keeps its place until its peer's receipt, so peers that ask every place find none for a moment and the owner refuses a get.
const SPARE_GETS: u32 = 8;

impl Wire {
    /// The most requests one peer asks: its own share, and an even part of the gets that the peers hold in common less the spare ones of [`SPARE_GETS`].
    pub(super) fn requests(&self) -> u32 {
        let common = self.config.common_gets / PEERS as u32;
        self.config.peer_requests + common - SPARE_GETS.min(common / 4)
    }

    /// One session's request slots, then its shares of gets, large PUTs and small PUTs.
    pub(super) fn bounds(&self) -> (u32, [u32; 3]) {
        let requests = self.requests();
        let slots = self.config.caps.slots.min(requests).max(1);
        let puts = &self.config.put;
        let bounds = [
            (requests.saturating_sub(self.config.peer_put_reserve)).min(slots),
            puts.peer_puts.saturating_sub(puts.peer_small_puts),
            puts.peer_small_puts,
        ];
        (slots, bounds)
    }

    /// The share that `planned` takes a place of.
    pub(super) fn kind(&self, classes: &[Class], planned: &Planned) -> Result<usize, String> {
        let class = (classes.get(usize::from(planned.class)))
            .filter(|class| class.staged() == planned.body.1 as usize)
            .ok_or_else(|| format!("a send's class {} does not split its bytes", planned.class))?;
        let small =
            FragmentGeometry::fragments(class.staged() as u64) <= u64::from(SMALL_FRAGMENTS);
        Ok(match planned.op {
            Op::Fill if small && self.config.put.peer_small_puts > 0 => SMALL,
            Op::Fill => LARGE,
            Op::Get | Op::Invalidate => GETS,
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct Event {
    kind: u8,
    /// The request the frame names.
    wire: u64,
    at: u64,
}

const TAPPED_OUT: [Kind; 5] = [
    Kind::Get,
    Kind::PutBegin,
    Kind::PutPrepare,
    Kind::PutData,
    Kind::Invalidate,
];
const TAPPED_IN: [Kind; 2] = [Kind::PutReady, Kind::PutAck];

fn tapped(frame: &[u8], taps: &[Kind]) -> Option<(u8, u64)> {
    let kind = *frame.get(KIND_AT)?;
    let wire = frame.get(REQUEST_AT..)?.first_chunk()?;
    (taps.iter().any(|tapped| *tapped as u8 == kind)).then(|| (kind, u64::from_be_bytes(*wire)))
}

struct Link {
    port: Port,
    clock: fn() -> Option<u64>,
    spare: Vec<Posted>,
    events: RefCell<Vec<Event>>,
    took: Cell<u64>,
    held_back: Cell<u64>,
}

impl<'m> Datagrams<'m> for Link {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'m>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let want = into.len().min(meta.len());
        let layout = pool.layout();
        let Some(room) = layout.data_room.checked_sub(FRAME_OVERHEAD) else {
            return Err(DatagramError::Failed { code: None });
        };
        if want == 0 {
            return Ok(0);
        }
        let mut inside = self.port.enter()?;
        // The count is read before the clock, so each datagram this call takes stood in the ring at `took`.
        let waiting = inside.waiting();
        self.took.set((self.clock)().unwrap_or(0));
        let want = want.min(waiting);
        let mut count = 0;
        while count < want {
            let Ok(posted) = pool.post() else {
                break;
            };
            // SAFETY: `layout.data_room >= FRAME_OVERHEAD`, so the address points within the buffer or one byte past its last byte.
            let at = unsafe {
                posted
                    .device_addr()
                    .add(layout.data_offset + FRAME_OVERHEAD)
            };
            let events = self.events.get_mut();
            let took = self.took.get();
            let read = inside.take(|pieces| {
                if let Some((kind, wire)) = tapped(pieces[0], &TAPPED_IN) {
                    events.push(Event {
                        kind,
                        wire,
                        at: took,
                    });
                }
                let mut len = 0;
                for piece in pieces {
                    let kept = piece.len().min(room - len);
                    // SAFETY: `len + kept <= room`, the data room behind `at`, and the posted buffer is this call's alone until `received`.
                    unsafe {
                        std::ptr::copy_nonoverlapping(piece.as_ptr(), at.as_ptr().add(len), kept);
                    }
                    len += kept;
                }
                (
                    len,
                    pieces.iter().map(|piece| piece.len()).sum::<usize>() > room,
                )
            });
            let Some((len, truncated)) = read else {
                // SAFETY: This call retains exclusive access to the posted buffer.
                unsafe { posted.unpost() };
                break;
            };
            // SAFETY: This call finished writing the posted buffer.
            let mut lease = unsafe { pool.received(posted, FRAME_OVERHEAD + len) };
            lease.keep(FRAME_OVERHEAD..FRAME_OVERHEAD + len);
            into[count] = Some(lease);
            meta[count] = Received {
                peer: Some(PeerId(0)),
                truncated,
            };
            count += 1;
        }
        Ok(count)
    }

    fn rx_ring(&self) -> u32 {
        0
    }

    fn rx_drawn(&self) -> u64 {
        self.port.carried().1
    }

    fn reclaim(&mut self) {}

    fn send(&mut self, batch: &[Outgoing<'_, 'm>]) -> Result<usize, DatagramError> {
        if batch.is_empty() {
            return Ok(0);
        }
        let mut inside = self.port.enter()?;
        let mut count = 0;
        for datagram in batch {
            let Some(mut posted) = self.spare.pop().or_else(|| inside.acquire()) else {
                self.held_back.set(self.held_back.get() + 1);
                break;
            };
            let mut len = 0;
            let mut fits = datagram.peer == PeerId(0);
            for piece in std::iter::once(datagram.header)
                .chain(datagram.payload.iter().map(|piece| piece.bytes()))
            {
                fits = fits && inside.write(&mut posted, len, piece);
                len += piece.len();
            }
            if !fits {
                self.spare.push(posted);
                if count == 0 {
                    return Err(DatagramError::Failed {
                        code: Some(libc::EMSGSIZE),
                    });
                }
                break;
            }
            inside.hand(posted, len);
            let mut at = None;
            for frame in datagram.header.as_chunks::<HEADER_LEN>().0 {
                if let Some((kind, wire)) = tapped(frame, &TAPPED_OUT) {
                    let at = *at.get_or_insert_with(|| (self.clock)().unwrap_or(0));
                    self.events.get_mut().push(Event { kind, wire, at });
                }
            }
            count += 1;
        }
        Ok(count)
    }
}

/// What the peers of one life run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// The product's client.
    Client,
    /// The sessions of `ahead`, which lay each body ahead of its fill's instant.
    Laid,
    Unlaid,
}

impl Form {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Client => "the product's client",
            Self::Laid => "frames laid ahead",
            Self::Unlaid => "frames laid behind the grant",
        }
    }
}

pub(crate) struct Setup<'e> {
    pub(crate) far: Far,
    pub(crate) wire: Wire,
    pub(crate) bodies: &'e [u8],
    pub(crate) classes: &'e [Class],
    /// One processor carries both sessions on one thread; two carry one session each.
    pub(crate) cpus: Vec<usize>,
    pub(crate) form: Form,
    pub(crate) watch: Watch,
    pub(crate) lines: LaidLines,
    /// The first thread changes one byte of one laid body in each paced phase.
    pub(crate) changes: bool,
    pub(crate) prepares: Prepares,
    /// The life that each PREPARE states for its object.
    pub(crate) ttl_ms: u32,
}

/// Where the cache lines of a fragment's body stand once a session of `ahead` has written them into a posted buffer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum LaidLines {
    /// In the caches of the peer's processor, as its copy left them.
    #[default]
    Cache,
    /// In memory: the session cleans and invalidates each line behind its copy.
    Memory,
}

impl LaidLines {
    pub(crate) const RULE: &str = "cache or memory";

    pub(crate) fn worded(word: &str) -> Option<Self> {
        match word {
            "cache" => Some(Self::Cache),
            "memory" => Some(Self::Memory),
            _ => None,
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Cache => "cache",
            Self::Memory => "memory",
        }
    }
}

/// When a session of `ahead` sends the PREPARE of a fill of two or more fragments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Prepares {
    /// Behind the owner's AUTHORITY.
    #[default]
    Authority,
    /// With the BEGIN at the instant, flagged, toward an owner whose READY states 1 in both bytes of `put_ahead`.
    Begin,
    Window,
    Whole,
}

impl Prepares {
    pub(crate) const RULE: &str = "authority, begin, window or whole";

    pub(crate) fn worded(word: &str) -> Option<Self> {
        match word {
            "authority" => Some(Self::Authority),
            "begin" => Some(Self::Begin),
            "window" => Some(Self::Window),
            "whole" => Some(Self::Whole),
            _ => None,
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Authority => "authority",
            Self::Begin => "begin",
            Self::Window => "window",
            Self::Whole => "whole",
        }
    }
}

/// Who hands a session's finished datagrams over, each at its instant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Watch {
    /// The session's own thread, between its other work.
    #[default]
    None,
    /// A thread on the second of the peers' two processors; the first then carries both sessions.
    Second,
    /// A thread on a processor of its own.
    At(usize),
}

impl Watch {
    pub(crate) const RULE: &str = "none, second or a processor of its own";

    pub(crate) fn worded(word: &str) -> Option<Self> {
        match word {
            "none" => Some(Self::None),
            "second" => Some(Self::Second),
            cpu => cpu.parse().ok().map(Self::At),
        }
    }

    /// The watcher's processor beside peers on `cpus`. The product's client waits for its instants itself.
    pub(crate) fn seat(self, form: Form, cpus: &[usize]) -> Option<usize> {
        match self {
            _ if form == Form::Client => None,
            Self::None => None,
            Self::Second => cpus.get(1).copied(),
            Self::At(cpu) => Some(cpu),
        }
    }

    /// How many of an owner's clients one thread serves: each has its own where `cpus` name enough beside the watcher's.
    pub(super) fn clients(self, form: Form, cpus: &[usize]) -> usize {
        let watcher = self.seat(form, cpus);
        let left = cpus.iter().filter(|cpu| Some(**cpu) != watcher);
        if left.count() < PEERS { PEERS } else { 1 }
    }
}

const OPENING: u8 = 1;
pub(super) const READY: u8 = 2;

/// From a phase's offer to its first instant: longer than the owner's thread takes to read its journal and its counters at the phase's word.
const LEAD_NS: u64 = 50_000_000;

/// The answers for which a queue has pages ahead of a phase: 0.3 seconds of one session's gets at 200,000 a second.
const QUEUED: usize = 1 << 16;
pub(super) const NEAR_NS: u64 = 2_000;
const WAIT_US: u64 = 10_000_000;
const INVALIDATE_WAIT_US: u64 = 1_000_000;
/// How long an object lives that a peer puts, where the run names no life of its own.
pub(crate) const TTL_MS: u32 = 3_600_000;
const OPENINGS: u32 = 64;
const BOXES: u32 = 4096;
const SOURCES: u32 = 1024;
pub(super) const BATCH: u32 = 16;

#[derive(Default)]
struct Mail {
    offer: Option<Phase>,
    /// The latest phase, once each of its sends has an answer. The next offer frees it.
    spent: Option<Phase>,
    answers: VecDeque<Answer>,
    failed: Option<String>,
    gone: bool,
}

/// The advance that a case plants for the first thread's first session. Outside a test build the member holds no value: a member behind `#[cfg(test)]` among a macro's tokens is an element whose end the receipt verifier's census cannot read, so the member stands in both builds and its type differs. [`Turns`] follows the same rule.
#[cfg(test)]
type EarlyNs = std::sync::atomic::AtomicU64;
#[cfg(not(test))]
type EarlyNs = ();

/// The turn of a scene's clock that a joined watcher takes.
#[cfg(test)]
type Turns = Option<loads::turns::Seat>;
#[cfg(not(test))]
type Turns = ();

#[derive(Default)]
pub(super) struct Shared {
    go: AtomicBool,
    stop: AtomicBool,
    /// Set once a watching thread of several owners has left this owner's lanes.
    left: AtomicBool,
    state: AtomicU8,
    most: [AtomicU32; 3],
    mail: Mutex<Mail>,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "a case plants the advance and a test build takes it; outside one the member holds no value"
        )
    )]
    early_ns: EarlyNs,
}

impl Shared {
    #[cfg(test)]
    pub(super) fn planted(&self) -> u64 {
        self.early_ns.swap(0, Ordering::Relaxed)
    }

    fn mail(&self) -> std::sync::MutexGuard<'_, Mail> {
        self.mail.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub(super) fn stops(&self) {
        self.stop.store(true, Ordering::Release);
    }

    pub(super) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Whether the sessions were asked for and are not all active yet.
    pub(super) fn opening(&self) -> bool {
        self.state.load(Ordering::Relaxed) != READY && self.go.load(Ordering::Acquire)
    }

    pub(super) fn reach(&self, state: u8) {
        self.state.store(state, Ordering::Release);
    }

    pub(super) fn offered(&self) -> Option<Phase> {
        let phase = self.mail().offer.take()?;
        for most in &self.most {
            most.store(0, Ordering::Relaxed);
        }
        Some(phase)
    }

    pub(super) fn held(&self, kind: usize, count: u32) {
        self.most[kind].fetch_max(count, Ordering::Relaxed);
    }

    /// Keeps `phase`, whose sends all have answers, until the next offer. Its lists take hundreds of megabytes, and the
    /// kernel holds the process's memory map for tens of milliseconds while it takes them back. A thread of another
    /// owner that maps or meets a page in that time sleeps, and that owner's phase still runs.
    pub(super) fn keep(&self, phase: Phase) {
        self.mail().spent = Some(phase);
    }

    #[cfg(test)]
    pub(super) fn keeps(&self) -> Option<usize> {
        self.mail().spent.as_ref().map(Phase::len)
    }

    /// Frees the phase before and gives the empty queues of answers pages for `sends` answers, ahead of a begin.
    pub(super) fn readied(&self, left: &mut VecDeque<Answer>, sends: usize) {
        let mut mail = self.mail();
        let spent = mail.spent.take();
        for queue in [&mut mail.answers, left] {
            if queue.is_empty() {
                queue.resize(sends.min(QUEUED), UNSENT);
                queue.clear();
            }
        }
        drop(mail);
        drop(spent);
    }

    /// Answers what is left of `phase`, or of an offer that no thread took, as unanswered and refuses further offers.
    pub(super) fn leave(&self, phase: Option<Phase>) {
        let mut mail = self.mail();
        mail.gone = true;
        let Some(phase) = phase.or_else(|| mail.offer.take()) else {
            return;
        };
        let unsent = Answer {
            end_kind: End::Unanswered,
            ..UNSENT
        };
        let rest = phase.answers.into_iter().skip(phase.published);
        mail.answers
            .extend(rest.map(|answer| answer.unwrap_or(unsent)));
    }
}

/// A watching thread's clock: the instant of its scene's clock, which this read does not move, else the host's.
fn watched_clock() -> Option<u64> {
    #[cfg(test)]
    if let Some(now) = loads::turns::now() {
        return Some(now);
    }
    loads::clock()
}

/// The watchers that wait for the one thread on their processor, which owners of this process share.
pub(super) struct Board {
    cpu: usize,
    joined: Mutex<Vec<Joined>>,
    news: AtomicBool,
}

struct Joined {
    watcher: Watcher,
    shared: Arc<Shared>,
    /// The turn of a scene's clock that this watcher takes, as a thread of its own would.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "a test build takes the turn and gives it back; outside one the member holds no value"
        )
    )]
    turns: Turns,
}

static BOARDS: Mutex<Vec<Arc<Board>>> = Mutex::new(Vec::new());

/// The longest wait for a shared watching thread to leave an owner's lanes.
const LEAVES: std::time::Duration = std::time::Duration::from_secs(10);

impl Board {
    /// Gives `watcher` to the thread on `cpu`, which starts with the first owner that names it.
    pub(super) fn join(cpu: usize, watcher: Watcher, shared: &Arc<Shared>) -> std::io::Result<()> {
        let mut boards = BOARDS.lock().unwrap_or_else(PoisonError::into_inner);
        let one = Joined {
            watcher,
            shared: Arc::clone(shared),
            turns: Turns::default(),
        };
        #[cfg(test)]
        let one = Joined {
            turns: loads::turns::another(),
            ..one
        };
        if let Some(board) = boards.iter().find(|board| board.cpu == cpu) {
            board.waiting().push(one);
            board.news.store(true, Ordering::Release);
            return Ok(());
        }
        let board = Arc::new(Self {
            cpu,
            joined: Mutex::new(vec![one]),
            news: AtomicBool::new(true),
        });
        let theirs = Arc::clone(&board);
        std::thread::Builder::new()
            .name("cell-watch".to_owned())
            .spawn(move || theirs.watch())?;
        boards.push(board);
        Ok(())
    }

    fn waiting(&self) -> std::sync::MutexGuard<'_, Vec<Joined>> {
        self.joined.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Looks at each owner's lanes in turn until every owner has stopped its own.
    fn watch(self: Arc<Self>) {
        let seated = seat(Some(self.cpu));
        let mut held: Vec<Joined> = Vec::new();
        loop {
            if self.news.load(Ordering::Acquire) {
                self.news.store(false, Ordering::Release);
                held.append(&mut self.waiting());
                if let Err(failed) = &seated {
                    for one in &held {
                        one.shared
                            .mail()
                            .failed
                            .get_or_insert_with(|| failed.clone());
                    }
                }
            }
            let mut at = 0;
            while at < held.len() {
                if held[at].shared.stopped() {
                    let one = held.swap_remove(at);
                    drop(one.watcher);
                    one.shared.left.store(true, Ordering::Release);
                } else {
                    let one = &mut held[at];
                    #[cfg(test)]
                    let () = loads::turns::hold(one.turns.take());
                    one.watcher.round(&watched_clock);
                    #[cfg(test)]
                    let _ = loads::turns::read();
                    #[cfg(test)]
                    let () = one.turns = loads::turns::leave();
                    at += 1;
                }
            }
            if held.is_empty() {
                let mut boards = BOARDS.lock().unwrap_or_else(PoisonError::into_inner);
                if self.waiting().is_empty() {
                    boards.retain(|board| board.cpu != self.cpu);
                    return;
                }
            }
        }
    }
}

/// Whether the shared watching thread left the lanes of the owner of `shared` within `wait`.
pub(super) fn left(shared: &Shared, wait: std::time::Duration) -> bool {
    let since = std::time::Instant::now();
    while !shared.left.load(Ordering::Acquire) {
        if since.elapsed() > wait {
            return false;
        }
        std::thread::yield_now();
    }
    true
}

pub(crate) struct Peer<'s> {
    threads: Vec<(Arc<Shared>, Option<ScopedJoinHandle<'s, ()>>)>,
    /// The thread of each send of the latest offer.
    threads_of: Vec<u8>,
    /// Each thread's answers that `take` has fetched and not handed on.
    left: [VecDeque<Answer>; PEERS],
    taken: usize,
    bound: Bound,
    /// The thread that hands the sessions' finished datagrams over. It ends behind theirs. With no handle it is the thread on a processor of its own, which owners of this process may share.
    watcher: Option<(Arc<Shared>, Option<ScopedJoinHandle<'s, ()>>)>,
}

impl<'s> Peer<'s> {
    pub(crate) fn start<'e>(scope: &'s Scope<'s, 'e>, setup: Setup<'e>) -> std::io::Result<Self> {
        let Setup {
            mut far,
            wire,
            bodies,
            classes,
            mut cpus,
            form,
            watch,
            lines,
            changes,
            prepares,
            ttl_ms,
        } = setup;
        let mut peer = Self {
            threads: Vec::with_capacity(PEERS),
            threads_of: Vec::new(),
            left: Default::default(),
            taken: 0,
            bound: Bound::default(),
            watcher: None,
        };
        let split = watch.clients(form, &cpus);
        if let Some(cpu) = watch.seat(form, &cpus) {
            cpus.retain(|peer| *peer != cpu);
            let watcher = far.watcher(wire.bounds().0);
            let shared = Arc::new(Shared::default());
            let thread = if matches!(watch, Watch::At(_)) {
                Board::join(cpu, watcher, &shared)?;
                None
            } else {
                let state = Arc::clone(&shared);
                #[cfg(test)]
                let turns = loads::turns::another();
                let thread = std::thread::Builder::new()
                    .name("cell-watch".to_owned())
                    .spawn_scoped(scope, move || {
                        #[cfg(test)]
                        let () = loads::turns::hold(turns);
                        if let Err(failed) = seat(Some(cpu)) {
                            state.mail().failed.get_or_insert(failed);
                        }
                        watcher.run(watched_clock, || {
                            #[cfg(test)]
                            let _ = loads::turns::read();
                            state.stopped()
                        });
                    })?;
                Some(thread)
            };
            peer.watcher = Some((shared, thread));
        }
        let mut lanes: Vec<_> = far.ports.into_iter().enumerate().collect();

        let mut cpus = cpus.into_iter();
        while !lanes.is_empty() {
            let rest = lanes.split_off(split);
            let (theirs, cpu) = (std::mem::replace(&mut lanes, rest), cpus.next());
            let shared = Arc::new(Shared::default());
            let state = Arc::clone(&shared);
            let changes = changes && peer.threads.is_empty();
            #[cfg(test)]
            let turns = loads::turns::another();
            let thread = std::thread::Builder::new()
                .name("cell-peer".to_owned())
                .spawn_scoped(scope, move || {
                    #[cfg(test)]
                    let () = loads::turns::hold(turns);
                    let load = (bodies, classes);
                    let ran = match form {
                        Form::Client => run(theirs, &wire, load, (cpu, ttl_ms), &state),
                        _ => super::ahead::run(
                            theirs,
                            &wire,
                            load,
                            (cpu, form, lines),
                            changes,
                            (prepares, ttl_ms),
                            &state,
                        ),
                    };
                    if let Err(failed) = ran {
                        state.mail().failed.get_or_insert(failed);
                    }
                })?;
            peer.threads.push((shared, Some(thread)));
        }
        Ok(peer)
    }

    fn failed(&self) -> Result<(), String> {
        let mut failed = (self.threads.iter().chain(&self.watcher))
            .filter_map(|(shared, _)| shared.mail().failed.clone());
        failed.next().map_or(Ok(()), Err)
    }

    pub(crate) fn stop(mut self) -> Result<(), String> {
        for (shared, _) in &self.threads {
            shared.stop.store(true, Ordering::Release);
        }
        for (_, thread) in &mut self.threads {
            if thread.take().is_some_and(|thread| thread.join().is_err()) {
                return Err("a peer's thread panicked".to_owned());
            }
        }
        if let Some((shared, thread)) = &mut self.watcher {
            shared.stop.store(true, Ordering::Release);
            let ended = match thread.take() {
                Some(thread) => thread.join().is_ok(),
                None => left(shared, LEAVES),
            };
            if !ended {
                return Err("the watcher's thread did not end".to_owned());
            }
        }
        self.failed()
    }

    /// Plants a fault for the case of the frames written ahead: the first thread's first session aims the first frame of one send `early_ns` ahead of the send's planned instant.
    #[cfg(test)]
    pub(crate) fn plant(&self, early_ns: u64) {
        self.threads[0]
            .0
            .early_ns
            .store(early_ns, Ordering::Relaxed);
    }
}

impl Drop for Peer<'_> {
    fn drop(&mut self) {
        for (shared, _) in self.threads.iter().chain(&self.watcher) {
            shared.stop.store(true, Ordering::Release);
        }
        if let Some((shared, None)) = &self.watcher {
            let _ = left(shared, LEAVES);
        }
    }
}

struct Session<'m> {
    client: Client<'m, Link>,
    held: [u32; 3],
}

struct Flight {
    send: usize,
    session: usize,
    id: Option<RequestId>,
    wire: u64,
    /// The clock at the send's begin, and its planned instant where that lay ahead of the begin.
    begun_us: u64,
    due_us: u64,
    until_us: u64,
    op: Op,
    kind: usize,
    prepared: bool,
    supplied: u32,
    got: usize,
    like: bool,
    sent: u64,
    first_data: u64,
    ready: u64,
    last_data: u64,
    /// The GET frames of a get, or the DATA frames of a fill, that the client handed over.
    frames: u32,
    /// Where a [`short`] owner refused the get's last request: the clock from which the get asks again.
    asks_us: Option<u64>,
    /// The requests by which a get was asked again behind a refusal.
    asked_again: u32,
    acked: bool,
    instant: u64,
    /// The tapped frames of the send whose clock reading behind their hand-over lay ahead of `instant`.
    written_ahead: u16,
    /// For a fill, the tapped frames ahead of `instant`: its headers, its datagrams and its fragments, in that order.
    ahead: [u16; 3],
}

/// One thread's sends of a phase: those of `sends` at the places `mine`.
pub(super) struct Phase {
    pub(super) begin: u64,
    sends: Arc<[Planned]>,
    mine: Vec<u32>,
    pub(super) next: usize,
    answers: Vec<Option<Answer>>,
    published: usize,
    pub(super) closed: bool,
    waiting: [VecDeque<usize>; 3],
    /// For each kind, the reading at which the last start took the place that the kind's next send misses, until no send of the kind waits for a place.
    full: [Option<u64>; 3],
    /// The reading at the latest start.
    started: u64,
    /// Whether every place of a send's kind was taken at its planned instant, or earlier sends of the kind still waited for one. In a bounded phase a fill behind a get also waited where its kind was refused a place behind that instant. Each send due ahead of `offered` waited.
    pub(super) waited: Vec<bool>,
    /// Offer threads share this map. Each key maps to `u64::MAX` during a claimed fill and to `answer.end` after `End::Stored`. Other fill outcomes remove the entry.
    filled: Arc<Mutex<HashMap<[u8; 32], u64>>>,
    most: Option<u32>,
    held: u32,
    until: Option<u64>,
    /// The sends due ahead of this reading are the backlog of a phase whose clock began ahead of its offer. The thread's first [`Self::admit`] is taken to lie ahead of it.
    offered: u64,
}

impl Phase {
    pub(super) fn of(
        (sends, mine, closed): (Arc<[Planned]>, Vec<u32>, bool),
        filled: Arc<Mutex<HashMap<[u8; 32], u64>>>,
    ) -> Self {
        let mut waited = vec![false; mine.len()];
        // A zeroed list has no page until its first write, which would come at a send.
        waited.fill(std::hint::black_box(false));
        Self {
            begin: 0,
            next: 0,
            answers: vec![None; mine.len()],
            waited,
            mine,
            published: 0,
            closed,
            waiting: Default::default(),
            full: [None; 3],
            started: 0,
            sends,
            filled,
            most: None,
            held: 0,
            until: None,
            offered: 0,
        }
    }

    pub(super) fn bounded(self, most: Option<u32>, until: Option<u64>, offered: u64) -> Self {
        Self {
            most,
            until,
            offered,
            ..self
        }
    }

    pub(super) fn ordered(&self) -> bool {
        self.most.is_some()
    }

    fn begun(
        &mut self,
        start: &mut impl FnMut(usize, Planned, usize) -> bool,
        (at, planned, kind): (usize, Planned, usize),
    ) -> bool {
        let free = self.most.is_none_or(|most| self.held < most);
        let started = free && start(at, planned, kind);
        self.held += u32::from(started);
        started
    }

    fn cut(&mut self) {
        for at in self.next..self.len() {
            self.answers[at] = Some(UNSENT);
        }
        self.next = self.len();
        for kind in [GETS, LARGE, SMALL] {
            let waiting = std::mem::take(&mut self.waiting[kind]);
            for at in waiting {
                match self.stand(at) {
                    Stand::Wait => self.waiting[kind].push_back(at),
                    Stand::Leave | Stand::Start => self.answers[at] = Some(UNSENT),
                }
            }
        }
    }

    pub(super) fn send(&self, at: usize) -> Planned {
        self.sends[self.mine[at] as usize]
    }

    pub(super) fn len(&self) -> usize {
        self.answers.len()
    }

    /// The planned instant of the next send, `u64::MAX` behind the last.
    pub(super) fn next_due(&self) -> u64 {
        match self.next < self.len() {
            true => self.begin.saturating_add(self.send(self.next).at),
            false => u64::MAX,
        }
    }

    /// Waits for the next planned instant where it lies less than `NEAR_NS` behind `now`, and returns the clock's last reading.
    pub(super) fn near(&self, mut now: u64) -> Result<u64, String> {
        let due = self.next_due();
        while now < due && due - now < NEAR_NS {
            std::hint::spin_loop();
            now = loads::clock().ok_or("the load's clock gave no reading")?;
        }
        Ok(now)
    }

    /// A fill with `behind` waits until the preceding get has an answer. It then starts, or stays unsent where `answer` stored `End::Unsent` for it.
    fn stand(&self, at: usize) -> Stand {
        if !self.send(at).behind {
            return Stand::Start;
        }
        match at.checked_sub(1).and_then(|get| self.answers[get]) {
            None => Stand::Wait,
            Some(_) if self.left_out(at) => Stand::Leave,
            Some(_) => Stand::Start,
        }
    }

    pub(super) fn left_out(&self, at: usize) -> bool {
        self.answers[at].is_some_and(|answer| answer.end_kind == End::Unsent)
    }

    /// Starts each send that is due at `until` and finds a place; `now` is the clock's reading. A fill that waits for its get's miss holds back no send. A closed phase keeps the order of all others; in a paced one a send without a place holds back its own kind alone.
    pub(super) fn admit(
        &mut self,
        (now, until): (u64, u64),
        kind_of: impl Fn(&Planned) -> Result<usize, String>,
        mut start: impl FnMut(usize, Planned, usize) -> bool,
    ) -> Result<bool, String> {
        let mut admitted = false;
        if self.until.is_some_and(|cut| now >= cut) {
            self.cut();
            return Ok(admitted);
        }
        while self.next_due() <= until {
            let (at, planned) = (self.next, self.send(self.next));
            let kind = kind_of(&planned)?;
            match self.stand(at) {
                Stand::Wait => self.waiting[kind].push_back(at),
                _ if !self.closed => self.waiting[kind].push_back(at),
                Stand::Start if self.begun(&mut start, (at, planned, kind)) => admitted = true,
                Stand::Leave => self.answers[at] = Some(UNSENT),
                Stand::Start => break,
            }
            self.next += 1;
        }
        for kind in [GETS, LARGE, SMALL] {
            let (mut place, mut short) = (0, false);
            while let Some(&at) = self.waiting[kind].get(place) {
                let send = self.send(at);
                match self.stand(at) {
                    Stand::Wait => {
                        place += 1;
                        continue;
                    }
                    Stand::Leave => self.answers[at] = Some(UNSENT),
                    Stand::Start if self.begun(&mut start, (at, send, kind)) => {
                        let instant = self.begin.saturating_add(send.at);
                        // Under the one bound a free place goes to a waiting get first, so a fill can start to wait at its get's miss.
                        let behind = send.behind && self.most.is_some();
                        self.waited[at] = instant < self.offered
                            || self.full[kind].is_some_and(|full| behind || full <= instant);
                        self.started = now;
                        admitted = true;
                    }
                    Stand::Start => {
                        self.full[kind].get_or_insert(self.started);
                        short = true;
                        break;
                    }
                }
                self.waiting[kind].remove(place);
            }
            if !short {
                self.full[kind] = None;
            }
        }
        Ok(admitted)
    }

    /// A missed get claims its key in `filled` for the fill behind it when the key is absent or its entry is below `answer.sent`. Otherwise, the get marks that fill `End::Unsent`.
    pub(super) fn answer(&mut self, at: usize, answer: Answer) {
        self.held = self.held.saturating_sub(1);
        self.answers[at] = Some(Answer {
            waited: self.waited[at],
            ..answer
        });
        let (send, fill) = (self.send(at), at + 1);
        if send.behind {
            let mut filled = self.filled.lock().unwrap_or_else(PoisonError::into_inner);
            match answer.end_kind {
                End::Stored => filled.insert(send.key, answer.end),
                _ => filled.remove(&send.key),
            };
        } else if fill < self.len() && self.send(fill).behind {
            let claims = answer.end_kind.missed() && {
                let mut filled = self.filled.lock().unwrap_or_else(PoisonError::into_inner);
                let free = (filled.get(&send.key)).is_none_or(|&end| end < answer.sent);
                if free {
                    filled.insert(send.key, u64::MAX);
                }
                free
            };
            if !claims {
                self.answers[fill] = Some(UNSENT);
            }
        }
    }

    /// Hands on the answers that stand in the sends' order, and returns whether every send has one.
    pub(super) fn publish(&mut self, shared: &Shared) -> bool {
        let from = self.published;
        while self
            .answers
            .get(self.published)
            .is_some_and(Option::is_some)
        {
            self.published += 1;
        }
        if self.published != from {
            let ready = self.answers[from..self.published].iter().flatten();
            shared.mail().answers.extend(ready);
        }
        self.published == self.len()
    }
}

enum Stand {
    Start,
    Wait,
    Leave,
}

pub(super) const UNSENT: Answer = Answer {
    sent: 0,
    wrote: 0,
    first_data: 0,
    end: 0,
    own: 0,
    copied: false,
    waited: false,
    again: 0,
    asked_again: 0,
    written_ahead: 0,
    ahead: [0; 3],
    changed: None,
    with_prepare: false,
    with_data: false,
    end_kind: End::Unsent,
};

pub(super) fn seat(cpu: Option<usize>) -> Result<(), String> {
    let Some(cpu) = cpu else {
        return Ok(());
    };
    let refused = CpuSet::from_cpus(&[cpu])
        .ok_or_else(|| format!("the peer's processor {cpu} is outside a seat's range"))?
        .seat_current()
        .map_err(|error| format!("the peer's seat on processor {cpu}: {error}"))?;
    refused.map_or(Ok(()), |error| {
        Err(format!("the peer's memory policy: {error}"))
    })
}

/// Whether a get was refused with `status` for want of what each get gives back at its end: a place, a buffer for its bytes or the record of its read. The product's client ends such a get as `Outcome::Pressure`, behind which its application may ask again.
pub(super) fn short(status: Status) -> bool {
    matches!(
        status,
        Status::RequestPressure | Status::RetransmissionPressure | Status::ReadOpsPressure
    )
}

/// A refused get asks again this long behind its refusal, the client's own interval ahead of a get's resend: what finished gets still hold comes free in the meantime.
pub(super) const ASK_AGAIN_US: u64 = crate::net::FetchConfig::DEFAULT_RETRY_US;

pub(super) const GETS: usize = 0;
pub(super) const LARGE: usize = 1;
pub(super) const SMALL: usize = 2;

/// How a send ends that the owner answered with `status`. `End::Unanswered` is left for a send that heard nothing.
pub(super) fn wire_status(status: crate::net::Status) -> End {
    End::Refused(status as u16 as u8)
}

fn stream<'e>(bodies: &'e [u8], planned: &Planned) -> Result<&'e [u8], String> {
    let (at, len) = (planned.body.0 as usize, planned.body.1 as usize);
    at.checked_add(len)
        .and_then(|end| bodies.get(at..end))
        .ok_or_else(|| format!("a send names {len} bytes at {at}, outside the load's bodies"))
}

fn run(
    lanes: Vec<(usize, Port)>,
    wire: &Wire,
    (bodies, classes): (&[u8], &[Class]),
    (cpu, ttl_ms): (Option<usize>, u32),
    shared: &Shared,
) -> Result<(), String> {
    seat(cpu)?;
    let (slots, bounds) = wire.bounds();
    let window = wire.config.caps.window.max(1);
    let boxes = slots.saturating_mul(window).min(BOXES);
    let reserve = 2 * BATCH;
    let pools = [
        PoolSpec {
            kind: PoolKind::PacketReceive,
            count: boxes + reserve,
            buffer_len: 16_384,
        },
        PoolSpec {
            kind: PoolKind::PacketHeader,
            count: 4,
            buffer_len: 4096,
        },
        PoolSpec {
            kind: PoolKind::ReadResponse,
            count: SOURCES,
            buffer_len: FRAGMENT_LEN,
        },
    ];
    let nodes = NodeMask::from_nodes(&[0]).ok_or("the peer's arena names no node")?;
    let config = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes,
        pools: &pools,
    }
    .validate()
    .map_err(|refused| format!("the peer's arena: {refused:?}"))?;
    let endpoint = EndpointConfig {
        peers: 1,
        request_slots: slots,
        peer_requests: slots,
        receive_reserve: reserve,
        batch: BATCH,
    }
    .validate::<ClientRequest>(&config, 0)
    .map_err(|refused| format!("the peer's endpoint: {refused:?}"))?;
    let mut budget = EngineBudget::new(usize::MAX);
    let mut arenas = Vec::with_capacity(lanes.len());
    for _ in &lanes {
        let arena = BufferArena::initialize(&config, TestPlatform::heap(4096), &mut budget)
            .map_err(|failure| format!("the peer's arena: {failure:?}"))?;
        arenas.push(arena);
    }
    let (mut views, mut tables, mut boards) = (Vec::new(), Vec::new(), Vec::new());
    for arena in &arenas {
        let memory = endpoint
            .initialize(arena, &mut budget)
            .map_err(|refused| format!("the peer's request table: {refused:?}"))?;
        views.push(memory.receive);
        tables.push(memory.requests);
        let board = Releases::new(slots, &mut budget)
            .map_err(|refused| format!("the peer's release board: {refused:?}"))?;
        boards.push(board);
    }
    let routes = NonZeroU32::new(4)
        .and_then(|capacity| ShardRoutes::new(capacity, &mut budget).ok())
        .map(Arc::new)
        .ok_or("the peer's shard routes")?;
    let mut sessions = Vec::with_capacity(lanes.len());
    for (at, ((lane, port), requests)) in lanes.into_iter().zip(tables).enumerate() {
        let (principal, key) = wire.peers[lane];
        let memory = ClientMemory {
            receive: &views[at],
            releases: &boards[at],
            requests,
            sources: sources(&arenas[at], SOURCES, &mut budget)
                .map_err(|refused| format!("the peer's source slots: {refused:?}"))?,
            routes: Arc::clone(&routes),
        };
        let link = Link {
            port,
            clock: loads::clock,
            spare: Vec::new(),
            events: RefCell::default(),
            took: Cell::new(0),
            held_back: Cell::new(0),
        };
        let config = ClientConfig {
            endpoint: wire.endpoint,
            principal,
            caps: Caps { slots, window },
            fetch: FetchConfig {
                retry_us: WAIT_US,
                attempts: FetchConfig::DEFAULT_ATTEMPTS,
                window,
                boxes,
            },
            upload: UploadConfig {
                retry_us: 3_000,
                attempts: 20,
            },
            bootstrap_retry_us: 5_000,
            bootstrap_attempts: 8,
            batch: BATCH,
        };
        let entry = [KeyEntry {
            principal,
            key: &key,
        }];
        let client = Client::initialize(config, memory, link, &entry, wire.epoch, &mut budget)
            .map_err(|refused| format!("the peer's client {lane}: {:?}", refused.error))?;
        sessions.push(Session {
            client,
            held: [0; 3],
        });
    }
    let mut turn = Turn {
        sessions,
        wire,
        slots,
        bounds,
        bodies,
        classes,
        ttl_ms,
        flights: Vec::new(),
        wires: HashMap::new(),
        retiring: Vec::new(),
        phase: None,
        openings: 0,
        free: Vec::new(),
        steps: 0,
        asks_us: u64::MAX,
    };
    while !shared.stop.load(Ordering::Acquire) {
        let now = loads::clock().ok_or("the load's clock gave no reading")?;
        turn.step(now, shared)?;
        if turn.closed() {
            turn.abandon(shared);
            break;
        }
        std::hint::spin_loop();
    }
    Ok(())
}

struct Turn<'m, 'e> {
    sessions: Vec<Session<'m>>,
    wire: &'e Wire,
    slots: u32,
    bounds: [u32; 3],
    bodies: &'e [u8],
    classes: &'e [Class],
    ttl_ms: u32,
    flights: Vec<Option<Flight>>,
    free: Vec<usize>,
    /// The flight of each request, by its session, whether it is an INVALIDATE, and the number its frames carry.
    wires: HashMap<(usize, bool, u64), usize>,
    retiring: Vec<(usize, RequestId)>,
    phase: Option<Phase>,
    openings: u32,
    steps: u64,
    /// At most the least [`Flight::asks_us`] among the gets in flight, or `u64::MAX`.
    asks_us: u64,
}

impl Turn<'_, '_> {
    fn step(&mut self, now: u64, shared: &Shared) -> Result<(), String> {
        let now_us = now / 1_000;
        self.steps += 1;
        let mut stirred = self.steps.is_multiple_of(4096);
        for session in &mut self.sessions {
            let report = Client::poll(&mut session.client, now_us);
            stirred |= report.received > 0 || report.decided > 0;
        }
        stirred |= now_us >= self.asks_us;
        self.open(now_us, shared)?;
        self.note();
        let sessions = &mut self.sessions;
        self.retiring
            .retain(|(session, id)| !sessions[*session].client.retire(*id));
        if self.phase.is_none()
            && let Some(phase) = shared.offered()
        {
            self.phase = Some(phase);
        }
        let Some(mut phase) = self.phase.take() else {
            return Ok(());
        };
        let now = loads::clock().ok_or("the load's clock gave no reading")?;
        let now = phase.near(now)?;
        let now_us = now / 1_000;
        let (wire, classes, begin) = (self.wire, self.classes, phase.begin);
        let admitted = phase.admit(
            (now, now),
            |planned| wire.kind(classes, planned),
            |send, planned, kind| self.start((send, begin), planned, kind, now_us),
        )?;
        if admitted {
            for session in &mut self.sessions {
                Client::poll(&mut session.client, now_us);
            }
            self.note();
        }
        for kind in [GETS, LARGE, SMALL] {
            let held = self.sessions.iter().map(|session| session.held[kind]);
            shared.held(kind, held.sum());
        }
        if stirred || admitted {
            self.progress(&mut phase, now_us)?;
        }
        match phase.publish(shared) {
            true => shared.keep(phase),
            false => self.phase = Some(phase),
        }
        Ok(())
    }

    fn open(&mut self, now_us: u64, shared: &Shared) -> Result<(), String> {
        let state = shared.state.load(Ordering::Relaxed);
        if state == READY || !shared.go.load(Ordering::Acquire) {
            return Ok(());
        }
        let mut active = 0;
        for (at, session) in self.sessions.iter_mut().enumerate() {
            match session.client.state() {
                SessionState::Active => active += 1,
                SessionState::Opening => {}
                SessionState::Idle | SessionState::Failed => {
                    self.openings += 1;
                    if self.openings > OPENINGS {
                        return Err(format!(
                            "session {at} is not open behind {OPENINGS} openings"
                        ));
                    }
                    session.client.session(now_us);
                }
            }
        }
        let state = if active == self.sessions.len() {
            READY
        } else {
            OPENING
        };
        shared.state.store(state, Ordering::Release);
        Ok(())
    }

    fn note(&mut self) {
        for (at, session) in self.sessions.iter().enumerate() {
            let mut events = session.client.transport().events.borrow_mut();
            for event in events.drain(..) {
                let kind = event.kind;
                let once = kind == Kind::Invalidate as u8;
                let slot = self.wires.get(&(at, once, event.wire));
                let Some(flight) = slot.and_then(|&slot| self.flights[slot].as_mut()) else {
                    continue;
                };
                flight.frames += u32::from(match flight.op {
                    Op::Fill => kind == Kind::PutData as u8,
                    _ => kind == Kind::Get as u8,
                });
                let out = TAPPED_OUT.iter().any(|tapped| *tapped as u8 == kind);
                if out && event.at < flight.instant {
                    flight.written_ahead = flight.written_ahead.saturating_add(1);
                    if flight.op == Op::Fill {
                        let data = u16::from(kind == Kind::PutData as u8);
                        for (count, more) in flight.ahead.iter_mut().zip([1, 1, data]) {
                            *count = count.saturating_add(more);
                        }
                    }
                }
                if kind == Kind::PutData as u8 {
                    if flight.first_data == 0 {
                        flight.first_data = event.at;
                    }
                    if !flight.acked {
                        flight.last_data = event.at;
                    }
                } else if kind == Kind::PutReady as u8 {
                    if flight.ready == 0 {
                        flight.ready = event.at;
                    }
                } else if kind == Kind::PutAck as u8 {
                    flight.acked = true;
                } else if flight.sent == 0 && kind != Kind::PutPrepare as u8 {
                    flight.sent = event.at;
                }
            }
        }
    }

    fn start(
        &mut self,
        (send, begin): (usize, u64),
        planned: Planned,
        kind: usize,
        now_us: u64,
    ) -> bool {
        let class = self.classes[usize::from(planned.class)];
        let (metadata, body) = (class.metadata as u32, class.body as u32);
        let due_us = (begin.saturating_add(planned.at) / 1_000).min(now_us);
        for turn in 0..self.sessions.len() {
            let at = (send + turn) % self.sessions.len();
            let session = &mut self.sessions[at];
            let held: u32 = session.held.iter().sum();
            if held >= self.slots || session.held[kind] >= self.bounds[kind] {
                continue;
            }
            let client = &mut session.client;
            let started = match planned.op {
                Op::Get => client
                    .get_intended(planned.key, metadata, body, due_us, now_us, WAIT_US)
                    .ok()
                    .and_then(|id| Some((Some(id), client.get_wire(id)?))),
                Op::Fill => client
                    .put(planned.key, CacheVersion(0), now_us, WAIT_US)
                    .ok()
                    .and_then(|id| Some((Some(id), client.put_wire(id)?))),
                Op::Invalidate => client
                    .invalidate(planned.key, 0, 0)
                    .ok()
                    .map(|request| (None, request)),
            };
            let Some((id, wire)) = started else {
                continue;
            };
            session.held[kind] += 1;
            let flight = Flight {
                send,
                session: at,
                id,
                wire,
                begun_us: now_us,
                due_us,
                until_us: now_us.saturating_add(INVALIDATE_WAIT_US),
                op: planned.op,
                kind,
                prepared: false,
                supplied: 0,
                got: 0,
                like: true,
                sent: 0,
                first_data: 0,
                ready: 0,
                last_data: 0,
                frames: 0,
                asks_us: None,
                asked_again: 0,
                acked: false,
                instant: begin.saturating_add(planned.at),
                written_ahead: 0,
                ahead: [0; 3],
            };
            let slot = self.free.pop().unwrap_or_else(|| {
                self.flights.push(None);
                self.flights.len() - 1
            });
            self.flights[slot] = Some(flight);
            self.wires.insert((at, id.is_none(), wire), slot);
            return true;
        }
        false
    }

    fn closed(&self) -> bool {
        (self.sessions.iter()).any(|session| session.client.transport().port.closed())
    }

    fn abandon(&mut self, shared: &Shared) {
        self.note();
        let phase = self.phase.take().map(|mut phase| {
            for slot in 0..self.flights.len() {
                self.end(&mut phase, slot, End::Unanswered);
            }
            phase
        });
        shared.leave(phase);
    }

    fn progress(&mut self, phase: &mut Phase, now_us: u64) -> Result<(), String> {
        let mut invalidated = Vec::new();
        for (at, session) in self.sessions.iter_mut().enumerate() {
            while let Some(done) = session.client.take_invalidated() {
                invalidated.push((at, done));
            }
        }
        for (at, done) in invalidated {
            if let Some(&slot) = self.wires.get(&(at, true, done.request)) {
                self.end(phase, slot, End::Stored);
            }
        }
        self.asks_us = u64::MAX;
        for slot in 0..self.flights.len() {
            let Some(flight) = self.flights[slot].as_mut() else {
                continue;
            };
            let planned = phase.send(flight.send);
            let bytes = stream(self.bodies, &planned)?;
            let class = self.classes[usize::from(planned.class)];
            let client = &mut self.sessions[flight.session].client;
            let ended = match (flight.op, flight.id) {
                (Op::Get, Some(id)) => {
                    while let Some(lease) = client.take(id) {
                        let at = usize::try_from(lease.offset()).unwrap_or(usize::MAX);
                        let (same, _) = loads::alike(planned.compare, bytes, at, lease.bytes());
                        flight.like &= same;
                        flight.got += lease.bytes().len();
                    }
                    if flight.asks_us.is_none()
                        && matches!(client.outcome(id), Some(Outcome::Pressure(status)) if short(status))
                        && client.retire(id)
                    {
                        flight.asks_us = Some(now_us.saturating_add(ASK_AGAIN_US));
                        self.wires.remove(&(flight.session, false, flight.wire));
                    }
                    // The new request keeps the get's instants, so the wait stands in its time.
                    if let Some(asks_us) = flight.asks_us {
                        let until = flight.begun_us.saturating_add(WAIT_US);
                        if now_us >= until {
                            self.end(phase, slot, End::Unanswered);
                            continue;
                        }
                        let caps = (class.metadata as u32, class.body as u32);
                        let (due, left) = (flight.due_us, until - now_us);
                        let mut ask =
                            || client.get_intended(planned.key, caps.0, caps.1, due, now_us, left);
                        let id = (now_us >= asks_us).then(&mut ask).and_then(Result::ok);
                        if let Some((id, wire)) = id.and_then(|id| Some((id, client.get_wire(id)?)))
                        {
                            (flight.id, flight.wire, flight.asks_us) = (Some(id), wire, None);
                            flight.asked_again += 1;
                            self.wires.insert((flight.session, false, wire), slot);
                        } else {
                            self.asks_us = self.asks_us.min(asks_us);
                        }
                        continue;
                    }
                    client.outcome(id).map(|outcome| match outcome {
                        Outcome::Complete if flight.like && flight.got == bytes.len() => End::Hit,
                        Outcome::Complete => End::Unlike,
                        Outcome::Missing => End::Miss,
                        Outcome::Pressure(status)
                        | Outcome::Failed(status)
                        | Outcome::Incomplete(status) => wire_status(status),
                    })
                }
                (Op::Fill, Some(id)) => {
                    if !flight.prepared {
                        let (metadata, body) = (class.metadata as u32, class.body as u32);
                        match client.prepare(id, metadata, body, self.ttl_ms) {
                            Ok(()) => flight.prepared = true,
                            Err(PrepareRefused::Phase) => {}
                            Err(refused) => {
                                return Err(format!("a fill's PREPARE is refused: {refused:?}"));
                            }
                        }
                    }
                    if let Some(first) = client.put_first(id) {
                        let total = bytes.len() as u64;
                        while u64::from(flight.supplied)
                            < FragmentGeometry::cut_fragments(first, total)
                        {
                            let range =
                                FragmentGeometry::cut_fragment(first, flight.supplied, total);
                            let piece = &bytes[range.start as usize..range.end as usize];
                            match client.supply(id, flight.supplied, piece) {
                                Ok(_) => flight.supplied += 1,
                                Err(SupplyRefused::Slots | SupplyRefused::Prefix(_)) => break,
                                Err(refused) => {
                                    return Err(format!(
                                        "a fill's fragment is refused: {refused:?}"
                                    ));
                                }
                            }
                        }
                    }
                    client.put_outcome(id).map(|outcome| match outcome {
                        UploadOutcome::Published => End::Stored,
                        UploadOutcome::Failed(status) => wire_status(status),
                        UploadOutcome::NotStarted | UploadOutcome::Unknown => End::Unanswered,
                    })
                }
                (_, None) if now_us > flight.until_us => Some(End::Unanswered),
                _ => None,
            };
            if let Some(end_kind) = ended {
                self.end(phase, slot, end_kind);
            }
        }
        Ok(())
    }

    fn end(&mut self, phase: &mut Phase, slot: usize, end_kind: End) {
        let Some(flight) = self.flights[slot].take() else {
            return;
        };
        let session = &mut self.sessions[flight.session];
        let own = match flight.ready {
            0 => 0,
            ready => flight.last_data.saturating_sub(ready),
        };
        phase.answer(
            flight.send,
            Answer {
                sent: flight.sent,
                wrote: 0,
                first_data: flight.first_data,
                end: match end_kind {
                    End::Unanswered => 0,
                    _ => session.client.transport().took.get(),
                },
                own,
                copied: flight.op == Op::Fill,
                waited: false,
                again: flight.frames.saturating_sub(match flight.op {
                    Op::Fill => flight.supplied,
                    _ => 1 + flight.asked_again,
                }),
                asked_again: flight.asked_again,
                written_ahead: flight.written_ahead,
                ahead: flight.ahead,
                changed: None,
                with_prepare: false,
                with_data: flight.first_data != 0
                    && (flight.ready == 0 || flight.first_data < flight.ready),
                end_kind,
            },
        );
        session.held[flight.kind] -= 1;
        if let Some(id) = flight.id
            && flight.asks_us.is_none()
            && !session.client.retire(id)
        {
            self.retiring.push((flight.session, id));
        }
        self.wires
            .remove(&(flight.session, flight.id.is_none(), flight.wire));
        self.free.push(slot);
    }
}

impl loads::Peer for Peer<'_> {
    fn ready(&mut self) -> Result<bool, String> {
        self.failed()?;
        let ready = |(shared, _): &(Arc<Shared>, _)| {
            shared.go.store(true, Ordering::Release);
            shared.state.load(Ordering::Acquire) == READY
        };
        Ok(self
            .threads
            .iter()
            .map(ready)
            .fold(true, |all, one| all & one))
    }

    fn bound(&mut self, bound: Bound) {
        self.bound = bound;
    }

    fn offer_from(&mut self, sends: &[Planned], begins: Begins<'_>) -> Result<u64, String> {
        self.failed()?;
        if self.taken != self.threads_of.len() {
            return Err("the phase before has sends with no answer taken".to_owned());
        }
        let Bound {
            most,
            span_ns,
            from,
        } = self.bound;
        for ((shared, _), left) in self.threads.iter().zip(&mut self.left) {
            shared.readied(left, sends.len());
        }
        let mut mine = vec![Vec::new(); self.threads.len()];
        if most.is_some() && mine.len() > 1 {
            return Err("a bounded phase asks for both sessions on one thread".to_owned());
        }
        let mut next = 0;
        self.threads_of.clear();
        for (at, send) in sends.iter().enumerate() {
            if !send.behind {
                next = (next + 1) % mine.len();
            }
            mine[next].push(u32::try_from(at).map_err(|_| "a phase of 2^32 sends")?);
            self.threads_of.push(next as u8);
        }
        let closed = sends.last().is_none_or(|last| last.at == 0);
        let sends: Arc<[Planned]> = sends.into();
        let filled = Arc::default();
        let mut phases: Vec<_> = (mine.into_iter())
            .map(|mine| Phase::of((Arc::clone(&sends), mine, closed), Arc::clone(&filled)))
            .collect();
        let now = loads::clock().ok_or("the load's clock gave no reading")?;
        let begin = begins(now.saturating_add(LEAD_NS));
        let until = span_ns.map(|span| from.unwrap_or(begin).saturating_add(span));
        #[cfg(test)]
        let () = loads::turns::idle_until(begin.saturating_add(sends.first().map_or(0, |send| send.at)));
        let mut mails: Vec<_> = (self.threads.iter())
            .map(|(shared, _)| shared.mail())
            .collect();
        if mails.iter().any(|mail| mail.gone) {
            return Err("the owner closed the rings".to_owned());
        }
        for (mail, mut phase) in mails.iter_mut().zip(phases.drain(..)) {
            phase.begin = begin;
            mail.offer = Some(phase.bounded(most, until, now.saturating_add(LEAD_NS)));
        }
        self.taken = 0;
        Ok(begin)
    }

    fn take(&mut self, into: &mut Vec<Answer>) -> Result<bool, String> {
        self.failed()?;
        // The queues are swapped out under the lock and read behind it: `into` grows by copies that would hold a peer's thread at its next answers.
        for ((shared, _), left) in self.threads.iter().zip(&mut self.left) {
            if left.is_empty() {
                std::mem::swap(&mut shared.mail().answers, left);
            }
        }
        while let Some(&thread) = self.threads_of.get(self.taken) {
            let Some(answer) = self.left[usize::from(thread)].pop_front() else {
                break;
            };
            into.push(answer);
            self.taken += 1;
        }
        Ok(self.taken == self.threads_of.len())
    }

    /// With two threads, each count is the sum of the two threads' peaks.
    fn most(&self) -> (u32, u32, u32) {
        let read = |kind: usize| {
            let peaks = self.threads.iter().map(|(shared, _)| &shared.most[kind]);
            peaks.map(|peak| peak.load(Ordering::Relaxed)).sum()
        };
        (read(GETS), read(LARGE), read(SMALL))
    }
}
}
