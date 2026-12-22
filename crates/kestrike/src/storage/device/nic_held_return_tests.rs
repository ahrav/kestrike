//! A dropped buffer with device references, and the returns that free it.
//!
//! A `NicHold` names the buffer and incarnation it holds, which stays current while the
//! hold lives, so dropping it returns its reference; a raw return through `BufferArena::nic_return`
//! decrements only a matching incarnation, and a mismatched one is counted and changes nothing. A buffer
//! whose count is positive never reaches the free stack: its handle's drop leaves it `{NIC}` until the last
//! reference returns.
//!
//! The scenario: a heap-backed arena with four read buffers. One buffer takes two device references, both
//! detached to their raw identity, and its handle drops. A return that names another incarnation is made
//! while both references are live, and again while one is live. The first matching return must leave the
//! buffer NIC-held with one reference: no buffer more is free, the free stack does not hold it, and
//! acquiring every free buffer never yields it. Only the second matching return frees it, under the next
//! incarnation. A second test returns the first of two references while the handle still lives and drops
//! the handle after it: the buffer must stay NIC-held for the remaining reference. The counterpart takes one
//! reference and keeps it as a `NicHold`, whose drop is the last return and frees the buffer.
//!
//! The two-reference tests hold references only as raw identities and decide what they saw into values
//! that are asserted after the last return, so a wrong count shows as a failed comparison and not as a
//! panic in a destructor.

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::{BufferArena, BufferConfig, PoolKind, PoolSpec};

const READ: PoolKind = PoolKind::ReadResponse;

/// The census class of a free buffer and of a NIC-held buffer, as `Pools::census` orders them.
const FREE_CLASS: usize = 0;
const APPLICATION_CLASS: usize = 1;
const NIC_CLASS: usize = 5;

/// Buffers in the read pool.
const BUFFERS: u32 = 4;

/// Four 4 KiB read buffers, on heap memory.
fn arena() -> BufferArena<TestPlatform> {
    let pools = [PoolSpec {
        kind: READ,
        count: BUFFERS,
        buffer_len: 4096,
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

/// What the pool shows of one buffer and of itself at one point of a scenario.
#[derive(Debug, Clone, PartialEq, Eq)]
struct View {
    /// The report's free, application and NIC-held counts.
    free: u32,
    application: u32,
    nic_held: u32,
    /// Returns the pool counted as mismatched so far.
    mismatched: u64,
    /// The buffer's census class and incarnation, by its record.
    class: usize,
    incarnation: u64,
    /// The buffer's device reference count.
    references: u16,
    /// Whether the free stack holds the buffer's index.
    stacked: bool,
}

#[unit_fixture]
/// The view of buffer `index` of the read pool.
fn view(arena: &BufferArena<TestPlatform>, index: u32) -> View {
    let report = arena.report(READ);
    let pools = arena.pools();
    let (class, incarnation) = pools.snapshot(READ)[index as usize];
    let mut counts = Vec::new();
    pools.device_counts_into(READ, &mut counts);
    View {
        free: report.free,
        application: report.application,
        nic_held: report.nic_held,
        mismatched: report.mismatched,
        class,
        incarnation,
        references: counts[index as usize],
        stacked: pools.free_stack(READ).contains(&index),
    }
}

#[unit_fixture]
/// A view of a buffer that device references hold after its handle dropped.
fn nic_held(incarnation: u64, references: u16, mismatched: u64) -> View {
    View {
        free: BUFFERS - 1,
        application: 0,
        nic_held: 1,
        mismatched,
        class: NIC_CLASS,
        incarnation,
        references,
        stacked: false,
    }
}

#[unit_fixture]
/// A view of a buffer on the free stack with every other buffer free.
fn freed(incarnation: u64, mismatched: u64) -> View {
    View {
        free: BUFFERS,
        application: 0,
        nic_held: 0,
        mismatched,
        class: FREE_CLASS,
        incarnation,
        references: 0,
        stacked: true,
    }
}

#[unit_fixture]
/// Acquires every free read buffer and drops them all: how many the pool handed out, and whether one
/// of them lay at `offset`.
fn handed_out(arena: &BufferArena<TestPlatform>, offset: usize) -> (usize, bool) {
    let mut taken = Vec::new();
    while let Ok(buffer) = arena.acquire(READ) {
        taken.push(buffer);
    }
    (
        taken.len(),
        taken.iter().any(|buffer| buffer.offset() == offset),
    )
}

/// What the run of two references under a dropped handle saw, in order.
#[derive(Debug)]
struct Seen {
    /// The buffer's incarnation while its references were taken.
    incarnation: u64,
    /// After the handle's drop, both references live.
    held_twice: View,
    /// A return naming the next incarnation while two references live: its result and the view after.
    mismatch_at_two: (bool, View),
    /// The first matching return: its result and the view after.
    first_return: (bool, View),
    /// Every free buffer acquired after the first return: how many, and whether the held one was among them.
    handed_out_at_one: (usize, bool),
    /// The view once those buffers dropped.
    held_once: View,
    /// A return naming the next incarnation while one reference lives: its result and the view after.
    mismatch_at_one: (bool, View),
    /// The second matching return: its result and the view after.
    second_return: (bool, View),
    /// Whether the next acquire returned the buffer, and under which incarnation.
    reused: (bool, u64),
}

#[unit_fixture]
/// Two device references to one buffer whose handle drops, returned one at a time by raw identity, with a
/// return of another incarnation before each.
fn two_references_under_a_dropped_handle() -> Seen {
    let arena = arena();
    let buffer = arena.acquire(READ).unwrap();
    let (index, incarnation) = buffer.identity();
    let offset = buffer.offset();
    let source = buffer.source(0..4096).unwrap();
    let first = source.hold().unwrap().into_raw();
    let second = source.hold().unwrap().into_raw();
    assert_eq!(
        (first, second),
        ((READ, index, incarnation), (READ, index, incarnation)),
        "premise: both references name the handle's buffer and incarnation"
    );
    let under_handle = view(&arena, index);
    assert_eq!(
        (
            under_handle.class,
            under_handle.references,
            under_handle.application
        ),
        (APPLICATION_CLASS, 2, 1),
        "premise: the handle's buffer counts two device references"
    );
    drop(buffer);
    let held_twice = view(&arena, index);

    // SAFETY: no reference names this incarnation, which the buffer has not reached; the return is the
    // mismatched one the property speaks of.
    let mismatched = unsafe { arena.nic_return(READ, index, incarnation + 1) };
    let mismatch_at_two = (mismatched, view(&arena, index));

    // SAFETY: the first reference was detached with `into_raw` and returns once.
    let returned = unsafe { arena.nic_return(first.0, first.1, first.2) };
    let first_return = (returned, view(&arena, index));
    let handed_out_at_one = handed_out(&arena, offset);
    let held_once = view(&arena, index);

    // SAFETY: as for the mismatched return above.
    let mismatched = unsafe { arena.nic_return(READ, index, incarnation + 1) };
    let mismatch_at_one = (mismatched, view(&arena, index));

    // SAFETY: the second reference was detached with `into_raw` and returns once.
    let returned = unsafe { arena.nic_return(second.0, second.1, second.2) };
    let second_return = (returned, view(&arena, index));
    let reused = {
        let next = arena.acquire(READ).unwrap();
        (
            next.offset() == offset && next.identity().0 == index,
            next.identity().1,
        )
    };
    Seen {
        incarnation,
        held_twice,
        mismatch_at_two,
        first_return,
        handed_out_at_one,
        held_once,
        mismatch_at_one,
        second_return,
        reused,
    }
}

/// A buffer whose count is positive never reaches the free stack; a matching return subtracts one
/// reference, a mismatched one is counted and changes nothing, and only the last return frees the buffer.
#[test]
fn a_buffer_with_two_device_references_stays_off_the_free_stack_until_the_second_returns() {
    let seen = two_references_under_a_dropped_handle();
    let n = seen.incarnation;
    assert_eq!(
        seen.held_twice,
        nic_held(n, 2, 0),
        "the handle's drop leaves a buffer with device references `{{NIC}}`, off the free stack"
    );
    assert_eq!(
        seen.mismatch_at_two,
        (false, nic_held(n, 2, 1)),
        "a return naming another incarnation is counted and changes nothing while two references live"
    );
    assert_eq!(
        seen.first_return,
        (true, nic_held(n, 1, 1)),
        "a buffer whose count is positive never reaches the free stack: the first of two returns \
         subtracts one reference and leaves the buffer `{{NIC}}` under its incarnation"
    );
    assert_eq!(
        seen.handed_out_at_one,
        ((BUFFERS - 1) as usize, false),
        "no acquire hands out a buffer that a device reference still holds"
    );
    assert_eq!(
        seen.held_once,
        nic_held(n, 1, 1),
        "the buffer stays `{{NIC}}` with one reference while the other buffers come and go"
    );
    assert_eq!(
        seen.mismatch_at_one,
        (false, nic_held(n, 1, 2)),
        "a return naming another incarnation is counted and changes nothing while one reference lives"
    );
    assert_eq!(
        seen.second_return,
        (true, freed(n + 1, 2)),
        "the last matching return frees the buffer, under the next incarnation"
    );
    assert_eq!(
        seen.reused,
        (true, n + 1),
        "the freed buffer is handed out again as a new incarnation"
    );
}

/// What the run of a return under a live handle saw: the view after the first return, the view after
/// the handle's drop, how many buffers the pool then handed out and whether the held one was among them,
/// and the second return's result with the view after it.
#[derive(Debug)]
struct SeenUnderHandle {
    incarnation: u64,
    after_first_return: (bool, View),
    after_drop: View,
    handed_out: (usize, bool),
    second_return: (bool, View),
}

#[unit_fixture]
/// Two device references to one buffer; the first returns while the handle lives, the handle drops, and
/// the second returns.
fn first_return_under_a_live_handle() -> SeenUnderHandle {
    let arena = arena();
    let buffer = arena.acquire(READ).unwrap();
    let (index, incarnation) = buffer.identity();
    let offset = buffer.offset();
    let source = buffer.source(0..4096).unwrap();
    let first = source.hold().unwrap().into_raw();
    let second = source.hold().unwrap().into_raw();
    assert_eq!(
        (first, second),
        ((READ, index, incarnation), (READ, index, incarnation)),
        "premise: both references name the handle's buffer and incarnation"
    );
    // SAFETY: the first reference was detached with `into_raw` and returns once.
    let returned = unsafe { arena.nic_return(first.0, first.1, first.2) };
    let after_first_return = (returned, view(&arena, index));
    drop(buffer);
    let after_drop = view(&arena, index);
    let handed_out = handed_out(&arena, offset);
    // SAFETY: the second reference was detached with `into_raw` and returns once.
    let returned = unsafe { arena.nic_return(second.0, second.1, second.2) };
    let second_return = (returned, view(&arena, index));
    SeenUnderHandle {
        incarnation,
        after_first_return,
        after_drop,
        handed_out,
        second_return,
    }
}

/// One of two references returned under a live handle leaves the other counted, so the handle's
/// drop leaves the buffer `{NIC}` until that last reference returns.
#[test]
fn a_reference_left_after_a_return_under_the_handle_keeps_the_dropped_buffer_nic_held() {
    let seen = first_return_under_a_live_handle();
    let n = seen.incarnation;
    assert_eq!(
        seen.after_first_return,
        (
            true,
            View {
                free: BUFFERS - 1,
                application: 1,
                nic_held: 0,
                mismatched: 0,
                class: APPLICATION_CLASS,
                incarnation: n,
                references: 1,
                stacked: false,
            }
        ),
        "a matching return under a live handle subtracts one reference and leaves the other counted"
    );
    assert_eq!(
        seen.after_drop,
        nic_held(n, 1, 0),
        "a buffer whose count is positive never reaches the free stack: its handle's drop leaves it \
         `{{NIC}}` until the last reference returns"
    );
    assert_eq!(
        seen.handed_out,
        ((BUFFERS - 1) as usize, false),
        "no acquire hands out a buffer that a device reference still holds"
    );
    assert_eq!(
        seen.second_return,
        (true, freed(n + 1, 0)),
        "the last matching return frees the buffer, under the next incarnation"
    );
}

/// The counterpart: the same arena and buffer with one device reference, kept as a `NicHold`. The hold names
/// the buffer and its incarnation, which stays current after the handle dropped, and the hold's drop is the
/// last return: the buffer is free under the next incarnation and no return was counted as mismatched.
#[test]
fn a_single_reference_returned_by_its_holds_drop_frees_the_buffer() {
    let arena = arena();
    let buffer = arena.acquire(READ).unwrap();
    let (index, incarnation) = buffer.identity();
    let offset = buffer.offset();
    let hold = buffer.source(0..4096).unwrap().hold().unwrap();
    assert_eq!(
        hold.identity(),
        (READ, index, incarnation),
        "a hold names the buffer and incarnation it holds"
    );
    drop(buffer);
    assert_eq!(
        view(&arena, index),
        nic_held(incarnation, 1, 0),
        "the handle's drop leaves the held buffer `{{NIC}}` under the incarnation the hold names"
    );
    assert_eq!(
        handed_out(&arena, offset),
        ((BUFFERS - 1) as usize, false),
        "no acquire hands out the held buffer"
    );
    assert_eq!(
        hold.identity(),
        (READ, index, view(&arena, index).incarnation),
        "the incarnation a hold names stays current while the hold lives"
    );
    drop(hold);
    assert_eq!(
        view(&arena, index),
        freed(incarnation + 1, 0),
        "dropping the hold returns its reference, and the last return frees the buffer"
    );
    let next = arena.acquire(READ).unwrap();
    assert_eq!(
        (next.offset(), next.identity()),
        (offset, (index, incarnation + 1)),
        "the freed buffer is handed out again as a new incarnation"
    );
}
