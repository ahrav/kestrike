//! Research arm of bet 47 of the outside seat outside-explore-hit-ns.
//!
//! With `CORES47=C:O` the pair's loop runs on two threads, the client pinned to CPU `C` and the owner to
//! CPU `O`. Each thread holds its own link and polls its end in a loop on the processor's counter. A poll's
//! sends leave its link behind the poll and enter the ring toward the other end with an arrival: the later
//! of the poll's end plus `DELAY47` ns and the arrival of the datagram ahead, plus the datagram's bytes and
//! 66 bytes of framing at `WIRE47` Mbit/s (0: zero serialization time). A receive call reads the counter
//! once and moves the ring's datagrams that have arrived by that value into its link. A disk command ends
//! `DISK47` ns behind the end of the poll that submitted it. The time a receive call spends on the ring is
//! booked apart from the poll that made the call.

use std::cell::{Cell, RefCell, UnsafeCell};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

const ROOM: usize = 9216;
const FRAMING: u64 = 66;
/// Figures the owner's thread hands over at a pass's end.
pub(crate) const FIGURES: usize = 16;

#[repr(align(128))]
struct Apart<T>(T);

struct Slot {
    ready: UnsafeCell<u64>,
    len: UnsafeCell<usize>,
    bytes: UnsafeCell<Box<[u8]>>,
}

/// A ring of datagrams with one sending thread and one receiving thread.
pub(crate) struct Ring {
    head: Apart<AtomicUsize>,
    tail: Apart<AtomicUsize>,
    slots: Box<[Slot]>,
}

// SAFETY: the sending thread alone writes a slot, before it publishes the slot through `tail`; the
// receiving thread alone reads a slot, between that publication and its own advance of `head`.
unsafe impl Sync for Ring {}
// SAFETY: the ring owns its slots' memory.
unsafe impl Send for Ring {}

impl Ring {
    fn new() -> Self {
        let slots = (0..super::arm48::slots())
            .map(|_| Slot {
                ready: UnsafeCell::new(0),
                len: UnsafeCell::new(0),
                bytes: UnsafeCell::new(vec![0_u8; ROOM].into_boxed_slice()),
            })
            .collect();
        Self {
            head: Apart(AtomicUsize::new(0)),
            tail: Apart(AtomicUsize::new(0)),
            slots,
        }
    }

    /// Queues `bytes` with arrival `ready`. The sending thread calls it.
    fn push(&self, ready: u64, bytes: &[u8]) {
        assert!(bytes.len() <= ROOM, "a datagram fits a slot");
        let tail = self.tail.0.load(Ordering::Relaxed);
        while tail - self.head.0.load(Ordering::Acquire) >= self.slots.len() {
            std::hint::spin_loop();
        }
        let slot = &self.slots[tail % self.slots.len()];
        // SAFETY: the slot at `tail` is unpublished, so this thread alone reaches it.
        unsafe {
            *slot.ready.get() = ready;
            *slot.len.get() = bytes.len();
            super::arm27::copy((*slot.bytes.get()).as_mut_ptr(), bytes.as_ptr(), bytes.len());
        }
        self.tail.0.store(tail + 1, Ordering::Release);
    }

    /// Hands the oldest datagram to `take` when it has arrived by `now`. The receiving thread calls it.
    fn pop(&self, now: u64, take: &mut impl FnMut(&[u8])) -> bool {
        let head = self.head.0.load(Ordering::Relaxed);
        if head == self.tail.0.load(Ordering::Acquire) {
            return false;
        }
        let slot = &self.slots[head % self.slots.len()];
        // SAFETY: the slot at `head` is published and this thread alone advances `head`.
        unsafe {
            if *slot.ready.get() > now {
                return false;
            }
            take(&(&(*slot.bytes.get()))[..*slot.len.get()]);
        }
        self.head.0.store(head + 1, Ordering::Release);
        true
    }
}

/// What the two threads share: the two rings, the pass the client's thread runs and the owner's figures.
pub(crate) struct Shared {
    /// `rings[to]` carries datagrams toward end `to`, 0 the client and 1 the owner.
    rings: [Ring; 2],
    pub(crate) stop: AtomicBool,
    pub(crate) up: AtomicBool,
    /// Odd while a pass runs. The client's thread adds one at each pass's start and end.
    pub(crate) pass: Apart2,
    /// The value of `pass` the owner's thread has acted on.
    pub(crate) seen: Apart2,
    pub(crate) switches: AtomicU64,
    pub(crate) netcold: AtomicBool,
    pub(crate) figures: [AtomicU64; FIGURES],
    pub(crate) zero: u64,
}

#[repr(align(128))]
pub(crate) struct Apart2(pub(crate) AtomicU64);

#[derive(Clone, Copy)]
pub(crate) struct Conf {
    pub(crate) cpus: [usize; 2],
    ps_byte: u64,
    delay: u64,
    pub(crate) disk: u64,
}

/// `CORES47=C:O` and the wire's values, or `None` where `CORES47` is unset.
pub(crate) fn conf() -> Option<Conf> {
    let number = |name: &str, default: u64| -> u64 {
        std::env::var(name)
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(default)
    };
    let text = std::env::var("CORES47").ok()?;
    let cpus: Vec<usize> = text.split(':').map(|cpu| cpu.parse().expect("CORES47=C:O")).collect();
    assert_eq!(cpus.len(), 2, "CORES47=C:O");
    let mbit = number("WIRE47", 10_000);
    Some(Conf {
        cpus: [cpus[0], cpus[1]],
        ps_byte: if mbit == 0 { 0 } else { 8_000_000 / mbit },
        delay: number("DELAY47", 20_000),
        disk: number("DISK47", 100_000),
    })
}

pub(crate) fn shared() -> Arc<Shared> {
    Arc::new(Shared {
        rings: [Ring::new(), Ring::new()],
        stop: AtomicBool::new(false),
        up: AtomicBool::new(false),
        pass: Apart2(AtomicU64::new(0)),
        seen: Apart2(AtomicU64::new(0)),
        switches: AtomicU64::new(0),
        netcold: AtomicBool::new(false),
        figures: [const { AtomicU64::new(0) }; FIGURES],
        zero: super::arm8::ticks(),
    })
}

thread_local! {
    static END: RefCell<Option<(usize, Arc<Shared>, Conf)>> = const { RefCell::new(None) };
    /// The arrival of the last datagram this thread sent.
    static LAST: Cell<u64> = const { Cell::new(0) };
    /// Ticks the receive calls of this thread spent on the ring, and the datagrams they moved.
    pub(crate) static PULL_NS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static PULLED: Cell<u64> = const { Cell::new(0) };
    /// Receive calls of this thread, and those among them that moved a datagram.
    pub(crate) static PULLS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static PULL_HITS: Cell<u64> = const { Cell::new(0) };
}

/// Pins the calling thread to `cpu` and names it end `side` of `shared`.
pub(crate) fn enter(side: usize, shared: &Arc<Shared>, conf: Conf) {
    // SAFETY: `set` is a zeroed CPU set of the size the call names, and the call affects this thread alone.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_SET(conf.cpus[side], &mut set);
        assert_eq!(libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set), 0, "the pin");
    }
    END.set(Some((side, Arc::clone(shared), conf)));
}

/// Moves the datagrams that have arrived toward end `side` by the counter's value at the call into `inject`.
#[inline]
pub(crate) fn pull(side: usize, mut inject: impl FnMut(&[u8])) {
    END.with_borrow(|end| {
        let Some((own, shared, _)) = end else {
            return;
        };
        debug_assert_eq!(*own, side);
        let now = super::arm8::ticks();
        let mut moved = 0;
        while shared.rings[side].pop(now, &mut inject) {
            moved += 1;
        }
        PULLS.set(PULLS.get() + 1);
        if moved != 0 {
            PULLED.set(PULLED.get() + moved);
            PULL_HITS.set(PULL_HITS.get() + 1);
        }
        PULL_NS.set(PULL_NS.get() + (super::arm8::ticks() - now));
    });
}

/// Queues one datagram this thread's poll sent, which ended at `sent`, toward the other end.
pub(crate) fn push(sent: u64, bytes: &[u8]) {
    END.with_borrow(|end| {
        let (side, shared, conf) = end.as_ref().expect("a thread of the two-core loop");
        let wire = (bytes.len() as u64 + FRAMING) * conf.ps_byte / 1000;
        let ready = (sent + conf.delay).max(LAST.get()) + wire;
        LAST.set(ready);
        shared.rings[1 - side].push(ready, bytes);
    });
}

/// Whether the ring toward end `side` holds a datagram, arrived or in flight.
pub(crate) fn in_flight(shared: &Shared, side: usize) -> bool {
    let ring = &shared.rings[side];
    ring.head.0.load(Ordering::Relaxed) != ring.tail.0.load(Ordering::Relaxed)
}

/// Microseconds on the shared counter since the loop's start.
#[inline]
pub(crate) fn now_us(shared: &Shared) -> u64 {
    (super::arm8::ticks() - shared.zero) / 1000
}

/// The ends of the disk's commands, oldest first.
#[derive(Default)]
pub(crate) struct Disk {
    due: VecDeque<u64>,
}

impl Disk {
    /// The count of commands that have ended by `now`, which leave the queue.
    pub(crate) fn ended(&mut self, now: u64) -> u32 {
        let mut count = 0;
        while self.due.front().is_some_and(|&due| due <= now) {
            self.due.pop_front();
            count += 1;
        }
        count
    }

    /// Books `count` commands submitted by the poll that ended at `at`.
    pub(crate) fn submitted(&mut self, count: usize, at: u64, time: u64) {
        for _ in 0..count {
            self.due.push_back(at + time);
        }
    }
}

/// One end's sums over a pass: polls that moved something and polls that moved nothing.
#[derive(Default, Clone, Copy)]
pub(crate) struct Sums {
    pub(crate) busy: u64,
    /// Ticks of the busy polls, with the link's copy and flush and the ring's pulls inside.
    pub(crate) busy_raw: u64,
    /// The link's flush, the link's copy and the ring's pulls inside the busy polls.
    pub(crate) busy_flush: u64,
    pub(crate) busy_copy: u64,
    pub(crate) busy_pull: u64,
    pub(crate) quiet: u64,
    pub(crate) quiet_raw: u64,
    pub(crate) quiet_pull: u64,
    pub(crate) received: u64,
    pub(crate) sent: u64,
    /// Ticks between the polls: the drain into the ring, the disk's tick and the loop.
    pub(crate) between: u64,
    pub(crate) commands: u64,
    pub(crate) from: u64,
    pub(crate) span: u64,
}

/// The link's flush and copy ticks and the ring's pull ticks of this thread so far.
#[inline]
pub(crate) fn inside() -> (u64, u64, u64) {
    (
        super::arm8::NET_FLUSH_NS.get(),
        super::arm8::NET_COPY_NS.get(),
        PULL_NS.get(),
    )
}

impl Sums {
    /// Books one poll of `ticks` that moved `received` datagrams in and `sent` out.
    #[inline]
    pub(crate) fn book(&mut self, busy: bool, ticks: u64, before: (u64, u64, u64), received: u64, sent: u64) {
        let after = inside();
        if busy {
            self.busy += 1;
            self.busy_raw += ticks;
            self.busy_flush += after.0 - before.0;
            self.busy_copy += after.1 - before.1;
            self.busy_pull += after.2 - before.2;
        } else {
            self.quiet += 1;
            self.quiet_raw += ticks;
            self.quiet_pull += after.2 - before.2;
        }
        self.received += received;
        self.sent += sent;
    }

    pub(crate) fn words(&self) -> [u64; FIGURES] {
        [
            self.busy, self.busy_raw, self.busy_flush, self.busy_copy, self.busy_pull, self.quiet,
            self.quiet_raw, self.quiet_pull, self.received, self.sent, self.between, self.commands,
            self.span, 0, 0, 0,
        ]
    }

    /// One end's part of the pass's line, each sum a GET.
    pub(crate) fn line(name: &str, words: [u64; FIGURES], gets: f64) -> String {
        let per = |at: usize| words[at] as f64 / gets;
        let net = (words[1] - words[2] - words[3] - words[4]) as f64 / gets;
        let quiet = if words[5] == 0 { 0.0 } else { (words[6] - words[7]) as f64 / words[5] as f64 };
        format!(
            "{name}_busy_per_get={:.4} {name}_busy_ns_per_get={:.1} {name}_busy_raw_ns_per_get={:.1} {name}_flush_ns_per_get={:.1} {name}_copy_ns_per_get={:.1} {name}_pull_ns_per_get={:.1} {name}_quiet_per_get={:.1} {name}_quiet_ns={:.1} {name}_received_per_get={:.4} {name}_sent_per_get={:.4} {name}_between_ns_per_get={:.1} {name}_commands_per_get={:.4} {name}_span_ns_per_get={:.1}",
            per(0), net, per(1), per(2), per(3), per(4), per(5), quiet, per(8), per(9), per(10), per(11), per(12),
        )
    }
}
