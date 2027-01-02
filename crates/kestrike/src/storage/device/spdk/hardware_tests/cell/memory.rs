//! Two in-process rings carry datagrams between the owner and each of its peers, one ring per direction.
//!
//! [`Rings`] is the shared state of one owner and its [`PEERS`] peers. [`Memory`] is the owner's end and implements [`Datagrams`]; [`Far`] holds one [`Port`] for each peer.
//!
//! Invariants:
//!
//! - COPIES: toward the owner, the peer writes the datagram into a posted receive buffer starting after [`FRAME_OVERHEAD`] bytes. Toward the peer, the owner's `send` copies the header and inline pieces into a ring entry and takes a device reference to each retained piece. The peer reads the pieces in place.
//! - CUSTODY: a posted buffer is the peer's to write from the store of `posted` that names it until the store of `filled` that names it. A retained piece is the peer's to read from the store of `sent` that names its entry until the store of `read` that names it. [`Memory::reclaim`] returns the references of every entry below `read`.
//! - NOTHING-LOST: if the owner has no buffer posted, the peer keeps the datagram and reports that outcome. The owner's `send` accepts the prefix that fits in free entries and returns its length.
//! - ONE-WRITER: only the owner thread stores `posted` and `sent`; only the thread holding the lane's [`Port`] stores `filled` and `read`. An `Acquire` load of `sent` lets the peer read published entries; an `Acquire` load of `read` lets the owner reuse consumed entries.
//! - WATCHED: a lane that a [`Watcher`] serves has two threads at the peer's end. The thread that holds the [`Port`] takes buffers and lays each datagram in one of the lane's two queues. It writes a prompt datagram into its buffer itself. A first frame it lays with its bytes, and the watcher writes them into the posted buffer at its first clock reading at or behind the frame's instant. The watcher alone stores `filled`. Each queue has one writer, which stores `laid`, and one reader, which stores `handed`.
//! - STOP: each peer call marks its port inside before checking `closed`, and a watcher marks its lane `watching` before the same check. A call or a watcher that observes `closed` exits before accessing the owner's buffers. [`Memory::stop`] waits for every port and every watcher to exit before recalling postings and dropping references.

super::binding::head_form! {
use std::cell::UnsafeCell;
use std::collections::VecDeque;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::net::{
    DatagramError, Datagrams, FRAME_OVERHEAD, HEADER_LEN, MAX_DATAGRAM, MAX_PACKED_GETS, Outgoing,
    PacketLease, PacketPool, Payload, PeerId, Received,
};
use crate::storage::{NicHold, RxPosted};

/// The transmit ring holds up to `TX_RING` datagrams awaiting peer pickup.
pub(crate) const TX_RING: u32 = 4096;

/// The peers of one owner: `PeerId(0)` and `PeerId(1)`.
pub(crate) const PEERS: usize = 2;

const STOP_PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);

#[repr(align(128))]
struct Index(AtomicU64);

impl Index {
    const fn new() -> Self {
        Self(AtomicU64::new(0))
    }
}

struct Entry {
    pieces: UnsafeCell<[(*const u8, u32); 3]>,
    copied: UnsafeCell<[u8; MAX_DATAGRAM]>,
}

/// A posted buffer's number, address and room.
type Post = UnsafeCell<(u32, *mut u8, u32)>;

struct Lane {
    posts: Box<[Post]>,
    posted: Index,
    fills: Box<[UnsafeCell<(u32, u32)>]>,
    filled: Index,
    entries: Box<[Entry]>,
    sent: Index,
    read: Index,
    inside: AtomicBool,
    gone: AtomicBool,
    /// Set while the lane's watcher writes a first frame into a posted buffer.
    watching: AtomicBool,
}

impl Lane {
    fn new(buffers: u32, tx_ring: u32) -> Self {
        let ring = buffers.next_power_of_two() as usize;
        Self {
            posts: (0..ring)
                .map(|_| UnsafeCell::new((0, std::ptr::null_mut(), 0)))
                .collect(),
            posted: Index::new(),
            fills: (0..ring).map(|_| UnsafeCell::new((0, 0))).collect(),
            filled: Index::new(),
            entries: (0..tx_ring.max(1).next_power_of_two())
                .map(|_| Entry {
                    pieces: UnsafeCell::new([(std::ptr::null(), 0); 3]),
                    copied: UnsafeCell::new([0; MAX_DATAGRAM]),
                })
                .collect(),
            sent: Index::new(),
            read: Index::new(),
            inside: AtomicBool::new(false),
            gone: AtomicBool::new(false),
            watching: AtomicBool::new(false),
        }
    }

    fn post(&self, at: u64) -> &Post {
        &self.posts[at as usize & (self.posts.len() - 1)]
    }

    fn fill(&self, at: u64) -> &UnsafeCell<(u32, u32)> {
        &self.fills[at as usize & (self.fills.len() - 1)]
    }

    fn entry(&self, at: u64) -> &Entry {
        &self.entries[at as usize & (self.entries.len() - 1)]
    }

    /// Whether the lane's port or its watcher can still access a buffer of the owner's arena.
    fn reaches(&self) -> bool {
        self.watching.load(Ordering::SeqCst)
            || self.inside.load(Ordering::SeqCst) && !self.gone.load(Ordering::SeqCst)
    }
}

pub(crate) struct Rings {
    /// The receive buffers the owner keeps posted for each peer.
    buffers: u32,
    lanes: [Lane; PEERS],
    closed: AtomicBool,
    moved: Index,
}

// SAFETY: Entry pointers refer to copied bytes in the entry or retained bytes in the owner's arena. ONE-WRITER assigns each index a single writer. A `Release` store publishes entry writes to the reader's `Acquire` load; CUSTODY and STOP keep the referenced bytes live during peer access.
unsafe impl Send for Rings {}
// SAFETY: ONE-WRITER and CUSTODY order access to the shared entries; STOP keeps the referenced buffers live during peer access.
unsafe impl Sync for Rings {}

impl Rings {
    pub(crate) fn new(rx_ring: u32, tx_ring: u32) -> Arc<Self> {
        let buffers = (rx_ring / PEERS as u32).max(1);
        Arc::new(Self {
            buffers,
            lanes: std::array::from_fn(|_| Lane::new(buffers, tx_ring)),
            closed: AtomicBool::new(false),
            moved: Index::new(),
        })
    }

    pub(crate) fn closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    /// After each nonzero `receive` or `send`, the owner's end publishes the cumulative count of datagrams drawn and datagrams sent.
    pub(crate) fn moved(&self) -> u64 {
        self.moved.0.load(Ordering::Relaxed)
    }

    /// Closing the rings blocks new port access to the owner's buffers. `Memory::settle` waits for accesses already in progress.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    /// Closes the rings and waits until no port stands inside the owner's buffers. `false` says that one still stands
    /// there past the wait, so the owner's arena stays.
    pub(crate) fn shut(&self) -> bool {
        self.close();
        let begun = std::time::Instant::now();
        while self.lanes.iter().any(Lane::reaches) {
            if begun.elapsed() > STOP_PATIENCE {
                return false;
            }
            std::thread::yield_now();
        }
        true
    }
}

struct Near<'a> {
    slots: Vec<Option<RxPosted<'a>>>,
    free: Vec<u32>,
    posted: u64,
    drawn: u64,
    holds: VecDeque<[Option<NicHold<'a>>; 2]>,
    sent: u64,
    reclaimed: u64,
}

pub(crate) struct Memory<'a> {
    rings: Arc<Rings>,
    lanes: [Near<'a>; PEERS],
    next: usize,
    drawn: u64,
    moved: u64,
    settled: bool,
}

impl<'a> Memory<'a> {
    pub(crate) fn over(rings: Arc<Rings>) -> Self {
        let buffers = rings.buffers;
        let lanes = std::array::from_fn(|at| Near {
            slots: (0..buffers).map(|_| None).collect(),
            free: (0..buffers).rev().collect(),
            posted: 0,
            drawn: 0,
            holds: VecDeque::with_capacity(rings.lanes[at].entries.len()),
            sent: 0,
            reclaimed: 0,
        });
        Self {
            rings,
            lanes,
            next: 0,
            drawn: 0,
            moved: 0,
            settled: false,
        }
    }

    pub(crate) fn stop(mut self) -> Result<(), String> {
        self.settle()
    }

    fn settle(&mut self) -> Result<(), String> {
        if std::mem::replace(&mut self.settled, true) {
            return Ok(());
        }
        if !self.rings.shut() {
            for near in &mut self.lanes {
                near.slots.clear();
                std::mem::forget(std::mem::take(&mut near.holds));
            }
            return Err("a peer's port stayed inside the owner's buffers".to_owned());
        }
        for near in &mut self.lanes {
            for posted in near.slots.drain(..).flatten() {
                // SAFETY: `closed` is set and no port stands inside, so by STOP the peer writes this buffer no more.
                unsafe { posted.unpost() };
            }
            near.holds.clear();
        }
        Ok(())
    }
}

impl Drop for Memory<'_> {
    fn drop(&mut self) {
        let _ = self.settle();
    }
}

impl<'a> Near<'a> {
    fn post(&mut self, lane: &Lane, pool: &PacketPool<'a>, room: u32, data_offset: usize) {
        let before = self.posted;
        while let Some(&id) = self.free.last() {
            let Ok(posted) = pool.post() else {
                break;
            };
            // SAFETY: `layout.data_room >= FRAME_OVERHEAD`, so `data_offset + FRAME_OVERHEAD` points within the buffer or one byte past its last byte.
            let at = unsafe { posted.device_addr().add(data_offset + FRAME_OVERHEAD) };
            // SAFETY: A free `id` bounds the unread count below `buffers`, so `self.posted` selects a writable slot. The release store to `lane.posted` publishes the entry to the peer.
            unsafe { *lane.post(self.posted).get() = (id, at.as_ptr(), room) };
            self.slots[id as usize] = Some(posted);
            self.free.pop();
            self.posted += 1;
        }
        if self.posted != before {
            lane.posted.0.store(self.posted, Ordering::Release);
        }
    }
}

impl<'a> Datagrams<'a> for Memory<'a> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        if self.rings.closed() {
            return Err(DatagramError::Closed);
        }
        let want = into.len().min(meta.len());
        let layout = pool.layout();
        let Some(room) = layout.data_room.checked_sub(FRAME_OVERHEAD) else {
            return Err(DatagramError::Failed { code: None });
        };
        if want == 0 {
            return Ok(0);
        }
        let room = u32::try_from(room).unwrap_or(u32::MAX);
        let mut count = 0;
        for turn in 0..PEERS {
            let at = (self.next + turn) % PEERS;
            let (lane, near) = (&self.rings.lanes[at], &mut self.lanes[at]);
            let filled = lane.filled.0.load(Ordering::Acquire);
            while near.drawn < filled && count < want {
                // SAFETY: the peer wrote this entry before its `Release` store of `filled`, which the `Acquire` load above read.
                let (id, len) = unsafe { *lane.fill(near.drawn).get() };
                near.drawn += 1;
                self.drawn += 1;
                let Some(posted) = near.slots.get_mut(id as usize).and_then(Option::take) else {
                    continue;
                };
                let len = len.min(room) as usize;
                // SAFETY: the peer finished writing this buffer before the same store of `filled`.
                let mut lease = unsafe { pool.received(posted, FRAME_OVERHEAD + len) };
                lease.keep(FRAME_OVERHEAD..FRAME_OVERHEAD + len);
                into[count] = Some(lease);
                meta[count] = Received {
                    peer: Some(PeerId(at as u16)),
                    truncated: false,
                };
                near.free.push(id);
                count += 1;
            }
            near.post(lane, pool, room, layout.data_offset);
        }
        self.next = (self.next + 1) % PEERS;
        if count > 0 {
            self.moved += count as u64;
            self.rings.moved.0.store(self.moved, Ordering::Relaxed);
        }
        Ok(count)
    }

    fn rx_ring(&self) -> u32 {
        self.rings.buffers * PEERS as u32
    }

    fn rx_drawn(&self) -> u64 {
        self.drawn
    }

    fn reclaim(&mut self) {
        for (lane, near) in self.rings.lanes.iter().zip(&mut self.lanes) {
            let read = if lane.gone.load(Ordering::Acquire) {
                near.sent
            } else {
                lane.read.0.load(Ordering::Acquire)
            };
            while near.reclaimed < read {
                near.holds.pop_front();
                near.reclaimed += 1;
            }
        }
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        if self.rings.closed() {
            return Err(DatagramError::Closed);
        }
        let mut count = 0;
        for datagram in batch {
            let at = usize::from(datagram.peer.0);
            let refused = match () {
                () if at >= PEERS => Some(None),
                () if datagram.len() > MAX_DATAGRAM => Some(Some(libc::EMSGSIZE)),
                () => None,
            };
            let (lane, near) = match refused {
                None => (&self.rings.lanes[at], &mut self.lanes[at]),
                Some(code) if count == 0 => return Err(DatagramError::Failed { code }),
                Some(_) => break,
            };
            if lane.gone.load(Ordering::Acquire) {
                count += 1;
                continue;
            }
            if near.sent - near.reclaimed >= lane.entries.len() as u64 {
                break;
            }
            let mut holds = [None, None];
            let mut held = true;
            for (hold, piece) in holds.iter_mut().zip(&datagram.payload) {
                if let Payload::Retained(source) = piece {
                    *hold = source.hold().ok();
                    held &= hold.is_some();
                }
            }
            if !held {
                if count == 0 {
                    return Err(DatagramError::Failed {
                        code: Some(libc::ESTALE),
                    });
                }
                break;
            }
            let entry = lane.entry(near.sent);
            // SAFETY: `sent - reclaimed` is below the ring's length, so `sent` selects a writable slot. The `Release` store of `sent` behind the batch publishes the entry to the peer.
            let (copied, pieces) = unsafe { (&mut *entry.copied.get(), &mut *entry.pieces.get()) };
            let mut end = datagram.header.len();
            copied[..end].copy_from_slice(datagram.header);
            pieces[0] = (copied.as_ptr(), end as u32);
            for (at, (piece, hold)) in datagram.payload.iter().zip(&holds).enumerate() {
                pieces[at + 1] = match (piece, hold) {
                    (Payload::Retained(_), Some(hold)) => {
                        let bytes = hold.bytes();
                        (bytes.as_ptr(), bytes.len() as u32)
                    }
                    _ => {
                        let bytes = piece.bytes();
                        let start = end;
                        end += bytes.len();
                        copied[start..end].copy_from_slice(bytes);
                        (copied[start..].as_ptr(), bytes.len() as u32)
                    }
                };
            }
            near.holds.push_back(holds);
            near.sent += 1;
            count += 1;
        }
        // One store of `sent` a lane hands the batch over. The peer reads `sent` without pause, so each store costs the owner the line.
        for (lane, near) in self.rings.lanes.iter().zip(&self.lanes) {
            if lane.sent.0.load(Ordering::Relaxed) != near.sent {
                lane.sent.0.store(near.sent, Ordering::Release);
            }
        }
        if count > 0 {
            self.moved += count as u64;
            self.rings.moved.0.store(self.moved, Ordering::Relaxed);
        }
        Ok(count)
    }
}

pub(crate) struct Far {
    pub(crate) ports: [Port; PEERS],
}

impl Far {
    pub(crate) fn over(rings: Arc<Rings>) -> Self {
        Self {
            ports: std::array::from_fn(|lane| Port {
                rings: Arc::clone(&rings),
                lane,
                taken: 0,
                filled: 0,
                read: 0,
                watched: None,
                timed: 0,
                prompt: 0,
            }),
        }
    }

    /// Every datagram of both lanes goes through the returned watcher from here on. `places` bounds the requests of one lane.
    pub(crate) fn watcher(&mut self, places: u32) -> Watcher {
        let rings = Arc::clone(&self.ports[0].rings);
        let lanes = (self.ports.iter_mut())
            .map(|port| {
                let watched = Arc::new(Watched::new(places));
                port.watched = Some(Arc::clone(&watched));
                Handing {
                    lane: port.lane,
                    watched,
                    timed: 0,
                    prompt: 0,
                    filled: port.filled,
                }
            })
            .collect();
        Watcher { rings, lanes }
    }
}

/// A finished datagram on its way from the lane's thread to the watcher.
#[derive(Clone, Copy)]
struct Laid {
    /// The watcher hands the datagram over at the first clock reading at or behind this instant.
    instant: u64,
    id: u32,
    len: u32,
    /// The places of the requests whose first frame this datagram carries, or of the one whose fragment it carries.
    marks: [u16; MAX_PACKED_GETS],
    marked: u8,
    fragment: bool,
}

const LAID: u64 = 1024;

/// The bytes of the longest first frame: a datagram of packed gets.
const FIRST: usize = MAX_PACKED_GETS * HEADER_LEN;

/// The lane holds the datagram head until the watcher copies `len` bytes into the posted buffer `to`.
struct Frame {
    bytes: [u8; FIRST],
    len: usize,
    to: *mut u8,
}

/// The finished datagrams of one lane, in the order in which they leave.
struct Queue {
    entries: Box<[UnsafeCell<Laid>]>,
    /// The frame of each entry of a queue of first frames; a queue of prompt datagrams holds none.
    frames: Box<[UnsafeCell<Frame>]>,
    laid: Index,
    handed: Index,
}

// SAFETY: WATCHED gives each index one writer. A `Release` store of `laid` publishes an entry to the watcher's `Acquire` load, and one of `handed` gives its place back to the lane's thread.
unsafe impl Sync for Queue {}
// SAFETY: a frame's address names a posted buffer of the owner's arena. CUSTODY gives that buffer to the peer's end until the store of `filled` that names it, and WATCHED passes it from the lane's thread to the watcher with the entry.
unsafe impl Send for Queue {}

impl Queue {
    fn new(frames: u64) -> Self {
        let none = Laid {
            instant: 0,
            id: 0,
            len: 0,
            marks: [0; MAX_PACKED_GETS],
            marked: 0,
            fragment: false,
        };
        Self {
            entries: (0..LAID).map(|_| UnsafeCell::new(none)).collect(),
            frames: (0..frames)
                .map(|_| {
                    UnsafeCell::new(Frame {
                        bytes: [0; FIRST],
                        len: 0,
                        to: std::ptr::null_mut(),
                    })
                })
                .collect(),
            laid: Index::new(),
            handed: Index::new(),
        }
    }

    fn entry(&self, at: u64) -> *mut Laid {
        self.entries[(at % LAID) as usize].get()
    }

    fn frame(&self, at: u64) -> *mut Frame {
        self.frames[(at % LAID) as usize].get()
    }

    /// Lays `one` behind the `at` datagrams laid before it. A full queue holds the lane's thread until the watcher has handed one over.
    fn lay(&self, at: u64, one: Laid) {
        while at - self.handed.0.load(Ordering::Acquire) >= LAID {
            std::hint::spin_loop();
        }
        // SAFETY: only the lane's thread lays, and `handed` tells that the watcher has read the entry whose place `one` takes.
        unsafe { *self.entry(at) = one };
        self.laid.0.store(at + 1, Ordering::Release);
    }

    /// Stores the head with `one` so the watcher can copy it into `to` at the datagram's scheduled instant.
    fn lay_first(&self, at: u64, one: Laid, (bytes, to): (&[u8], *mut u8)) {
        while at - self.handed.0.load(Ordering::Acquire) >= LAID {
            std::hint::spin_loop();
        }
        // SAFETY: only the lane's thread lays, and `handed` tells that the watcher has read the frame and the entry whose places these take.
        unsafe {
            let frame = &mut *self.frame(at);
            frame.bytes[..bytes.len()].copy_from_slice(bytes);
            (frame.len, frame.to) = (bytes.len(), to);
            *self.entry(at) = one;
        }
        self.laid.0.store(at + 1, Ordering::Release);
    }

    fn head(&self, at: u64) -> Option<Laid> {
        if self.laid.0.load(Ordering::Acquire) == at {
            return None;
        }
        // SAFETY: the lane's thread wrote this entry before its `Release` store of `laid`, which the `Acquire` load above read, and it leaves the place alone until `handed` passes `at`.
        Some(unsafe { *self.entry(at) })
    }
}

/// What a lane's thread shares with its watcher.
struct Watched {
    /// Datagrams that carry an instant, in the order of `Laid::instant`.
    timed: Queue,
    /// Frames that leave as soon as they are made.
    prompt: Queue,
    /// For the request at each place, the clock's reading behind the hand-over of its first frame.
    left: Box<[AtomicU64]>,
    /// For the request at each place, the watcher's reading ahead of its write of the first frame into the posted buffer.
    wrote: Box<[AtomicU64]>,
    /// Each place records the watcher's hand-over timestamp for a fragment laid by [`Inside::hand_fragment_at`].
    fragment: Box<[AtomicU64]>,
}

impl Watched {
    fn new(places: u32) -> Self {
        let marks = || (0..places).map(|_| AtomicU64::new(0)).collect();
        Self {
            timed: Queue::new(LAID),
            prompt: Queue::new(0),
            left: marks(),
            wrote: marks(),
            fragment: marks(),
        }
    }
}

struct Handing {
    lane: usize,
    watched: Arc<Watched>,
    timed: u64,
    prompt: u64,
    filled: u64,
}

impl Handing {
    fn hand(&mut self, rings: &Rings, one: &Laid) {
        let lane = &rings.lanes[self.lane];
        // SAFETY: each buffer in the peer's hands takes one entry, so `filled` selects a writable slot, and by WATCHED no other thread writes it. The `Release` store of `filled` publishes the entry and, by way of the queue, the buffer's bytes to the owner.
        unsafe { *lane.fill(self.filled).get() = (one.id, one.len) };
        self.filled += 1;
        lane.filled.0.store(self.filled, Ordering::Release);
    }

    fn mark(&self, one: &Laid, at: u64) {
        let marks = match one.fragment {
            true => &self.watched.fragment,
            false => &self.watched.left,
        };
        for place in &one.marks[..usize::from(one.marked)] {
            marks[usize::from(*place)].store(at, Ordering::Relaxed);
        }
    }

    /// Open rings: copies the timed head at `at` into its posted buffer, using `now` as the pre-write clock reading. Closed rings: returns `false` and leaves the posted buffer unchanged.
    fn write(&self, rings: &Rings, one: &Laid, at: u64, now: u64) -> bool {
        let first = usize::from(one.marked) * usize::from(!one.fragment);
        for place in &one.marks[..first] {
            self.watched.wrote[usize::from(*place)].store(now, Ordering::Relaxed);
        }
        let lane = &rings.lanes[self.lane];
        lane.watching.store(true, Ordering::SeqCst);
        let open = !rings.closed.load(Ordering::SeqCst);
        if open {
            // SAFETY: the lane's thread wrote this frame before its `Release` store of `laid` and leaves it alone until `handed` passes `at`. `to` names a posted buffer with room for the head's `len` bytes, which WATCHED gives to this thread, and STOP keeps it posted while `watching` stands and the rings are open.
            unsafe {
                let frame = &*self.watched.timed.frame(at);
                std::ptr::copy_nonoverlapping(frame.bytes.as_ptr(), frame.to, frame.len);
            }
        }
        lane.watching.store(false, Ordering::SeqCst);
        open
    }
}

/// The thread that hands over the finished datagrams of an owner's lanes.
pub(crate) struct Watcher {
    rings: Arc<Rings>,
    lanes: Vec<Handing>,
}

impl Watcher {
    /// Hands each datagram over at its instant until `stopped`. A mark stands before the hand-over and is written again behind it, so an answer finds one whatever holds this thread between the two.
    pub(crate) fn run(mut self, clock: impl Fn() -> Option<u64>, stopped: impl Fn() -> bool) {
        while !stopped() {
            self.round(&clock);
        }
    }

    /// One look at each lane: every datagram whose instant has come leaves.
    pub(crate) fn round(&mut self, clock: &impl Fn() -> Option<u64>) {
        let Self { rings, lanes } = self;
        for lane in lanes.iter_mut() {
            while let Some(one) = lane.watched.prompt.head(lane.prompt) {
                lane.hand(rings, &one);
                lane.prompt += 1;
                (lane.watched.prompt.handed.0).store(lane.prompt, Ordering::Release);
            }
            while let Some(one) = lane.watched.timed.head(lane.timed) {
                let Some(now) = clock().filter(|now| *now >= one.instant) else {
                    break;
                };
                lane.mark(&one, now);
                if lane.write(rings, &one, lane.timed, now) {
                    lane.hand(rings, &one);
                }
                lane.mark(&one, clock().unwrap_or(now));
                lane.timed += 1;
                (lane.watched.timed.handed.0).store(lane.timed, Ordering::Release);
            }
        }
    }
}

pub(crate) struct Port {
    rings: Arc<Rings>,
    lane: usize,
    taken: u64,
    filled: u64,
    read: u64,
    watched: Option<Arc<Watched>>,
    timed: u64,
    prompt: u64,
}

impl Drop for Port {
    fn drop(&mut self) {
        self.rings.lanes[self.lane]
            .gone
            .store(true, Ordering::SeqCst);
    }
}

pub(crate) struct Posted {
    lane: usize,
    id: u32,
    at: NonNull<u8>,
    room: u32,
}

impl Posted {
    pub(crate) fn room(&self) -> usize {
        self.room as usize
    }

    /// `window` returns a second view of the buffer's first `len` bytes, bounded by the buffer's room.
    #[cfg(test)]
    pub(crate) fn window(&self, len: usize) -> Window {
        Window {
            at: self.at,
            len: len.min(self.room()),
        }
    }
}

#[cfg(test)]
pub(crate) struct Window {
    at: NonNull<u8>,
    len: usize,
}

#[cfg(test)]
impl Window {
    /// `bytes` copies the window's bytes. The caller reads while no thread writes the buffer and while the owner's arena stands.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        // SAFETY: the range lies in the room the owner posted. The caller reads it while the watcher's clock stands ahead of the frame's instant or after the owner has drawn the datagram, so no thread writes it.
        unsafe { std::slice::from_raw_parts(self.at.as_ptr(), self.len).to_vec() }
    }
}

/// [`Port::enter`] grants access to the owner's buffers until the `Inside` guard drops.
pub(crate) struct Inside<'p> {
    port: &'p mut Port,
}

impl Drop for Inside<'_> {
    fn drop(&mut self) {
        self.port.rings.lanes[self.port.lane]
            .inside
            .store(false, Ordering::SeqCst);
    }
}

impl Port {
    pub(crate) fn enter(&mut self) -> Result<Inside<'_>, DatagramError> {
        let (lane, closed) = (&self.rings.lanes[self.lane], &self.rings.closed);
        lane.inside.store(true, Ordering::SeqCst);
        if closed.load(Ordering::SeqCst) {
            lane.inside.store(false, Ordering::SeqCst);
            return Err(DatagramError::Closed);
        }
        Ok(Inside { port: self })
    }

    pub(crate) fn closed(&self) -> bool {
        self.rings.closed()
    }

    /// The datagrams the owner has sent toward this peer so far.
    pub(crate) fn sent(&self) -> u64 {
        self.rings.lanes[self.lane].sent.0.load(Ordering::Acquire)
    }

    pub(crate) fn carried(&self) -> (u64, u64) {
        (self.filled, self.read)
    }

    pub(crate) fn watched(&self) -> bool {
        self.watched.is_some()
    }

    /// When the first frame of the request at `place` left, 0 where the watcher has not handed it over.
    pub(crate) fn left(&self, place: u16) -> u64 {
        let left = (self.watched.as_ref()).and_then(|watched| watched.left.get(usize::from(place)));
        left.map_or(0, |left| left.load(Ordering::Relaxed))
    }

    /// The watcher's reading ahead of its write of the first frame of the request at `place`, 0 where it has written none.
    pub(crate) fn wrote(&self, place: u16) -> u64 {
        let wrote =
            (self.watched.as_ref()).and_then(|watched| watched.wrote.get(usize::from(place)));
        wrote.map_or(0, |wrote| wrote.load(Ordering::Relaxed))
    }

    pub(crate) fn timed_laid(&self) -> u64 {
        self.timed
    }

    pub(crate) fn timed_left(&self, laid: u64) -> bool {
        (self.watched.as_ref())
            .is_none_or(|watched| watched.timed.handed.0.load(Ordering::Acquire) >= laid)
    }

    /// When the watcher handed over the fragment that [`Inside::hand_fragment_at`] laid for the request at `place`, or 0 where it has handed none over.
    pub(crate) fn fragment_left(&self, place: u16) -> u64 {
        let left =
            (self.watched.as_ref()).and_then(|watched| watched.fragment.get(usize::from(place)));
        left.map_or(0, |left| left.load(Ordering::Relaxed))
    }

    /// Takes the marks of the last request at `place` away, ahead of the next one's first frame.
    pub(crate) fn unmark(&self, place: u16) {
        let Some(watched) = self.watched.as_ref() else {
            return;
        };
        for marks in [&watched.left, &watched.wrote, &watched.fragment] {
            if let Some(mark) = marks.get(usize::from(place)) {
                mark.store(0, Ordering::Relaxed);
            }
        }
    }
}

impl Inside<'_> {
    fn lane(&self) -> &Lane {
        &self.port.rings.lanes[self.port.lane]
    }

    /// The posted buffers that `acquire` can still return.
    pub(crate) fn posted(&self) -> usize {
        let posted = self.lane().posted.0.load(Ordering::Acquire);
        usize::try_from(posted - self.port.taken).unwrap_or(usize::MAX)
    }

    pub(crate) fn acquire(&mut self) -> Option<Posted> {
        let lane = self.lane();
        if self.port.taken == lane.posted.0.load(Ordering::Acquire) {
            return None;
        }
        // SAFETY: the owner wrote this entry before its `Release` store of `posted`, which the `Acquire` load above read.
        let (id, at, room) = unsafe { *lane.post(self.port.taken).get() };
        let posted = Posted {
            lane: self.port.lane,
            id,
            at: NonNull::new(at)?,
            room,
        };
        self.port.taken += 1;
        Some(posted)
    }

    pub(crate) fn write(&mut self, posted: &mut Posted, at: usize, bytes: &[u8]) -> bool {
        let fits = posted.lane == self.port.lane
            && at
                .checked_add(bytes.len())
                .is_some_and(|end| end <= posted.room());
        if fits {
            // SAFETY: the range lies in the room the owner posted. CUSTODY gives that room to this port until `hand`, and STOP keeps it posted while this `Inside` lives.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    posted.at.as_ptr().add(at),
                    bytes.len(),
                );
            }
        }
        fits
    }

    /// Lays the first frames of the requests at `marks` for the watcher. The watcher writes `frame` into `posted` and hands the buffer over at its first clock reading at or behind `instant`, so the frame stays in the lane's own memory until then. Such datagrams come in the order of their instants. The port has to be watched.
    pub(crate) fn hand_at(&mut self, posted: Posted, frame: &[u8], instant: u64, marks: &[u16]) {
        self.lay_at(posted, (frame, frame.len()), instant, (marks, false));
    }

    pub(crate) fn hand_fragment_at(
        &mut self,
        posted: Posted,
        (head, len): (&[u8], usize),
        instant: u64,
        place: u16,
    ) {
        self.lay_at(posted, (head, len), instant, (&[place], true));
    }

    fn lay_at(
        &mut self,
        posted: Posted,
        (head, len): (&[u8], usize),
        instant: u64,
        (marks, fragment): (&[u16], bool),
    ) {
        let Some(watched) = &self.port.watched else {
            debug_assert!(false, "no watcher serves this lane");
            return;
        };
        let len = len.min(posted.room());
        let head = &head[..head.len().min(FIRST).min(len)];
        let mut one = Laid {
            instant,
            id: posted.id,
            len: len as u32,
            marks: [0; MAX_PACKED_GETS],
            marked: marks.len() as u8,
            fragment,
        };
        one.marks[..marks.len()].copy_from_slice(marks);
        (watched.timed).lay_first(self.port.timed, one, (head, posted.at.as_ptr()));
        self.port.timed += 1;
    }

    /// On AArch64 and x86-64, `push_out` cleans and invalidates each cache line overlapping `posted` bytes `at..at + len` and waits for completion. It acts only when the lanes match, `len > 0`, and `at + len` fits within `posted.room()` without overflow.
    pub(crate) fn push_out(&self, posted: &Posted, at: usize, len: usize) {
        const LINE: usize = 64;
        let fits = posted.lane == self.port.lane
            && (at.checked_add(len)).is_some_and(|end| end <= posted.room());
        if !fits || len == 0 {
            return;
        }
        let first = posted.at.as_ptr() as usize + at;
        for line in (first & !(LINE - 1)..first + len).step_by(LINE) {
            // SAFETY: the line holds a byte of the room the owner posted, which STOP keeps mapped while this `Inside` lives, and the instruction changes no byte.
            #[cfg(target_arch = "aarch64")]
            unsafe {
                std::arch::asm!("dc civac, {line}", line = in(reg) line, options(nostack, preserves_flags));
            }
            // SAFETY: the line holds a byte of the room the owner posted, which STOP keeps mapped while this `Inside` lives, and the instruction changes no byte.
            #[cfg(target_arch = "x86_64")]
            unsafe {
                std::arch::x86_64::_mm_clflush(line as *const u8);
            }
        }
        // SAFETY: the barrier takes no operand and changes no register or memory.
        #[cfg(target_arch = "aarch64")]
        unsafe {
            std::arch::asm!("dsb ish", options(nostack, preserves_flags));
        }
        // SAFETY: the fence takes no operand and changes no register or memory.
        #[cfg(target_arch = "x86_64")]
        unsafe {
            std::arch::x86_64::_mm_mfence();
        }
    }

    pub(crate) fn hand(&mut self, posted: Posted, len: usize) {
        debug_assert!(posted.lane == self.port.lane && len <= posted.room());
        if let Some(watched) = &self.port.watched {
            let one = Laid {
                instant: 0,
                id: posted.id,
                len: len.min(posted.room()) as u32,
                marks: [0; MAX_PACKED_GETS],
                marked: 0,
                fragment: false,
            };
            watched.prompt.lay(self.port.prompt, one);
            self.port.prompt += 1;
            return;
        }
        let lane = self.lane();
        // SAFETY: each buffer in the peer's hands takes one entry, so `filled` selects a writable slot. The `Release` store of `filled` publishes the entry and the buffer's bytes to the owner.
        unsafe { *lane.fill(self.port.filled).get() = (posted.id, len.min(posted.room()) as u32) };
        lane.filled.0.store(self.port.filled + 1, Ordering::Release);
        self.port.filled += 1;
    }

    /// The datagrams the owner has sent that this port has not read.
    pub(crate) fn waiting(&self) -> usize {
        let sent = self.lane().sent.0.load(Ordering::Acquire);
        usize::try_from(sent - self.port.read).unwrap_or(usize::MAX)
    }

    pub(crate) fn take<R>(&mut self, read: impl FnOnce([&[u8]; 3]) -> R) -> Option<R> {
        let lane = self.lane();
        if self.port.read == lane.sent.0.load(Ordering::Acquire) {
            return None;
        }
        let entry = lane.entry(self.port.read);
        // SAFETY: the owner wrote this entry before its `Release` store of `sent`, which the `Acquire` load above read. CUSTODY keeps each piece live until the store of `read` below.
        let pieces = unsafe {
            (*entry.pieces.get()).map(|(at, len)| match len {
                0 => &[][..],
                len => std::slice::from_raw_parts(at, len as usize),
            })
        };
        let result = read(pieces);
        lane.read.0.store(self.port.read + 1, Ordering::Release);
        self.port.read += 1;
        Some(result)
    }
}
}
