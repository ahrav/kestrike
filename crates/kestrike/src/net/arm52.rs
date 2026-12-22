use std::cell::UnsafeCell;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

const ROOM: usize = 9216;
pub(crate) const FIGURES: usize = 16;

#[repr(align(128))]
pub(crate) struct Apart<T>(pub(crate) T);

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
    fn new(slots: usize) -> Self {
        let slots = (0..slots)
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

    pub(crate) fn push(&self, ready: u64, bytes: &[u8], stop: &AtomicBool) {
        assert!(bytes.len() <= ROOM, "a datagram fits a slot");
        let tail = self.tail.0.load(Ordering::Relaxed);
        while tail - self.head.0.load(Ordering::Acquire) >= self.slots.len() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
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

    pub(crate) fn pop(&self, now: u64, take: &mut impl FnMut(&[u8])) -> bool {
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

#[derive(Clone, Copy)]
pub(crate) struct Conf {
    pub(crate) clients: usize,
    pub(crate) flight: usize,
    pub(crate) hit: usize,
    pub(crate) keys: usize,
    pub(crate) owner_cpu: usize,
    pub(crate) client_cpu: usize,
    pub(crate) delay: u64,
    pub(crate) disk: u64,
    pub(crate) think: u64,
    pub(crate) drawn: bool,
    pub(crate) warm_ms: u64,
    pub(crate) window_ms: u64,
    pub(crate) passes: u64,
    pub(crate) slots: usize,
    pub(crate) active: usize,
}

pub(crate) fn number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

/// `CLIENTS52` and the loop's other values, or `None` where `CLIENTS52` is unset.
pub(crate) fn conf() -> Option<Conf> {
    let clients = std::env::var("CLIENTS52").ok()?.parse().expect("CLIENTS52 is a count");
    let flight = number("FLIGHT52", 1) as usize;
    Some(Conf {
        clients,
        flight,
        hit: number("HIT52", 0) as usize,
        keys: (number("KEYS52", 4) as usize).max(1),
        owner_cpu: number("OWNERCPU52", 4) as usize,
        client_cpu: number("CLIENTCPU52", 5) as usize,
        delay: number("DELAY52", 0),
        disk: number("DISK52", 0),
        think: number("THINK52", 0),
        drawn: number("DRAWN52", 1) == 1,
        warm_ms: number("WARM52", 300),
        window_ms: number("WINDOW52", 1000),
        passes: number("PASSES52", 3),
        slots: number("SLOTS52", 512) as usize,
        active: number("ACTIVE52", clients as u64) as usize,
    })
}

pub(crate) struct Shared {
    pub(crate) to_owner: Box<[Ring]>,
    pub(crate) to_client: Box<[Ring]>,
    pub(crate) stop: AtomicBool,
    pub(crate) closing: AtomicBool,
    pub(crate) up: AtomicBool,
    pub(crate) active: AtomicUsize,
    pub(crate) done: AtomicUsize,
    pub(crate) phase: Apart<AtomicU64>,
    /// Index 0 is the owner's thread and `1 + p` client `p`'s.
    pub(crate) seen: Box<[Apart<AtomicU64>]>,
    pub(crate) figures: Box<[Apart<[AtomicU64; FIGURES]>]>,
    pub(crate) times: Box<[Mutex<Vec<u32>>]>,
    pub(crate) zero: u64,
}

pub(crate) fn shared(conf: &Conf) -> Arc<Shared> {
    let threads = conf.clients + 1;
    Arc::new(Shared {
        to_owner: (0..conf.clients).map(|_| Ring::new(conf.slots)).collect(),
        to_client: (0..conf.clients).map(|_| Ring::new(conf.slots)).collect(),
        stop: AtomicBool::new(false),
        closing: AtomicBool::new(false),
        up: AtomicBool::new(false),
        active: AtomicUsize::new(0),
        done: AtomicUsize::new(0),
        phase: Apart(AtomicU64::new(0)),
        seen: (0..threads).map(|_| Apart(AtomicU64::new(0))).collect(),
        figures: (0..threads)
            .map(|_| Apart([const { AtomicU64::new(0) }; FIGURES]))
            .collect(),
        times: (0..conf.clients).map(|_| Mutex::new(Vec::new())).collect(),
        zero: super::arm8::ticks(),
    })
}

pub(crate) fn pin(cpu: usize) {
    // SAFETY: `set` is a zeroed CPU set of the size the call names, and the call affects this thread alone.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_SET(cpu, &mut set);
        assert_eq!(libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set), 0, "the pin");
    }
}

/// One thread's sums over a window.
#[derive(Default, Clone, Copy)]
pub(crate) struct Sums {
    pub(crate) busy: u64,
    pub(crate) busy_raw: u64,
    pub(crate) busy_flush: u64,
    pub(crate) busy_copy: u64,
    pub(crate) quiet: u64,
    pub(crate) quiet_raw: u64,
    pub(crate) received: u64,
    pub(crate) sent: u64,
    pub(crate) between: u64,
    pub(crate) commands: u64,
    pub(crate) from: u64,
    pub(crate) span: u64,
    pub(crate) hits: u64,
    /// Busy polls that took a datagram, and the most datagrams one poll took.
    pub(crate) taking: u64,
    pub(crate) most: u64,
    pub(crate) landed: u64,
}

impl Sums {
    #[inline]
    pub(crate) fn book(&mut self, busy: bool, ticks: u64, before: (u64, u64, u64), received: u64, sent: u64) {
        let after = super::arm47::inside();
        if busy {
            self.busy += 1;
            self.busy_raw += ticks;
            self.busy_flush += after.0 - before.0;
            self.busy_copy += after.1 - before.1;
        } else {
            self.quiet += 1;
            self.quiet_raw += ticks;
        }
        if received != 0 {
            self.taking += 1;
            self.most = self.most.max(received);
        }
        self.received += received;
        self.sent += sent;
    }

    pub(crate) fn words(&self) -> [u64; FIGURES] {
        [
            self.busy, self.busy_raw, self.busy_flush, self.busy_copy, self.quiet, self.quiet_raw,
            self.received, self.sent, self.between, self.commands, self.span, self.hits, self.taking,
            self.most, self.landed, 0,
        ]
    }
}

pub(crate) fn hand_over(shared: &Shared, thread: usize, sums: &Sums) {
    for (cell, word) in shared.figures[thread].0.iter().zip(sums.words()) {
        cell.store(word, Ordering::Relaxed);
    }
}

pub(crate) fn taken(shared: &Shared, thread: usize) -> [u64; FIGURES] {
    let mut words = [0_u64; FIGURES];
    for (word, cell) in words.iter_mut().zip(shared.figures[thread].0.iter()) {
        *word = cell.load(Ordering::Relaxed);
    }
    words
}

/// Moves the phase one step and waits until every thread has acted on it.
pub(crate) fn step(shared: &Shared) {
    let patience = std::time::Instant::now();
    let phase = shared.phase.0.load(Ordering::Relaxed) + 1;
    shared.phase.0.store(phase, Ordering::Release);
    for seen in shared.seen.iter() {
        while seen.0.load(Ordering::Acquire) != phase {
            assert!(patience.elapsed().as_secs() < 20, "a thread answers the phase");
            std::thread::yield_now();
        }
    }
}
