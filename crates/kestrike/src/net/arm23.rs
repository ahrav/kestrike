use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use super::arm22::{CLEARED, DELIVERED, PASS_END, PASS_START, TO_CLIENT, TO_OWNER};
use super::datagram::{DatagramError, Datagrams, Outgoing, PeerId, Received};
use super::packet::{PacketLease, PacketPool};

/// A datagram the owner sent: turn, length, then its bytes.
pub(crate) const TO_CLIENT_BYTES: u8 = 6;
/// Draws made before the client started.
pub(crate) const DRAWS: u8 = 7;

const HEAD: usize = 13;

thread_local! {
    pub(crate) static FULL: Cell<bool> = const { Cell::new(false) };
    static LOG: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static CURSOR: Cell<usize> = const { Cell::new(0) };
    static QUEUE: RefCell<VecDeque<(usize, usize)>> = const { RefCell::new(VecDeque::new()) };
    static TURN: Cell<u64> = const { Cell::new(0) };
    pub(crate) static MATCHED: Cell<u64> = const { Cell::new(0) };
    pub(crate) static MISMATCHED: Cell<u64> = const { Cell::new(0) };
    pub(crate) static UNSENT: Cell<u64> = const { Cell::new(0) };
    pub(crate) static HANDED: Cell<u64> = const { Cell::new(0) };
    pub(crate) static RECORDED_HANDED: Cell<u64> = const { Cell::new(0) };
    pub(crate) static SENT_BYTES: Cell<u64> = const { Cell::new(0) };
    pub(crate) static HANDED_BYTES: Cell<u64> = const { Cell::new(0) };
}

fn head(log: &[u8], at: usize) -> (u8, u64, u32) {
    (
        log[at],
        u64::from_le_bytes(log[at + 1..at + 9].try_into().unwrap()),
        u32::from_le_bytes(log[at + 9..at + 13].try_into().unwrap()),
    )
}

fn bump(sum: &'static std::thread::LocalKey<Cell<u64>>, by: u64) {
    sum.set(sum.get() + by);
}

/// Loads a record and returns its count of draws.
pub(crate) fn load(log: Vec<u8>) -> u64 {
    let (kind, _, value) = head(&log, 0);
    assert_eq!(kind, DRAWS, "the record begins with the draws");
    LOG.set(log);
    CURSOR.set(HEAD);
    u64::from(value)
}

pub(crate) fn set_turn(turn: u64) {
    TURN.set(turn);
}

fn same(datagram: &Outgoing<'_, '_>, mut recorded: &[u8]) -> bool {
    if datagram.len() != recorded.len() {
        return false;
    }
    let mut eat = |bytes: &[u8]| {
        let (front, rest) = recorded.split_at(bytes.len());
        recorded = rest;
        super::arm27::equal(front, bytes)
    };
    eat(datagram.header) && datagram.payload.iter().all(|piece| eat(piece.bytes()))
}

/// Compares one datagram the client sends with the next recorded datagram toward the owner.
pub(crate) fn sent(datagram: &Outgoing<'_, '_>) {
    let now = TURN.get();
    bump(&SENT_BYTES, datagram.len() as u64);
    let matched = LOG.with_borrow(|log| {
        let mut at = CURSOR.get();
        loop {
            if at + HEAD > log.len() {
                CURSOR.set(at);
                return false;
            }
            let (kind, turn, value) = head(log, at);
            match kind {
                DELIVERED | PASS_START | PASS_END if turn <= now => {
                    bump(&RECORDED_HANDED, u64::from(kind == DELIVERED));
                    at += HEAD;
                }
                TO_OWNER => {
                    let body = &log[at + HEAD..at + HEAD + value as usize];
                    CURSOR.set(at + HEAD + value as usize);
                    return turn == now && same(datagram, body);
                }
                _ => {
                    CURSOR.set(at);
                    return false;
                }
            }
        }
    });
    bump(if matched { &MATCHED } else { &MISMATCHED }, 1);
}

/// Ends a turn: queues the recorded datagrams the owner sent in it.
pub(crate) fn end_turn(now: u64) {
    LOG.with_borrow(|log| {
        QUEUE.with_borrow_mut(|queue| {
            let mut at = CURSOR.get();
            while at + HEAD <= log.len() {
                let (kind, turn, value) = head(log, at);
                if turn > now {
                    break;
                }
                at += HEAD;
                match kind {
                    TO_CLIENT_BYTES => {
                        queue.push_back((at, value as usize));
                        at += value as usize;
                    }
                    TO_OWNER => {
                        bump(&UNSENT, 1);
                        at += value as usize;
                    }
                    TO_CLIENT => at += 8,
                    CLEARED => queue.clear(),
                    DELIVERED => bump(&RECORDED_HANDED, 1),
                    _ => {}
                }
            }
            CURSOR.set(at);
        });
    });
}

pub(crate) fn ended() -> bool {
    LOG.with_borrow(|log| CURSOR.get() + HEAD > log.len()) && QUEUE.with_borrow(VecDeque::is_empty)
}

/// Hands every queued datagram to the simulated link.
pub(crate) fn drain(mut inject: impl FnMut(&[u8])) {
    LOG.with_borrow(|log| {
        QUEUE.with_borrow_mut(|queue| {
            for (at, len) in queue.drain(..) {
                inject(&log[at..at + len]);
            }
        });
    });
}

thread_local! {
    /// The transport writes a turn's datagrams into posted buffers when the turn ends, one turn ahead of the
    /// receive that hands them over.
    pub(crate) static STAGE: Cell<bool> = const { Cell::new(false) };
    pub(crate) static STAGE_TICKS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static LEAD: Cell<u64> = const { Cell::new(0) };
}

/// What the pump asks of a transport when a turn ends.
pub(crate) trait Staging {
    fn stage(&self) {}
    fn hint_staged(&self) {}
}

impl Staging for super::link::LinkEnd<'_> {}

/// A transport of one copy a received datagram and one comparison a sent one.
pub(crate) struct ReplayEnd<'a> {
    pool: &'a PacketPool<'a>,
    staged: RefCell<VecDeque<(crate::storage::RxPosted<'a>, usize)>>,
}

impl<'a> ReplayEnd<'a> {
    pub(crate) fn new(pool: &'a PacketPool<'a>) -> Self {
        Self {
            pool,
            staged: RefCell::new(VecDeque::new()),
        }
    }

    /// Writes one queued datagram into a posted buffer, flushed when the cold switch is set.
    fn write(&self, log: &[u8], at: usize, len: usize) -> Option<crate::storage::RxPosted<'a>> {
        let layout = self.pool.layout();
        assert!(len <= layout.data_room, "a recorded datagram fits a receive buffer");
        let posted = self.pool.post().ok()?;
        // SAFETY: the posted buffer is this transport's alone until it is received, and the length lies
        // inside its data room.
        unsafe {
            let room = posted.device_addr().add(layout.data_offset).as_ptr();
            super::arm27::copy(room, log.as_ptr().add(at), len);
            super::arm8::nic_wrote(room, len);
        }
        Some(posted)
    }
}

impl Staging for ReplayEnd<'_> {
    fn hint_staged(&self) {
        self.hint_lines_of_staged();
    }

    fn stage(&self) {
        if !STAGE.get() {
            return;
        }
        let from = super::arm8::ticks();
        let flush = super::arm8::NET_FLUSH_NS.get();
        LOG.with_borrow(|log| {
            QUEUE.with_borrow_mut(|queue| {
                let mut staged = self.staged.borrow_mut();
                while let Some(&(at, len)) = queue.front() {
                    let Some(posted) = self.write(log, at, len) else {
                        break;
                    };
                    queue.pop_front();
                    staged.push_back((posted, len));
                }
            });
        });
        if super::arm13::on(6) {
            self.hint_staged();
        }
        super::arm8::NET_FLUSH_NS.set(flush);
        STAGE_TICKS.set(STAGE_TICKS.get() + (super::arm8::ticks() - from));
    }
}

impl ReplayEnd<'_> {
    fn hint_lines_of_staged(&self) {
        let layout = self.pool.layout();
        let (far, paced) = (super::arm13::on(4), super::arm13::on(8));
        let mut issued = 0_u32;
        for (posted, len) in self.staged.borrow().iter() {
            let mut at = posted.device_addr().as_ptr().addr() + layout.data_offset;
            let end = at + len;
            at &= !63;
            while at < end {
                pld(at, far);
                at += 64;
                issued += 1;
                if paced && issued % 16 == 0 {
                    std::hint::black_box(super::arm8::ticks());
                    std::hint::black_box(super::arm8::ticks());
                }
            }
        }
    }
}

impl Drop for ReplayEnd<'_> {
    fn drop(&mut self) {
        for (posted, _) in self.staged.borrow_mut().drain(..) {
            // SAFETY: no call writes a staged buffer once the transport is dropped.
            unsafe { posted.unpost() };
        }
    }
}

impl<'a> Datagrams<'a> for ReplayEnd<'a> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let mut count = 0;
        let mut staged = self.staged.borrow_mut();
        LOG.with_borrow(|log| {
            QUEUE.with_borrow_mut(|queue| {
                for (slot, meta) in into.iter_mut().zip(meta.iter_mut()) {
                    let (posted, len) = if let Some(next) = staged.pop_front() {
                        next
                    } else {
                        let Some(&(at, len)) = queue.front() else {
                            break;
                        };
                        let from = super::arm8::ticks();
                        let flushed = super::arm8::NET_FLUSH_NS.get();
                        let Some(posted) = self.write(log, at, len) else {
                            break;
                        };
                        super::arm8::spent(&super::arm8::NET_COPY_NS, from);
                        super::arm8::NET_FLUSH_NS.set(flushed);
                        queue.pop_front();
                        (posted, len)
                    };
                    // SAFETY: the transport finished writing the posted buffer.
                    *slot = Some(unsafe { pool.received(posted, len) });
                    *meta = Received {
                        peer: Some(PeerId(0)),
                        truncated: false,
                    };
                    bump(&HANDED_BYTES, len as u64);
                    count += 1;
                }
            });
        });
        if super::arm13::on(0) {
            for lease in into[..count].iter().flatten() {
                hint_lines(lease.bytes(), 0, 4, false);
            }
        }
        bump(&HANDED, count as u64);
        Ok(count)
    }

    fn rx_ring(&self) -> u32 {
        0
    }

    fn reclaim(&mut self) {}

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        for datagram in batch {
            sent(datagram);
        }
        Ok(batch.len())
    }
}

pub(crate) fn reset() {
    for sum in [&SENT_BYTES, &HANDED_BYTES, &API_TICKS, &API_CALLS, &STAGE_TICKS] {
        sum.set(0);
    }
}

thread_local! {
    pub(crate) static API_TICKS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static API_CALLS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static AHEAD: Cell<usize> = const { Cell::new(0) };
    pub(crate) static LIMIT: Cell<usize> = const { Cell::new(0) };
    pub(crate) static NEXTEND42: Cell<usize> = const { Cell::new(0) };
    pub(crate) static NEXT42: Cell<usize> = const { Cell::new(0) };
    pub(crate) static PAIRS42: Cell<u64> = const { Cell::new(0) };
    pub(crate) static AHEADS42: Cell<u64> = const { Cell::new(0) };
}

/// Times one call of the application into the client.
#[inline(always)]
pub(crate) fn api<R>(call: impl FnOnce() -> R) -> R {
    let from = super::arm8::ticks();
    let result = call();
    API_TICKS.set(API_TICKS.get() + (super::arm8::ticks() - from));
    API_CALLS.set(API_CALLS.get() + 1);
    result
}

#[inline(always)]
fn pld(address: usize, far: bool) {
    // SAFETY: a prefetch reads and writes nothing and cannot fault.
    unsafe {
        if far {
            core::arch::asm!("prfm pldl2keep, [{0}]", in(reg) address, options(nostack, preserves_flags, readonly));
        } else {
            core::arch::asm!("prfm pldl1keep, [{0}]", in(reg) address, options(nostack, preserves_flags, readonly));
        }
    }
}

/// Hints up to a count of lines of the bytes from an offset on.
#[inline]
pub(crate) fn hint_lines(bytes: &[u8], from: usize, lines: usize, far: bool) {
    if from >= bytes.len() {
        return;
    }
    let start = bytes.as_ptr().addr() + from;
    let end = bytes.as_ptr().addr() + bytes.len();
    let mut at = start & !63;
    let mut left = lines;
    while at < end && left > 0 {
        pld(at, far);
        at += 64;
        left -= 1;
    }
}

/// Hints the body of each received datagram, for the switches of the body hints.
#[inline]
pub(crate) fn hint_bodies(leases: &[Option<PacketLease<'_>>]) {
    let lines = if super::arm13::on(2) { 16 } else { usize::MAX };
    let far = super::arm13::on(4);
    for lease in leases.iter().flatten() {
        hint_lines(lease.bytes(), super::datagram::HEADER_LEN, lines, far);
    }
}

/// Hints every line of each received datagram for the second-level cache at a steady pace, one division a
/// line, for switch 10.
#[inline(never)]
pub(crate) fn hint_paced(leases: &[Option<PacketLease<'_>>]) {
    let group = std::hint::black_box(1_usize << 40);
    let mut issued = 1_usize << 41;
    let mut spin = 0_usize;
    for lease in leases.iter().flatten() {
        let bytes = lease.bytes();
        let mut at = bytes.as_ptr().addr() & !63;
        let end = bytes.as_ptr().addr() + bytes.len();
        while at < end {
            pld(at, true);
            at += 64;
            issued += 1;
            spin += issued % group;
        }
    }
    std::hint::black_box(spin);
}

thread_local! {
    static FAR_RANGES: Cell<[(usize, usize); 16]> = const { Cell::new([(0, 0); 16]) };
    static FAR_COUNT: Cell<usize> = const { Cell::new(0) };
    static FAR_AT: Cell<usize> = const { Cell::new(0) };
    static FAR_LINE: Cell<usize> = const { Cell::new(0) };
    /// Lines hinted at a batch's top, ahead of each verification and ahead of each body checksum.
    pub(crate) static FAR_BUDGET: Cell<[usize; 3]> = const { Cell::new([96, 48, 64]) };
}

/// Begins a batch's stream of second-level hints over every line of its datagrams, for switch 11.
pub(crate) fn far_begin(leases: &[Option<PacketLease<'_>>]) {
    let mut ranges = [(0, 0); 16];
    let mut count = 0;
    for lease in leases.iter().flatten().take(16) {
        let bytes = lease.bytes();
        let start = bytes.as_ptr().addr();
        ranges[count] = (start & !63, start + bytes.len());
        count += 1;
    }
    FAR_RANGES.set(ranges);
    FAR_COUNT.set(count);
    FAR_AT.set(0);
    FAR_LINE.set(ranges[0].0);
    far_more(0);
}

/// Hints the stream's next lines, as many as the budget of the call's place.
#[inline]
pub(crate) fn far_more(place: usize) {
    let (ranges, count) = (FAR_RANGES.get(), FAR_COUNT.get());
    let (mut at, mut line) = (FAR_AT.get(), FAR_LINE.get());
    let mut left = FAR_BUDGET.get()[place];
    while at < count && left > 0 {
        if line >= ranges[at].1 {
            at += 1;
            if at < count {
                line = ranges[at].0;
            }
            continue;
        }
        pld(line, true);
        line += 64;
        left -= 1;
    }
    FAR_AT.set(at);
    FAR_LINE.set(line);
}
