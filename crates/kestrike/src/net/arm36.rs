//! Research of bet 36 of the outside seat outside-explore-hit-ns; kept on no branch.
//!
//! The attach shape of the pair's fixture as a run-time value. `SHAPE36` unset or `fix` leaves the fixture as
//! the tree builds it (4 read operations, 4 read commands, buffers of 16,384 bytes, a table of 8). `ebs` takes
//! every member from `AttachShape::EBS` and holds the built parts to `AttachShape::admit`. `O:C:B:D` sets the
//! read operations, the read commands, both buffer lengths and the table depth by hand, for the points between.

use std::cell::Cell;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Shape36 {
    pub(crate) ops: u32,
    pub(crate) commands: u32,
    pub(crate) buffer: u32,
    pub(crate) depth: u16,
    /// Whether the members come from `AttachShape::EBS`, so that the attach checks its admission.
    pub(crate) ebs: bool,
    /// Whether `SHAPE36` names a shape other than the fixture's.
    pub(crate) set: bool,
}

pub(crate) fn shape() -> Shape36 {
    let fixture = Shape36 {
        ops: 4,
        commands: 4,
        buffer: 16_384,
        depth: 8,
        ebs: false,
        set: false,
    };
    let Ok(text) = std::env::var("SHAPE36") else {
        return fixture;
    };
    if text.is_empty() || text == "fix" {
        return fixture;
    }
    if text == "ebs" {
        let ebs = crate::storage::AttachShape::EBS;
        return Shape36 {
            ops: ebs.read_ops,
            commands: ebs.read_commands,
            buffer: ebs.buffer_bytes,
            depth: ebs.table_depth,
            ebs: true,
            set: true,
        };
    }
    let parts: Vec<u32> = text
        .split(':')
        .map(|part| part.parse().expect("SHAPE36=O:C:B:D"))
        .collect();
    assert_eq!(parts.len(), 4, "SHAPE36=O:C:B:D");
    Shape36 {
        ops: parts[0],
        commands: parts[1],
        buffer: parts[2],
        depth: parts[3] as u16,
        ebs: false,
        set: true,
    }
}

thread_local! {
    /// Read commands the simulated disk accepted, and the owner's datagrams, at the pass's start.
    pub(crate) static READS0: Cell<u64> = const { Cell::new(0) };
    pub(crate) static RECEIVED0: Cell<u64> = const { Cell::new(0) };
    pub(crate) static SENT0: Cell<u64> = const { Cell::new(0) };
}

fn number(name: &str, default: u32) -> u32 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

/// `WINDOW36`: the window cap of both ends and the client's fetch window, in fragments; the fixture's is 4.
pub(crate) fn window() -> u32 {
    number("WINDOW36", 4)
}

/// `BATCH36`: the datagrams an end receives and sends in one poll; the fixture's is 8.
pub(crate) fn batch() -> u32 {
    number("BATCH36", 8)
}

/// Whether a value of this bet departs from the fixture's.
pub(crate) fn departs() -> bool {
    shape().set || window() != 4 || batch() != 8
}

thread_local! {
    /// Polls of either end still to be traced; `TRACE36` sets the count at the start of the last pass.
    pub(crate) static TRACE: Cell<u32> = const { Cell::new(0) };
    static LAZY: Cell<u8> = const { Cell::new(2) };
}

/// `TRACE36`: the count of polls of both ends printed one a line from the start of the last pass.
pub(crate) fn trace_from_env() {
    TRACE.set(number("TRACE36", 0));
}

/// One line a traced poll: the end, the turn, the datagrams in and out and the poll's ticks.
pub(crate) fn traced(end: &str, turn: u64, received: u64, sent: u64, ticks: u64) {
    let left = TRACE.get();
    if left != 0 {
        TRACE.set(left - 1);
        println!("PAIRPROF36T {end} turn={turn} in={received} out={sent} ticks={ticks}");
    }
}

/// `VALIDATE36`: the bytes of arrived reads one tick folds; the fixture's and the soak's is 1 MiB.
pub(crate) fn validate_bytes(fixture: usize) -> usize {
    number("VALIDATE36", fixture as u32) as usize
}

/// `LAZY36=1`: the owner caches no fragment digest at a chunk's delivery, so each DATA frame's digest is
/// computed in the send round that tags it.
#[inline]
pub(crate) fn lazy() -> bool {
    if LAZY.get() == 2 {
        LAZY.set(u8::from(number("LAZY36", 0) == 1));
    }
    LAZY.get() == 1
}

thread_local! {
    static ACK_EVERY: Cell<u32> = const { Cell::new(u32::MAX) };
}

fn ack_every() -> u32 {
    if ACK_EVERY.get() == u32::MAX {
        ACK_EVERY.set(number("ACKEVERY36", 0));
    }
    ACK_EVERY.get()
}

/// `ACKEVERY36=N`, a research rule for the count alone: the client queues a receipt ACK once its base stands N
/// fragments above the base of the last ACK it sent, or holds the manifest's last fragment. 0 is the tree's rule,
/// an ACK at every move of the base.
#[inline]
pub(crate) fn receipt_ack(base: u32, acked_base: u32, count: u32) -> bool {
    let every = ack_every();
    every == 0 || base >= count || base - acked_base >= every
}

/// Under `ACKEVERY36`, an ACK for a raised grant alone is queued only while the advertised grant lies below the
/// manifest's fragment count; the tree queues it whatever the count.
#[inline]
pub(crate) fn grant_ack(advertised: u32, count: u32) -> bool {
    ack_every() == 0 || advertised < count
}

/// `CBATCH36`: the datagrams the client takes and sends in one poll; `BATCH36` where unset.
pub(crate) fn client_batch() -> u32 {
    number("CBATCH36", batch())
}

thread_local! {
    static START_ACK: Cell<u8> = const { Cell::new(2) };
}

/// `STARTACK36=0`, a research rule for the count alone: START queues no ACK of its own, so the first ACK of a
/// GET is the one its first receipts queue. 1, the default, is the tree's rule.
#[inline]
pub(crate) fn start_ack() -> bool {
    if START_ACK.get() == 2 {
        START_ACK.set(u8::from(number("STARTACK36", 1) == 1));
    }
    START_ACK.get() == 1
}
