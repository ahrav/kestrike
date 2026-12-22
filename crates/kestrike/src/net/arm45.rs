//! Switch 30 of `arm13` sets a byte limit of 8,384 for a datagram toward the client and switch 31 sets 8,973.
//! [`unpack`] splits a received datagram of several frames into one lease per frame.

use std::cell::Cell;

use super::datagram::{HEADER_LEN, Received};
use super::packet::{PacketLease, PacketPool, PacketUse};

/// The most frames [`unpack`] takes from one datagram.
pub(crate) const FRAMES: usize = 4;

/// Offset of a header's big-endian datagram body length.
const DATAGRAM_AT: usize = 112;

thread_local! {
    pub(crate) static JOINED: Cell<u64> = const { Cell::new(0) };
    pub(crate) static WIRE: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    pub(crate) static FRAMES_SENT: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    pub(crate) static SPLIT: Cell<u64> = const { Cell::new(0) };
    pub(crate) static COPIED: Cell<u64> = const { Cell::new(0) };
    pub(crate) static COPIED_BYTES: Cell<u64> = const { Cell::new(0) };
    pub(crate) static SPLIT_TICKS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static RAGGED: Cell<u64> = const { Cell::new(0) };
}

/// The byte limit of a datagram toward the client; 0 with neither switch set.
#[inline]
pub(crate) fn limit() -> usize {
    if super::arm13::on(31) {
        8_973
    } else if super::arm13::on(30) {
        8_384
    } else {
        0
    }
}

/// Counts one frame toward end `to`, and one datagram unless `joined`.
#[inline]
pub(crate) fn queued(to: usize, joined: bool) {
    FRAMES_SENT.with(|sent| sent[to & 1].set(sent[to & 1].get() + 1));
    if joined {
        JOINED.set(JOINED.get() + 1);
    } else {
        WIRE.with(|wire| wire[to & 1].set(wire[to & 1].get() + 1));
    }
}

/// The frame length the header at the start of `bytes` declares; `None` for fewer bytes than a header.
#[inline]
fn frame_len(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < HEADER_LEN {
        return None;
    }
    let field = [
        bytes[DATAGRAM_AT],
        bytes[DATAGRAM_AT + 1],
        bytes[DATAGRAM_AT + 2],
        bytes[DATAGRAM_AT + 3],
    ];
    Some(HEADER_LEN + u32::from_be_bytes(field) as usize)
}

/// Splits each datagram of several frames among the first `got` leases; see [`unpack_at`].
pub(crate) fn unpack<'p>(
    pool: &'p PacketPool<'_>,
    scratch: &mut [Option<PacketLease<'p>>],
    meta: &mut [Received],
    got: usize,
) -> usize {
    let mut total = got;
    let mut at = 0;
    while at < total {
        let before = total;
        total = unpack_at(pool, scratch, meta, at, total);
        at += 1 + (total - before);
    }
    total
}

/// Splits the datagram at `at` among the first `got` leases, when it holds several frames, into one lease
/// per frame, in wire order, moving the later leases up, and returns the lease count. The longest frame
/// keeps the received buffer; each other frame is copied into a control buffer of `pool`. `scratch` and
/// `meta` hold `FRAMES` places for each datagram.
pub(crate) fn unpack_at<'p>(
    pool: &'p PacketPool<'_>,
    scratch: &mut [Option<PacketLease<'p>>],
    meta: &mut [Received],
    at: usize,
    got: usize,
) -> usize {
    if limit() == 0 || at >= got {
        return got;
    }
    let total = got;
    let whole = match scratch[at].as_ref() {
        Some(lease) if !meta[at].truncated => lease.bytes().len(),
        _ => {
            return got;
        }
    };
    let first = scratch[at].as_ref().and_then(|lease| frame_len(lease.bytes()));
    if first.is_none_or(|first| first >= whole) {
        return got;
    }
    let from = super::arm8::ticks();
    let mut cuts = [(0_usize, 0_usize); FRAMES];
    let (mut frames, mut offset) = (0, 0);
    {
        let bytes = scratch[at].as_ref().map_or(&[][..], |lease| lease.bytes());
        while offset < whole && frames < FRAMES {
            let Some(len) = frame_len(&bytes[offset..]) else {
                break;
            };
            if offset + len > whole {
                break;
            }
            cuts[frames] = (offset, len);
            frames += 1;
            offset += len;
        }
    }
    if offset != whole || frames < 2 {
        RAGGED.set(RAGGED.get() + 1);
        return got;
    }
    let keep = (0..frames).max_by_key(|&frame| cuts[frame].1).unwrap_or(0);
    let mut place = total;
    while place > at + 1 {
        place -= 1;
        scratch[place + frames - 1] = scratch[place].take();
        meta[place + frames - 1] = meta[place];
    }
    let mut lease = scratch[at].take().expect("the packed datagram's lease");
    let received = meta[at];
    for frame in 0..frames {
        if frame == keep {
            continue;
        }
        let (start, len) = cuts[frame];
        let mut fresh = pool
            .acquire(PacketUse::Control)
            .expect("a free control buffer for a frame of a packed datagram");
        fresh.buffer_mut()[..len].copy_from_slice(&lease.bytes()[start..start + len]);
        fresh.set_len(len);
        scratch[at + frame] = Some(fresh);
        meta[at + frame] = received;
        COPIED.set(COPIED.get() + 1);
        COPIED_BYTES.set(COPIED_BYTES.get() + len as u64);
    }
    let (start, len) = cuts[keep];
    lease.keep(start..start + len);
    scratch[at + keep] = Some(lease);
    meta[at + keep] = received;
    SPLIT.set(SPLIT.get() + 1);
    SPLIT_TICKS.set(SPLIT_TICKS.get() + (super::arm8::ticks() - from));
    total + frames - 1
}

/// Formats the pass's counts and zeroes them.
pub(crate) fn take() -> String {
    let wire = WIRE.with(|wire| [wire[0].take(), wire[1].take()]);
    let sent = FRAMES_SENT.with(|sent| [sent[0].take(), sent[1].take()]);
    format!(
        "limit={} wire_to_client={} wire_to_owner={} frames_to_client={} frames_to_owner={} joined={} split={} copied={} copied_bytes={} split_ticks={} ragged={} enq_ticks={} lost_datagrams={} lost_frames={}",
        limit(),
        wire[0],
        wire[1],
        sent[0],
        sent[1],
        JOINED.take(),
        SPLIT.take(),
        COPIED.take(),
        COPIED_BYTES.take(),
        SPLIT_TICKS.take(),
        RAGGED.take(),
        ENQ_TICKS.take(),
        LOST_DATAGRAMS.take(),
        LOST_FRAMES.take(),
    )
}

thread_local! {
    /// The queue length toward the receiving end when the current send call began.
    pub(crate) static FIRST: Cell<usize> = const { Cell::new(0) };
}

thread_local! {
    /// For each frame of the current send call, the index of its datagram among the call's datagrams.
    static PLACES: [Cell<u8>; 32] = const { [const { Cell::new(0) }; 32] };
    static PLACED: Cell<usize> = const { Cell::new(0) };
}

/// Records that the call's next frame went into the call's datagram `index`.
#[inline]
pub(crate) fn placed(index: usize) {
    let frame = PLACED.get();
    if frame < 32 {
        PLACES.with(|places| places[frame].set(index.min(255) as u8));
    }
    PLACED.set(frame + 1);
}

/// The datagram index of frame `frame` of the last send call; `frame` itself past the recorded frames.
#[inline]
pub(crate) fn place(frame: usize) -> usize {
    if frame < PLACED.get().min(32) {
        PLACES.with(|places| usize::from(places[frame].get()))
    } else {
        frame
    }
}

thread_local! {
    /// The link's turn, plus one, in which `FIRST` was taken.
    pub(crate) static TURN: Cell<u64> = const { Cell::new(0) };
}

/// Starts a send call toward the client at the link's turn `now` with `queued` datagrams in the queue.
/// The turn's first call takes `queued` as `FIRST`, so a frame joins only datagrams of its own turn.
#[inline]
pub(crate) fn call(now: u64, queued: usize) {
    if TURN.get() != now + 1 {
        TURN.set(now + 1);
        FIRST.set(queued);
    }
    PLACED.set(0);
}

thread_local! {
    /// Counter ticks of the link's queueing toward the client, summed while [`timed`] holds.
    pub(crate) static ENQ_TICKS: Cell<u64> = const { Cell::new(0) };
}

/// Whether `ENQ45=1` is set.
#[inline]
pub(crate) fn timed() -> bool {
    static TIMED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TIMED.get_or_init(|| std::env::var("ENQ45").is_ok_and(|value| value == "1"))
}

thread_local! {
    static RANDOM: Cell<u64> = const { Cell::new(0) };
    /// Datagrams toward the client the loss draw took, and the frames lost with them.
    pub(crate) static LOST_DATAGRAMS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static LOST_FRAMES: Cell<u64> = const { Cell::new(0) };
}

/// `LOSS45`: the chance, in parts of 10,000, that a datagram toward the client is lost; 0 where unset.
#[inline]
pub(crate) fn loss() -> u64 {
    static LOSS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *LOSS.get_or_init(|| {
        std::env::var("LOSS45")
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
    })
}

/// Draws whether the datagram that starts now toward the client is lost.
#[inline]
pub(crate) fn lost() -> bool {
    let chance = loss();
    if chance == 0 {
        return false;
    }
    let mut state = RANDOM.get();
    if state == 0 {
        state = std::env::var("SEED45")
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0x9E37_79B9_7F4A_7C15_u64)
            | 1;
    }
    state ^= state << 13;
    state ^= state >> 7;
    state ^= state << 17;
    RANDOM.set(state);
    let hit = (state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) % 10_000 < chance;
    if hit {
        LOST_DATAGRAMS.set(LOST_DATAGRAMS.get() + 1);
    }
    hit
}

/// Counts one frame lost toward end `to`.
#[inline]
pub(crate) fn lost_frame(to: usize) {
    if to == 0 {
        LOST_FRAMES.set(LOST_FRAMES.get() + 1);
    }
}
