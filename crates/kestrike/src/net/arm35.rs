//! Bet 35's shadow port: the owner end of the simulated link hands each send, reclaim and receive to
//! DPDK's ENA driver on a function made of this process's memory, as the tree's `EnaPort` would.
//! Research code of the outside seat.

use std::sync::OnceLock;

use super::datagram::{Outgoing, Payload};

unsafe extern "C" {
    fn ena35_up(cpu: i64) -> i32;
    fn ena35_send(shape: *const u32, n: u32);
    fn ena35_reclaim();
    fn ena35_recv(expected: u32) -> u32;
    fn ena35_wire_to_owner(len: u32);
    fn ena35_wire_from_owner();
}

fn number(name: &str, fallback: i64) -> i64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(fallback)
}

static MODE: OnceLock<i64> = OnceLock::new();

/// `SHADOW35`: 0 no port; 1 each call reaches the driver; 2 the pools' traffic alone; 3 the port up and no call.
#[inline(always)]
pub(crate) fn mode() -> i64 {
    *MODE.get_or_init(|| {
        let mode = number("SHADOW35", 0);
        if mode != 0 {
            // SAFETY: the call takes a CPU number and brings up state of its own.
            let rc = unsafe { ena35_up(number("SHADOW35_CPU", 8)) };
            assert_eq!(rc, 0, "the shadow port's bring-up");
        }
        mode
    })
}

static SIDE: OnceLock<usize> = OnceLock::new();

/// The link end the port stands under: `SIDE35`, 1 the owner (the default), 0 the client.
#[inline(always)]
fn shadowed() -> usize {
    *SIDE.get_or_init(|| number("SIDE35", 1) as usize)
}
/// The Ethernet, IPv4 and UDP bytes ahead of a frame on a device.
const WIRE: usize = 42;
const BURST: usize = 32;

/// The most datagrams of one turn the port holds back under a byte limit.
const HELD: usize = 16;

thread_local! {
    /// The owner's datagrams of the current turn under a byte limit: three shape words each, the wire
    /// length, the retained pieces counted, and the count of datagrams.
    static SHAPES: [std::cell::Cell<u32>; 3 * HELD] = const { [const { std::cell::Cell::new(0) }; 3 * HELD] };
    static LENS: [std::cell::Cell<u32>; HELD] = const { [const { std::cell::Cell::new(0) }; HELD] };
    static USED: [std::cell::Cell<u8>; HELD] = const { [const { std::cell::Cell::new(0) }; HELD] };
    static COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A link end's send of `batch`, of which the link took `accepted`. Under a byte limit the owner's frames
/// wait for [`flush45`], so the frames the link joined into one datagram reach the port as one packet.
pub(crate) fn sent(side: usize, batch: &[Outgoing<'_, '_>], accepted: usize) {
    if mode() == 0 {
        return;
    }
    if side == 1 && super::arm45::limit() != 0 {
        for (frame, datagram) in batch[..accepted.min(BURST)].iter().enumerate() {
            let wire = super::arm45::place(frame).min(HELD - 1);
            COUNT.set(COUNT.get().max(wire + 1));
            let first = LENS.with(|lens| lens[wire].get()) == 0;
            let mut head = datagram.header.len() + if first { WIRE } else { 0 };
            for piece in &datagram.payload {
                match piece {
                    Payload::Inline(bytes) => head += bytes.len(),
                    Payload::Retained(_) => {
                        let len = piece.len();
                        let used = USED.with(|used| used[wire].get());
                        if len != 0 && used < 2 {
                            SHAPES.with(|shapes| shapes[3 * wire + 1 + usize::from(used)].set(len as u32));
                            USED.with(|slots| slots[wire].set(used + 1));
                        }
                    }
                }
            }
            SHAPES.with(|shapes| shapes[3 * wire].set(shapes[3 * wire].get() + head as u32));
            LENS.with(|lens| lens[wire].set(lens[wire].get() + (datagram.len() + if first { WIRE } else { 0 }) as u32));
        }
        return;
    }
    if side == shadowed() {
        let mut shape = [0u32; 3 * BURST];
        let n = accepted.min(BURST);
        for (slot, datagram) in shape.chunks_exact_mut(3).zip(&batch[..n]) {
            let mut head = WIRE + datagram.header.len();
            let mut at = 1;
            for piece in &datagram.payload {
                match piece {
                    Payload::Inline(bytes) => head += bytes.len(),
                    Payload::Retained(_) => {
                        let len = piece.len();
                        if len != 0 && at < 3 {
                            slot[at] = len as u32;
                            at += 1;
                        }
                    }
                }
            }
            slot[0] = head as u32;
        }
        // SAFETY: `shape` holds three words for each of the `n` datagrams.
        unsafe { ena35_send(shape.as_ptr(), n as u32) };
    } else {
        for datagram in &batch[..accepted] {
            // SAFETY: the call takes a length.
            unsafe { ena35_wire_to_owner((WIRE + datagram.len()) as u32) };
        }
    }
}

/// Hands the port the owner's held datagrams, one call a datagram, at the end of the owner's poll.
pub(crate) fn flush45() {
    let count = COUNT.take();
    if count == 0 {
        return;
    }
    for wire in 0..count {
        let shape = SHAPES.with(|shapes| {
            [shapes[3 * wire].take(), shapes[3 * wire + 1].take(), shapes[3 * wire + 2].take()]
        });
        let len = LENS.with(|lens| lens[wire].take());
        USED.with(|used| used[wire].set(0));
        if len == 0 {
            continue;
        }
        if shadowed() == 1 {
            // SAFETY: `shape` holds the three words of one datagram.
            unsafe { ena35_send(shape.as_ptr(), 1) };
        } else {
            // SAFETY: the call takes a length.
            unsafe { ena35_wire_to_owner(len) };
        }
    }
}

/// A link end's receive that delivered `count` datagrams.
pub(crate) fn received(side: usize, count: usize) {
    if mode() == 0 {
        return;
    }
    if side == shadowed() {
        // SAFETY: the call takes a count.
        unsafe { ena35_recv(count as u32) };
    } else {
        // SAFETY: the call takes nothing.
        unsafe { ena35_wire_from_owner() };
    }
}

/// A link end's reclaim.
pub(crate) fn reclaimed(side: usize) {
    if mode() == 0 {
        return;
    }
    if side == shadowed() {
        // SAFETY: the call takes nothing.
        unsafe { ena35_reclaim() };
    } else {
        // SAFETY: the call takes nothing.
        unsafe { ena35_wire_from_owner() };
    }
}
