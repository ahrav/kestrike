//! Research arm of bet 22 of the outside seat outside-explore-hit-ns; kept on no branch.
//!
//! A record of the pair's datagrams and its replay into an owner with no client beside it, and three doses of
//! foreign work ahead of an owner poll: straight-line code, branches, and a walk over data.
//!
//! The log is a run of events, each 13 bytes of head (kind, turn, value) and a body by kind: a datagram toward
//! the owner carries its bytes, a datagram toward the client its 64-bit hash.

use std::cell::{Cell, RefCell};

use super::datagram::Outgoing;

pub(crate) const OFF: u8 = 0;
pub(crate) const RECORD: u8 = 1;
pub(crate) const REPLAY: u8 = 2;
pub(crate) const VERIFY: u8 = 3;
pub(crate) const CLIENT: u8 = 4;

/// A datagram the owner sent: turn, length, then its hash.
pub(crate) const TO_CLIENT: u8 = 0;
/// A datagram the client sent: turn, length, then its bytes.
pub(crate) const TO_OWNER: u8 = 1;
/// One datagram delivered to the client at this turn.
pub(crate) const DELIVERED: u8 = 2;
/// The harness dropped every datagram in flight toward the client.
pub(crate) const CLEARED: u8 = 3;
/// A pass begins at this turn; the value is the pass.
pub(crate) const PASS_START: u8 = 4;
/// A pass ended before this turn; the value is its GETs.
pub(crate) const PASS_END: u8 = 5;

const HEAD: usize = 13;

thread_local! {
    pub(crate) static MODE: Cell<u8> = const { Cell::new(OFF) };
    static LOG: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static CURSOR: Cell<usize> = const { Cell::new(0) };
    pub(crate) static MATCHED: Cell<u64> = const { Cell::new(0) };
    pub(crate) static MISMATCHED: Cell<u64> = const { Cell::new(0) };
    /// Datagrams and bytes pushed toward the client, counted in every mode.
    pub(crate) static SENT: Cell<u64> = const { Cell::new(0) };
    pub(crate) static SENT_BYTES: Cell<u64> = const { Cell::new(0) };
    static DOSED: Cell<bool> = const { Cell::new(false) };
    static DOSE_CODE: Cell<usize> = const { Cell::new(0) };
    static DOSE_BRANCH: Cell<usize> = const { Cell::new(0) };
    static DOSE_DATA: Cell<usize> = const { Cell::new(0) };
    static DATA: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    pub(crate) static DOSE_TICKS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static DOSE_SUM: Cell<u64> = const { Cell::new(0) };
}

fn put(log: &mut Vec<u8>, kind: u8, turn: u64, value: u32) {
    log.push(kind);
    log.extend_from_slice(&turn.to_le_bytes());
    log.extend_from_slice(&value.to_le_bytes());
}

/// Appends a bodiless event while recording.
#[inline]
pub(crate) fn event(kind: u8, turn: u64, value: u32) {
    if MODE.get() == RECORD {
        LOG.with_borrow_mut(|log| put(log, kind, turn, value));
    }
}

fn hash(datagram: &Outgoing<'_, '_>) -> u64 {
    let mut state = 0xcbf2_9ce4_8422_2325_u64;
    let mut eat = |bytes: &[u8]| {
        for byte in bytes {
            state = (state ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    eat(datagram.header);
    for piece in &datagram.payload {
        eat(piece.bytes());
    }
    state
}

/// The link's hook at every accepted send toward end `to` (0 is the client's end).
#[inline]
pub(crate) fn pushed(to: usize, turn: u64, datagram: &Outgoing<'_, '_>) {
    if to == 1 {
        super::arm26::CLIENT_MOVED.set(super::arm26::CLIENT_MOVED.get() + 1);
    }
    if to == 0 {
        SENT.set(SENT.get() + 1);
        SENT_BYTES.set(SENT_BYTES.get() + datagram.len() as u64);
    }
    let mode = MODE.get();
    if mode == CLIENT {
        if to == 1 {
            super::arm23::sent(datagram);
        }
        return;
    }
    if mode == RECORD || mode == VERIFY {
        pushed_slow(mode, to, turn, datagram);
    }
}

#[cold]
#[inline(never)]
fn pushed_slow(mode: u8, to: usize, turn: u64, datagram: &Outgoing<'_, '_>) {
    let len = datagram.len() as u32;
    if mode == RECORD {
        LOG.with_borrow_mut(|log| {
            if to == 0 && super::arm23::FULL.get() {
                put(log, super::arm23::TO_CLIENT_BYTES, turn, len);
                log.extend_from_slice(datagram.header);
                for piece in &datagram.payload {
                    log.extend_from_slice(piece.bytes());
                }
            } else if to == 0 {
                put(log, TO_CLIENT, turn, len);
                log.extend_from_slice(&hash(datagram).to_le_bytes());
            } else {
                put(log, TO_OWNER, turn, len);
                log.extend_from_slice(datagram.header);
                for piece in &datagram.payload {
                    log.extend_from_slice(piece.bytes());
                }
            }
        });
        return;
    }
    if to != 0 {
        return;
    }
    let same = LOG.with_borrow(|log| {
        let at = CURSOR.get();
        if at + HEAD + 8 > log.len() || log[at] != TO_CLIENT {
            return false;
        }
        let recorded_turn = u64::from_le_bytes(log[at + 1..at + 9].try_into().unwrap());
        let recorded_len = u32::from_le_bytes(log[at + 9..at + 13].try_into().unwrap());
        let recorded_hash = u64::from_le_bytes(log[at + 13..at + 21].try_into().unwrap());
        CURSOR.set(at + HEAD + 8);
        recorded_turn == turn && recorded_len == len && recorded_hash == hash(datagram)
    });
    if same {
        MATCHED.set(MATCHED.get() + 1);
    } else {
        MISMATCHED.set(MISMATCHED.get() + 1);
    }
}

/// Takes the recorded log out, for the record's file.
pub(crate) fn take() -> Vec<u8> {
    LOG.with_borrow_mut(std::mem::take)
}

/// Loads a recorded log for a replay.
pub(crate) fn load(log: Vec<u8>) {
    LOG.set(log);
    CURSOR.set(0);
}

/// The event at the cursor: kind, turn, value.
#[inline]
pub(crate) fn peek() -> Option<(u8, u64, u32)> {
    LOG.with_borrow(|log| {
        let at = CURSOR.get();
        (at + HEAD <= log.len()).then(|| {
            (
                log[at],
                u64::from_le_bytes(log[at + 1..at + 9].try_into().unwrap()),
                u32::from_le_bytes(log[at + 9..at + 13].try_into().unwrap()),
            )
        })
    })
}

/// Steps the cursor over the event at it.
#[inline]
pub(crate) fn skip(kind: u8, value: u32) {
    let body = match kind {
        TO_OWNER => value as usize,
        TO_CLIENT => 8,
        _ => 0,
    };
    CURSOR.set(CURSOR.get() + HEAD + body);
}

/// The bytes of the datagram toward the owner at the cursor.
#[inline]
pub(crate) fn with_body<R>(len: u32, run: impl FnOnce(&[u8]) -> R) -> R {
    LOG.with_borrow(|log| {
        let at = CURSOR.get() + HEAD;
        run(&log[at..at + len as usize])
    })
}

// The doses. Four sleds in a section of their own, each entered its dose's size ahead of its end, so a dose of K
// bytes runs K bytes of that sled once: straight-line instructions that touch no memory (4 MiB); units of one
// conditional branch, taken at every other unit, and one taken branch (1 MiB); taken branches alone (1 MiB);
// conditional branches alone, taken at every other unit (1 MiB).
core::arch::global_asm!(
    ".pushsection .arm22sled,\"ax\",%progbits",
    ".balign 64",
    ".rept 131072",
    "add x9, x9, #1",
    "add x10, x10, #1",
    "add x11, x11, #1",
    "add x12, x12, #1",
    "add x13, x13, #1",
    "add x14, x14, #1",
    "add x15, x15, #1",
    "add x9, x9, #1",
    ".endr",
    ".globl kestrike_arm22_sled_end",
    "kestrike_arm22_sled_end:",
    "ret",
    ".balign 64",
    ".rept 65536",
    "add x0, x0, #1",
    "tbz x0, #0, 1f",
    "add x1, x1, #1",
    "1: b 2f",
    "2:",
    ".endr",
    ".globl kestrike_arm22_branch_end",
    "kestrike_arm22_branch_end:",
    "ret",
    ".balign 64",
    ".rept 262144",
    "b 1f",
    "1:",
    ".endr",
    ".globl kestrike_arm22_taken_end",
    "kestrike_arm22_taken_end:",
    "ret",
    ".balign 64",
    ".rept 65536",
    "add x0, x0, #1",
    "tbz x0, #0, 1f",
    "add x1, x1, #1",
    "add x2, x2, #1",
    "1:",
    ".endr",
    ".globl kestrike_arm22_cond_end",
    "kestrike_arm22_cond_end:",
    "ret",
    ".balign 64",
    ".rept 131072",
    "add x9, x9, #1",
    "add x10, x10, #1",
    "add x11, x11, #1",
    "add x12, x12, #1",
    "add x13, x13, #1",
    "add x14, x14, #1",
    "add x15, x15, #1",
    "b 1f",
    "1:",
    ".endr",
    ".globl kestrike_arm22_sparse_end",
    "kestrike_arm22_sparse_end:",
    "ret",
    ".popsection",
);

unsafe extern "C" {
    static kestrike_arm22_sled_end: u8;
    static kestrike_arm22_branch_end: u8;
    static kestrike_arm22_taken_end: u8;
    static kestrike_arm22_cond_end: u8;
    static kestrike_arm22_sparse_end: u8;
}

const SLED_BYTES: usize = 131_072 * 32;
const BRANCH_BYTES: usize = 65_536 * 16;

thread_local! {
    static DOSE_TAKEN: Cell<usize> = const { Cell::new(0) };
    static DOSE_COND: Cell<usize> = const { Cell::new(0) };
    static DOSE_SPARSE: Cell<usize> = const { Cell::new(0) };
    /// Real work of the tree run at each dose, set by the harness.
    static WORLD: Cell<Option<fn()>> = const { Cell::new(None) };
    /// Requests of a second world run at each dose, set by the harness.
    static NEIGHBOUR: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    /// Owner polls since the last dose, and the ticks and the count of the owner polls at each such distance.
    static SINCE: Cell<usize> = const { Cell::new(0) };
    static CURVE: RefCell<[(u64, u64); 64]> = const { RefCell::new([(0, 0); 64]) };
    static DOSE_EVERY: Cell<u64> = const { Cell::new(1) };
    static DOSE_POLLS: Cell<u64> = const { Cell::new(0) };
}

/// Sets the doses in bytes: straight-line code, branch units, data, taken branches, conditional branches; and
/// the count of owner polls from one dose to the next (zero reads as one).
pub(crate) fn set_dose(doses: &[usize]) {
    let at = |n: usize| doses.get(n).copied().unwrap_or(0);
    let (code, branch, data, taken, cond) = (at(0), at(1), at(2), at(3), at(4));
    assert!(code <= SLED_BYTES && branch <= BRANCH_BYTES && taken <= BRANCH_BYTES && cond <= BRANCH_BYTES);
    DOSE_CODE.set(code & !31);
    DOSE_BRANCH.set(branch & !15);
    DOSE_DATA.set(data);
    DOSE_TAKEN.set(taken & !3);
    DOSE_COND.set(cond & !15);
    assert!(at(6) <= SLED_BYTES);
    DOSE_SPARSE.set(at(6) & !31);
    DOSE_EVERY.set((at(5) as u64 >> 10).max(1));
    DATA.set(vec![1; data]);
    DOSED.set(code | branch | data | taken | cond | at(6) | at(7) != 0);
}

/// Runs the doses, ahead of an owner poll.
#[inline]
pub(crate) fn pollute() {
    if DOSED.get() {
        let polls = DOSE_POLLS.get() + 1;
        DOSE_POLLS.set(polls);
        if polls % DOSE_EVERY.get() == 0 {
            dose();
            SINCE.set(0);
        }
    }
}

#[cold]
#[inline(never)]
fn dose() {
    let from = super::arm8::ticks();
    let code = DOSE_CODE.get();
    if code != 0 {
        let end = (&raw const kestrike_arm22_sled_end).addr();
        // SAFETY: the address lies `code` bytes ahead of the sled's `ret`, on an instruction boundary of the
        // sled, whose instructions write the caller-saved registers x9 to x15 alone.
        let enter: extern "C" fn() = unsafe { std::mem::transmute(end - code) };
        enter();
    }
    let sparse = DOSE_SPARSE.get();
    if sparse != 0 {
        let end = (&raw const kestrike_arm22_sparse_end).addr();
        // SAFETY: the address lies on a unit boundary of the sparse sled, whose instructions write the
        // caller-saved registers x9 to x15 alone and branch inside the sled.
        let enter: extern "C" fn() = unsafe { std::mem::transmute(end - sparse) };
        enter();
    }
    let state = DOSE_SUM
        .get()
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    DOSE_SUM.set(state);
    for (bytes, end) in [
        (DOSE_BRANCH.get(), (&raw const kestrike_arm22_branch_end).addr()),
        (DOSE_TAKEN.get(), (&raw const kestrike_arm22_taken_end).addr()),
        (DOSE_COND.get(), (&raw const kestrike_arm22_cond_end).addr()),
    ] {
        if bytes != 0 {
            // SAFETY: the address lies on a unit boundary of a branch sled, whose instructions write x0 to x2
            // alone and branch inside the sled.
            let enter: extern "C" fn(u64, u64, u64) -> u64 = unsafe { std::mem::transmute(end - bytes) };
            std::hint::black_box(enter(state >> 33, 0, 0));
        }
    }
    if let Some(run) = WORLD.get() {
        run();
    }
    NEIGHBOUR.with_borrow_mut(|slot| {
        if let Some(run) = slot.as_mut() {
            let mode = MODE.replace(OFF);
            DOSED.set(false);
            run();
            DOSED.set(true);
            MODE.set(mode);
        }
    });
    let data = DOSE_DATA.get();
    if data != 0 {
        DATA.with_borrow(|bytes| {
            let (mut sum, mut at) = (0_u64, 0);
            while at < data {
                sum += u64::from(bytes[at]);
                at += 64;
            }
            std::hint::black_box(sum);
        });
    }
    DOSE_TICKS.set(DOSE_TICKS.get() + (super::arm8::ticks() - from));
}

thread_local! {
    /// Whose code runs: 1 inside the owner's start and polls, 0 elsewhere.
    pub(crate) static ACTOR: Cell<u8> = const { Cell::new(0) };
    static DRAWS: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
}

/// A 16-byte draw in the operating system's place: the actor and the count of that actor's draws, so a record
/// and its replay give an owner the same nonces whatever the other end draws.
pub(crate) fn fixed_entropy(bytes: &mut [u8; 16]) {
    let actor = ACTOR.get() as usize & 1;
    let count = DRAWS.with(|draws| draws[actor].replace(draws[actor].get() + 1));
    bytes[..8].copy_from_slice(&(0x6b65_7374_7269_6b00_u64 | actor as u64 + 1).to_le_bytes());
    bytes[8..].copy_from_slice(&(count + 1).to_le_bytes());
}

/// Adds one owner poll of `ticks` to the curve at its distance from the last dose.
#[inline]
pub(crate) fn polled(ticks: u64) {
    if DOSED.get() {
        let since = SINCE.get();
        CURVE.with_borrow_mut(|curve| {
            let slot = &mut curve[since.min(63)];
            slot.0 += ticks;
            slot.1 += 1;
        });
        SINCE.set(since + 1);
    }
}

/// The curve as text, `distance:mean_ticks:polls` for each distance that holds a poll, and zeroes it.
pub(crate) fn curve() -> String {
    CURVE.with_borrow_mut(|curve| {
        let text = curve
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.1 != 0)
            .map(|(at, slot)| format!("{at}:{:.1}:{}", slot.0 as f64 / slot.1 as f64, slot.1))
            .collect::<Vec<_>>()
            .join(",");
        *curve = [(0, 0); 64];
        text
    })
}

/// Sets real work of the tree to run at each dose.
pub(crate) fn set_world(run: fn()) {
    WORLD.set(Some(run));
}

/// Sets the requests of a second world to run at each dose.
pub(crate) fn set_neighbour(run: Box<dyn FnMut()>) {
    NEIGHBOUR.set(Some(run));
}

pub(crate) fn draws(actor: usize) -> u64 {
    DRAWS.with(|draws| draws[actor].get())
}

pub(crate) fn set_draws(actor: usize, count: u64) {
    DRAWS.with(|draws| draws[actor].set(count));
}

/// Appends an event while recording, whatever its kind.
pub(crate) fn mark(kind: u8, turn: u64, value: u32) {
    LOG.with_borrow_mut(|log| put(log, kind, turn, value));
}
