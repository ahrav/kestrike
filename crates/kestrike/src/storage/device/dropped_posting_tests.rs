//! A receive posting that ends by a drop and one that ends by an unpost.
//!
//! `RxPosted::unpost` returns a posted buffer to the free stack once
//! the device stopped writing it; dropping the `RxPosted` leaves the buffer posted for good, so the arena
//! stays unreleasable.
//!
//! Both tests run the same steps on a heap-backed arena of `COUNT` packet receive buffers and differ only in
//! how the posting ends. One buffer is acquired and dropped twice, which names the buffer the next post takes
//! (the most recently freed) and measures what one return adds to its incarnation. The buffer is then
//! posted, the posting ends, every free buffer is acquired, one more acquire and one more post are tried,
//! the acquired buffers are dropped and the arena is released.
//!
//! - `a_dropped_posting_leaves_its_buffer_posted_for_good`: the `RxPosted` is dropped. The pool still counts
//!   the buffer posted and not free, the free stack lacks it, the later acquires return every other buffer
//!   and never this one, a further acquire and a further post refuse, and the release refuses with one
//!   buffer held.
//! - `an_unposted_posting_returns_its_buffer_as_a_new_incarnation`: the counterpart ends the posting with
//!   `unsafe RxPosted::unpost`, which is sound here because no device received the buffer's address. The
//!   buffer is free again on top of the stack, the next acquire returns it one incarnation past the one it
//!   was posted at, and the release succeeds.
//!
//! Each test computes what it saw into a value, lets the arena go, then asserts.

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::{BufferArena, BufferConfig, PoolExhausted, PoolKind, PoolSpec};

const RECEIVE: PoolKind = PoolKind::PacketReceive;

/// Receive buffers in the arena's pool.
const COUNT: u32 = 4;

/// A heap-backed arena of `COUNT` 16 KiB packet receive buffers.
fn arena() -> BufferArena<TestPlatform> {
    let pools = [PoolSpec {
        kind: RECEIVE,
        count: COUNT,
        buffer_len: 16384,
    }];
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    }
    .validate()
    .unwrap();
    BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .unwrap()
}

/// How the posting ends.
#[derive(Debug, Clone, Copy)]
enum End {
    Dropped,
    Unposted,
}

/// The pool's free count, its posted count and its free stack, bottom first.
type Custody = (u32, u32, Vec<u32>);

/// What one run of the steps showed.
#[derive(Debug)]
struct Seen {
    /// The index of the buffer the two warm-up acquires returned, with its incarnation at each.
    warmed: [(u32, u64); 2],
    /// The pool with the posting live.
    posted: Custody,
    /// The pool after the posting ended.
    ended: Custody,
    /// The index and incarnation of every buffer the later acquires returned, in order, until one refused.
    taken: Vec<(u32, u64)>,
    /// What the acquire after those returned, as its refusal.
    acquire_refused: Option<PoolExhausted>,
    /// What a post with every free buffer acquired returned, as its refusal.
    post_refused: Option<PoolExhausted>,
    /// The receive buffers the refused release counted held; `None` when the arena released.
    held_at_release: Option<u32>,
}

#[unit_fixture]
fn custody(arena: &BufferArena<TestPlatform>) -> Custody {
    let report = arena.report(RECEIVE);
    (
        report.free,
        report.posted,
        arena.pools().free_stack(RECEIVE),
    )
}

#[unit_fixture]
/// Runs the steps with the posting ended as `end` names.
fn posting_ended(end: End) -> Seen {
    let arena = arena();
    let warmed = [(); 2].map(|()| arena.acquire(RECEIVE).unwrap().identity());
    let posting = arena.post(RECEIVE).unwrap();
    let posted = custody(&arena);
    match end {
        // A posting has no destructor: it ends here with no unpost.
        End::Dropped => {}
        // SAFETY: no device received the buffer's address.
        End::Unposted => unsafe { posting.unpost() },
    }
    let ended = custody(&arena);
    let mut buffers = Vec::new();
    let mut acquire_refused = None;
    // One acquire more than the pool holds buffers, so the loop ends whatever the pool returns.
    for _ in 0..=COUNT {
        match arena.acquire(RECEIVE) {
            Ok(buffer) => buffers.push(buffer),
            Err(refusal) => {
                acquire_refused = Some(refusal);
                break;
            }
        }
    }
    let taken = buffers.iter().map(|buffer| buffer.identity()).collect();
    let post_refused = match arena.post(RECEIVE) {
        Ok(extra) => {
            // SAFETY: no device received the buffer's address.
            unsafe { extra.unpost() };
            None
        }
        Err(refusal) => Some(refusal),
    };
    drop(buffers);
    let held_at_release = arena.release().err().map(|blocked| {
        let held = blocked.held.iter().find(|(kind, _)| *kind == RECEIVE);
        held.map_or(0, |&(_, count)| count)
    });
    Seen {
        warmed,
        posted,
        ended,
        taken,
        acquire_refused,
        post_refused,
        held_at_release,
    }
}

#[unit_fixture]
/// The premises both tests share: the two warm-up acquires returned one buffer, a return apart, and the
/// post took that buffer off the free stack and the pool counted it posted. Returns the buffer's index, its
/// incarnation at the second warm-up acquire and what one return added to it.
fn the_post_took_the_warmed_buffer(seen: &Seen) -> (u32, u64, u64) {
    let [(first, before), (index, after)] = seen.warmed;
    assert_eq!(
        first, index,
        "premise: an acquire returns the most recently freed buffer: {seen:?}"
    );
    assert!(
        after > before,
        "premise: a return to the free stack starts a new incarnation: {seen:?}"
    );
    let (free, posted, stack) = &seen.posted;
    assert_eq!(
        (*free, *posted),
        (COUNT - 1, 1),
        "premise: the live posting holds one buffer off the free stack, counted posted: {seen:?}"
    );
    assert!(
        !stack.contains(&index),
        "premise: the post took the most recently freed buffer: {seen:?}"
    );
    (index, after, after - before)
}

const EXHAUSTED: Option<PoolExhausted> = Some(PoolExhausted { kind: RECEIVE });

/// A dropped `RxPosted` leaves its buffer posted for good: the pool counts it posted and not free, no later
/// acquire or post returns it, and the arena's release refuses.
#[test]
fn a_dropped_posting_leaves_its_buffer_posted_for_good() {
    let seen = posting_ended(End::Dropped);
    let (index, _, _) = the_post_took_the_warmed_buffer(&seen);
    assert_eq!(
        seen.ended, seen.posted,
        "the drop leaves the buffer posted and off the free stack: {seen:?}"
    );
    assert_eq!(
        seen.taken.len(),
        (COUNT - 1) as usize,
        "the later acquires return every other buffer and no more: {seen:?}"
    );
    assert!(
        seen.taken.iter().all(|&(taken, _)| taken != index),
        "no later acquire returns the posted buffer: {seen:?}"
    );
    assert_eq!(
        (seen.acquire_refused, seen.post_refused),
        (EXHAUSTED, EXHAUSTED),
        "with every other buffer held, an acquire and a post refuse: {seen:?}"
    );
    assert_eq!(
        seen.held_at_release,
        Some(1),
        "the release refuses with the posted buffer held: {seen:?}"
    );
}

/// The counterpart: the same steps with the posting ended by `unsafe RxPosted::unpost`. The buffer returns to
/// the top of the free stack as a new incarnation, and the arena releases.
#[test]
fn an_unposted_posting_returns_its_buffer_as_a_new_incarnation() {
    let seen = posting_ended(End::Unposted);
    let (index, warmed_at, step) = the_post_took_the_warmed_buffer(&seen);
    let (free, posted, stack) = &seen.ended;
    assert_eq!(
        (*free, *posted, stack.last()),
        (COUNT, 0, Some(&index)),
        "the unpost returns the buffer to the top of the free stack: {seen:?}"
    );
    // The buffer was posted one return past its second warm-up acquire, and the unpost is one return more.
    assert_eq!(
        seen.taken.first(),
        Some(&(index, warmed_at + 2 * step)),
        "the next acquire returns the buffer one incarnation past the one it was posted at: {seen:?}"
    );
    assert_eq!(
        seen.taken.len(),
        COUNT as usize,
        "the later acquires return every buffer: {seen:?}"
    );
    assert_eq!(
        (seen.acquire_refused, seen.post_refused),
        (EXHAUSTED, EXHAUSTED),
        "with every buffer held, an acquire and a post refuse: {seen:?}"
    );
    assert_eq!(
        seen.held_at_release, None,
        "the arena releases once its buffers returned: {seen:?}"
    );
}
