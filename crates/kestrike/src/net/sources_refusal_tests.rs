//! A refused `memory::sources` call, the caller's budget and the pool's buffers.
//!
//! `memory::sources(arena, count, budget)` acquires `count` read-response buffers from
//! the client's own arena, each at least 8,192 bytes, charging a budget copy written back on success.
//! A refusal of `sources` comes ahead of its first acquire or at it, with no handle acquired, so a refused
//! call holds no buffer. The first test here holds that for a short pool and for a short budget, which are
//! refused ahead of the first acquire. For a refusal at the first acquire,
//! `net::memory_tests::a_count_one_past_the_pool_is_refused_far_inside_the_slot_index_width` holds it: the
//! case claims the kind, the arena refuses that acquire, and a later call of the case takes every buffer
//! of the pool.
//!
//! The scenario's arena holds eight read-response buffers. The first test holds one of them and asks
//! `sources` for eight: the call finds seven free buffers for eight slots and refuses `Exhausted` before
//! it takes one or allocates. The caller's budget, which already carries an earlier charge, reads as it
//! did before the call, and the pool's free count is still seven. A second budget, whose limit holds the
//! slots and whose room behind its own earlier charge is one byte short of them, refuses `Budget` in the
//! same state, with that budget unchanged and no buffer taken: behind both refusals the pool's
//! high-water mark of buffers off its free stack still reads the one held. The second test runs the same
//! steps and then releases the held buffer: the call returns eight slots, the budget grew by eight
//! slots' bytes and nothing else, and the slots hold every buffer of the pool until they drop. The third
//! test holds no buffer and asks for eight under the short budget: with every buffer free the call
//! still refuses `Budget`, allocates nothing, leaves that budget as it was, and no buffer leaves the
//! free stack.
//!
//! Each test gathers what it saw while the arena lives, lets the buffers and the arena go, and asserts
//! on the gathered values.

use crate::storage::owner_fixture::arena;
use crate::storage::{EngineBudget, EngineBudgetExceeded, PoolKind};

use super::geometry::FRAGMENT_LEN;
use super::memory::{SourcesError, sources};
use super::upload::SourceSlot;

/// Read-response buffers in the scenario's arena, and the count each call asks for.
const BUFFERS: u32 = 8;
/// The first budget's limit, far above every charge of the scenario.
const LIMIT: usize = 1 << 20;
/// Bytes charged to each budget before its first call, so an unchanged budget differs from an empty
/// one and the short budget's room differs from its limit.
const EARLIER: usize = 4096;

/// The bytes `sources` charges for `BUFFERS` slots.
fn slots_bytes() -> usize {
    BUFFERS as usize * size_of::<SourceSlot<'static>>()
}

/// One call of `sources` as the caller sees it: the slots returned or the refusal, the caller's budget
/// after the call, and the pool's free count after the call with the returned slots still held.
#[derive(Debug, PartialEq, Eq)]
struct Call {
    outcome: Result<usize, SourcesError>,
    budget: EngineBudget,
    free: u32,
}

/// What one run of the scenario saw.
#[derive(Debug)]
struct Seen {
    /// The pool's buffer count and whether each buffer holds a whole fragment of 8,192 bytes.
    pool: (u32, bool),
    /// The first budget and the pool's free count before the first call, one buffer held.
    before: (EngineBudget, u32),
    /// The call for every buffer of the pool while one is held.
    exhausted: Call,
    /// The thread's allocation calls across that call.
    allocated: usize,
    /// The short budget before its call.
    tight: EngineBudget,
    /// The call under that budget, whose limit holds the slots and whose room behind `EARLIER` bytes
    /// is one byte short of them, in the same state; its `budget` is that short budget.
    short: Call,
    /// The most buffers off the pool's free stack at once, read behind both refused calls.
    off_stack: u32,
    /// The call after the held buffer was released, when the run releases it.
    released: Option<Call>,
    /// The pool's free count once every slot and buffer of the run was dropped.
    after: u32,
}

/// Holds one read-response buffer of an arena of `BUFFERS`, calls `sources` for all of them under a
/// budget that carries `EARLIER` bytes, then under a second budget that carries `EARLIER` bytes and has
/// one byte less room left than the slots take; with `release` it drops the held buffer and calls once
/// more.
fn run(release: bool) -> Seen {
    let shared = arena(BUFFERS);
    let free = || shared.report(PoolKind::ReadResponse).free;
    let spec = shared.report(PoolKind::ReadResponse);
    let pool = (spec.count, spec.buffer_len >= FRAGMENT_LEN);
    let mut held = shared.acquire(PoolKind::ReadResponse).ok();
    let mut budget = EngineBudget::new(LIMIT);
    budget.charge(EARLIER).ok();
    let before = (budget, free());
    let call = |budget: &mut EngineBudget| {
        let slots = sources(&shared, BUFFERS, budget);
        Call {
            outcome: slots
                .as_ref()
                .map(|slots| slots.len())
                .map_err(|error| *error),
            budget: *budget,
            free: free(),
        }
    };
    let quiet = crate::instrument::allocations();
    let exhausted = call(&mut budget);
    let allocated = crate::instrument::allocations() - quiet;
    let mut short = EngineBudget::new(EARLIER + slots_bytes() - 1);
    short.charge(EARLIER).ok();
    let tight = short;
    let short = call(&mut short);
    let off_stack = shared.report(PoolKind::ReadResponse).held_high_water;
    let released = if release {
        drop(held.take());
        Some(call(&mut budget))
    } else {
        None
    };
    let after = free();
    drop(held);
    drop(shared);
    Seen {
        pool,
        before,
        exhausted,
        allocated,
        tight,
        short,
        off_stack,
        released,
        after,
    }
}

/// A call that finds the pool one buffer short refuses `Exhausted` from the pool's count, before a
/// buffer leaves the free stack and before it allocates, and leaves the caller's budget as it was. A
/// budget whose limit holds the slots and whose remaining room does not refuses `Budget`, unchanged,
/// with no buffer taken at any moment of the call.
#[test]
fn a_refused_sources_call_leaves_the_budget_and_takes_no_buffer() {
    let seen = run(false);
    assert_eq!(
        (
            seen.pool,
            (seen.before.0.limit(), seen.before.0.used(), seen.before.1)
        ),
        ((BUFFERS, true), (LIMIT, EARLIER, BUFFERS - 1)),
        "premise: eight buffers of a whole fragment, one held, and the earlier charge: {seen:?}"
    );
    assert_eq!(
        seen.exhausted,
        Call {
            outcome: Err(SourcesError::Exhausted),
            budget: seen.before.0,
            free: BUFFERS - 1,
        },
        "an `Exhausted` refusal leaves the caller's budget, its limit and its used bytes, and \
         the pool's free count as they were before the call: {seen:?}"
    );
    assert_eq!(
        (seen.off_stack, seen.allocated),
        (1, 0),
        "neither refusal takes a buffer, so only the held one ever left the stack, and the \
         short pool's refusal allocates nothing: {seen:?}"
    );
    assert!(
        seen.tight.used() == EARLIER
            && seen.tight.limit() >= slots_bytes()
            && seen.tight.limit() - seen.tight.used() == slots_bytes() - 1,
        "premise: the short budget carries the earlier charge, its limit holds the slots and \
         its room is one byte short of them: {seen:?}"
    );
    assert_eq!(
        seen.short.outcome,
        Err(SourcesError::Budget(EngineBudgetExceeded {
            limit: seen.tight.limit(),
            used: seen.tight.used(),
            requested: slots_bytes(),
        })),
        "a budget with one byte less room than the slots take refuses `Budget` with its \
         limit, its used bytes and the slots' charge: {seen:?}"
    );
    assert_eq!(
        (seen.short.budget, seen.short.free),
        (seen.tight, BUFFERS - 1),
        "a `Budget` refusal leaves its budget, limit and used bytes, as it was and takes no \
         buffer: {seen:?}"
    );
    assert_eq!(seen.after, BUFFERS - 1, "the test still holds one buffer");
}

/// The same steps, then the held buffer is released: the call returns eight slots, the budget grew
/// by eight slots' bytes over the earlier charge, so the two refusals before it charged nothing, and
/// the slots hold every buffer of the pool until they drop.
#[test]
fn a_sources_call_over_a_whole_pool_charges_its_slots_once_and_holds_every_buffer() {
    let seen = run(true);
    assert_eq!(
        (
            seen.pool,
            (seen.before.0.limit(), seen.before.0.used(), seen.before.1)
        ),
        ((BUFFERS, true), (LIMIT, EARLIER, BUFFERS - 1)),
        "premise: eight buffers of a whole fragment, one held, and the earlier charge: {seen:?}"
    );
    let mut charged = seen.before.0;
    charged.charge(slots_bytes()).unwrap();
    assert_eq!(
        seen.released,
        Some(Call {
            outcome: Ok(BUFFERS as usize),
            budget: charged,
            free: 0,
        }),
        "the call that succeeds charges `count * size_of::<SourceSlot>()` to the budget, \
         once, and its slots hold all eight buffers: {seen:?}"
    );
    assert_eq!(
        seen.after, BUFFERS,
        "the dropped slots returned every buffer"
    );
}

/// With every buffer free, the short budget refuses `Budget` with its limit, its used bytes and the
/// slots' charge: the call allocates nothing, leaves that budget as it was, and no buffer leaves the
/// free stack at any moment of it.
#[test]
fn a_short_budget_over_a_whole_free_pool_refuses_with_nothing_allocated_and_no_buffer_taken() {
    let shared = arena(BUFFERS);
    let mut short = EngineBudget::new(EARLIER + slots_bytes() - 1);
    short.charge(EARLIER).ok();
    let tight = short;
    let quiet = crate::instrument::allocations();
    let refused = sources(&shared, BUFFERS, &mut short).err();
    let allocated = crate::instrument::allocations() - quiet;
    let pool = shared.report(PoolKind::ReadResponse);
    drop(shared);
    let exceeded = EngineBudgetExceeded {
        limit: EARLIER + slots_bytes() - 1,
        used: EARLIER,
        requested: slots_bytes(),
    };
    assert_eq!(
        (refused, short, allocated),
        (Some(SourcesError::Budget(exceeded)), tight, 0),
        "the refusal names the budget and the charge, changes neither and allocates nothing"
    );
    assert_eq!(
        (pool.count, pool.free, pool.held_high_water),
        (BUFFERS, BUFFERS, 0),
        "every buffer is free behind the call and none left the free stack"
    );
}
