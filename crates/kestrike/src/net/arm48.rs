//! Research arm of bet 48 of the outside seat outside-explore-hit-ns.
//!
//! The two-core loop of bet 47 at a request rate. Each thread books its busy polls, net of the link's copy
//! and flush and of the ring's pulls, by the record of the GET in flight and by the poll's place among the
//! GET's busy polls, and counts the iterations of its loop that an interruption stretched. `SLOTS48` sets
//! the ring's slot count (256), and `WEIGHTS48=a,b,c,d` the request mix of a pass.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

pub(crate) const RECORDS: usize = 4;
pub(crate) const ORDERS: usize = 8;
/// Bounds of the three classes of a stretched iteration, in ticks of the counter (ns here).
const GAPS: [u64; 3] = [2_000, 8_000, 32_000];
/// Classes of a GET by the stretched iterations ahead of it: none, one, two, three or more.
pub(crate) const AHEAD: usize = 4;
pub(crate) const WORDS: usize = RECORDS * (3 + 2 * ORDERS) + 6 + 3 * AHEAD;

/// The record of the GET in flight. The client's thread writes it at the GET's admission.
pub(crate) static KIND: AtomicUsize = AtomicUsize::new(0);
/// The owner's thread's words of the last pass.
pub(crate) static OWNER: [AtomicU64; WORDS] = [const { AtomicU64::new(0) }; WORDS];

/// The owner's thread's link sums of the last pass: the receive calls and the send calls, in ticks.
pub(crate) static OWNER_LINK: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

thread_local! {
    /// Ticks this thread's calls of the link's receive and send took, whole.
    pub(crate) static LINK_RECV: Cell<u64> = const { Cell::new(0) };
    pub(crate) static LINK_SEND: Cell<u64> = const { Cell::new(0) };
    static NEW: Cell<bool> = const { Cell::new(false) };
}

/// The open loop admitted a GET of `record`.
pub(crate) fn admitted(record: usize) {
    KIND.store(record, Ordering::Relaxed);
    NEW.set(true);
}

/// Whether a GET was admitted on this thread since the last call.
pub(crate) fn take_new() -> bool {
    NEW.replace(false)
}

/// Whether `NOLOG48=1` asks the simulated link for no delivery log.
pub(crate) fn nolog() -> bool {
    thread_local! {
        static ASKED: Cell<u8> = const { Cell::new(0) };
    }
    ASKED.with(|asked| {
        if asked.get() == 0 {
            asked.set(if std::env::var("NOLOG48").is_ok_and(|text| text == "1") { 2 } else { 1 });
        }
        asked.get() == 2
    })
}

/// The ring's slot count.
pub(crate) fn slots() -> usize {
    std::env::var("SLOTS48")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(256)
}

/// The request mix `WEIGHTS48` names, when it is set.
pub(crate) fn weights() -> Option<[u64; RECORDS]> {
    let text = std::env::var("WEIGHTS48").ok()?;
    let parts: Vec<u64> = text.split(',').map(|part| part.parse().expect("WEIGHTS48=a,b,c,d")).collect();
    assert_eq!(parts.len(), RECORDS, "WEIGHTS48=a,b,c,d");
    Some([parts[0], parts[1], parts[2], parts[3]])
}

/// One thread's sums of a pass by record and by a busy poll's place in its GET.
#[derive(Default, Clone, Copy)]
pub(crate) struct Extra {
    gets: [u64; RECORDS],
    busy: [u64; RECORDS],
    busy_ns: [u64; RECORDS],
    order: [[u64; ORDERS]; RECORDS],
    order_ns: [[u64; ORDERS]; RECORDS],
    place: usize,
    gaps: [u64; 3],
    gap_ns: [u64; 3],
    last_start: u64,
    last_busy: bool,
    /// Stretched iterations since the last busy poll, and the class of the GET in flight.
    pending: usize,
    class: usize,
    ahead_gets: [u64; AHEAD],
    ahead_ns: [u64; AHEAD],
    ahead_first_ns: [u64; AHEAD],
}

impl Extra {
    /// Books one iteration that started at `start`, whose poll took `ticks`; `new` marks the first busy
    /// poll of a GET.
    #[inline]
    pub(crate) fn book(&mut self, busy: bool, ticks: u64, before: (u64, u64, u64), new: bool, start: u64) {
        if !self.last_busy && self.last_start != 0 {
            let lull = start - self.last_start;
            if lull > GAPS[0] {
                let class = if lull > GAPS[2] { 2 } else if lull > GAPS[1] { 1 } else { 0 };
                self.gaps[class] += 1;
                self.gap_ns[class] += lull;
                self.pending += 1;
            }
        }
        self.last_start = start;
        self.last_busy = busy;
        if !busy {
            return;
        }
        let after = super::arm47::inside();
        let net = ticks - (after.0 - before.0) - (after.1 - before.1) - (after.2 - before.2);
        let kind = KIND.load(Ordering::Relaxed).min(RECORDS - 1);
        if new {
            self.place = 0;
            self.gets[kind] += 1;
            self.class = self.pending.min(AHEAD - 1);
            self.ahead_gets[self.class] += 1;
            self.ahead_first_ns[self.class] += net;
        }
        self.busy[kind] += 1;
        self.busy_ns[kind] += net;
        let place = self.place.min(ORDERS - 1);
        self.order[kind][place] += 1;
        self.order_ns[kind][place] += net;
        self.place += 1;
        self.ahead_ns[self.class] += net;
        self.pending = 0;
    }

    pub(crate) fn words(&self) -> [u64; WORDS] {
        let mut words = [0; WORDS];
        let mut at = 0;
        for kind in 0..RECORDS {
            words[at] = self.gets[kind];
            words[at + 1] = self.busy[kind];
            words[at + 2] = self.busy_ns[kind];
            at += 3;
            for place in 0..ORDERS {
                words[at] = self.order[kind][place];
                words[at + 1] = self.order_ns[kind][place];
                at += 2;
            }
        }
        for class in 0..AHEAD {
            words[at] = self.ahead_gets[class];
            words[at + 1] = self.ahead_ns[class];
            words[at + 2] = self.ahead_first_ns[class];
            at += 3;
        }
        for class in 0..3 {
            words[at] = self.gaps[class];
            words[at + 1] = self.gap_ns[class];
            at += 2;
        }
        words
    }

    /// Stores the words for the client's thread to print.
    pub(crate) fn publish(&self) {
        for (cell, word) in OWNER.iter().zip(self.words()) {
            cell.store(word, Ordering::Relaxed);
        }
    }

    pub(crate) fn published() -> [u64; WORDS] {
        let mut words = [0; WORDS];
        for (word, cell) in words.iter_mut().zip(&OWNER) {
            *word = cell.load(Ordering::Relaxed);
        }
        words
    }

    /// One end's part of the pass's line: by record its GETs, busy polls a GET, ns a GET and the mean ns
    /// of each place with the place's polls a GET; then the stretched iterations a second by class.
    pub(crate) fn line(name: &str, words: [u64; WORDS], span: u64) -> String {
        let mut text = String::new();
        let mut at = 0;
        for kind in 0..RECORDS {
            let gets = words[at];
            if gets != 0 {
                let g = gets as f64;
                text += &format!(
                    " {name}_r{kind}_gets={gets} {name}_r{kind}_busy_per_get={:.4} {name}_r{kind}_ns_per_get={:.1}",
                    words[at + 1] as f64 / g,
                    words[at + 2] as f64 / g
                );
                for place in 0..ORDERS {
                    let (n, ns) = (words[at + 3 + 2 * place], words[at + 4 + 2 * place]);
                    if n != 0 {
                        text += &format!(
                            " {name}_r{kind}_p{place}={:.1}x{:.3}",
                            ns as f64 / n as f64,
                            n as f64 / g
                        );
                    }
                }
            }
            at += 3 + 2 * ORDERS;
        }
        for class in 0..AHEAD {
            let (gets, ns, first) = (words[at], words[at + 1], words[at + 2]);
            if gets != 0 {
                text += &format!(
                    " {name}_ahead{class}_gets={gets} {name}_ahead{class}_ns_per_get={:.1} {name}_ahead{class}_first_ns={:.1}",
                    ns as f64 / gets as f64,
                    first as f64 / gets as f64
                );
            }
            at += 3;
        }
        let seconds = span as f64 / 1e9;
        for class in 0..3 {
            let (n, ns) = (words[at + 2 * class], words[at + 1 + 2 * class]);
            text += &format!(
                " {name}_gaps{class}_per_s={:.1} {name}_gap{class}_ns={:.0}",
                n as f64 / seconds,
                if n == 0 { 0.0 } else { ns as f64 / n as f64 }
            );
        }
        text
    }
}
