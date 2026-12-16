//! A refused `memory::sources` call, the caller's budget and the pool's buffers.
//!
//! `memory::sources(arena, count, budget)` acquires `count` read-response buffers from
//! the client's own arena, each at least 8,192 bytes, charging a budget copy written back on success;
//! any refusal drops every acquired handle.
//!
//! The scenario's arena holds eight read-response buffers. The first test holds one of them and asks
//! `sources` for eight: the call finds seven free buffers for eight slots and refuses `Exhausted` before
//! it takes one or allocates. The caller's budget, which already carries an earlier charge, reads as it
//! did before the call, and the pool's free count is still seven. A budget one byte short of the slots
//! refuses `Budget` in the same state, with that budget unchanged and no buffer taken: behind both
//! refusals the pool's high-water mark of buffers off its free stack still reads the one held. The
//! second test runs the same steps and then releases the held buffer: the call returns eight slots,
//! the budget grew by eight slots' bytes and nothing else, and the slots hold every buffer of the pool
//! until they drop.
//!
//! Each test gathers what it saw while the arena lives, lets the buffers and the arena go, and asserts
//! on the gathered values.

use crate::storage::owner_fixture::arena;
use crate::storage::{EngineBudget, PoolKind};

use super::geometry::FRAGMENT_LEN;
use super::memory::{SourcesError, sources};
use super::upload::SourceSlot;

/// Read-response buffers in the scenario's arena, and the count each call asks for.
const BUFFERS: u32 = 8;
/// The budget's limit, far above every charge of the scenario.
const LIMIT: usize = 1 << 20;
/// Bytes charged to the budget before the first call, so an unchanged budget differs from an empty
/// one.
const EARLIER: usize = 4096;

/// The bytes `sources` charges for `BUFFERS` slots.
fn slots_bytes() -> usize {
    BUFFERS as usize * size_of::<SourceSlot<'static>>()
}

/// One call of `sources` as the caller sees it: the slots returned or the refusal, the budget's used
/// bytes after the call, and the pool's free count after the call with the returned slots still held.
#[derive(Debug, PartialEq, Eq)]
struct Call {
    outcome: Result<usize, SourcesError>,
    used: usize,
    free: u32,
}

/// What one run of the scenario saw.
#[derive(Debug)]
struct Seen {
    /// The pool's buffer count and whether each buffer holds a whole fragment of 8,192 bytes.
    pool: (u32, bool),
    /// The budget's used bytes and the pool's free count before the first call, one buffer held.
    before: (usize, u32),
    /// The call for every buffer of the pool while one is held.
    exhausted: Call,
    /// The thread's allocation calls across that call.
    allocated: usize,
    /// The call under a budget one byte short of the slots, in the same state; its `used` is that
    /// short budget's.
    short: Call,
    /// The most buffers off the pool's free stack at once, read behind both refused calls.
    off_stack: u32,
    /// The call after the held buffer was released, when the run releases it.
    released: Option<Call>,
    /// The pool's free count once every slot and buffer of the run was dropped.
    after: u32,
}

/// Holds one read-response buffer of an arena of `BUFFERS`, calls `sources` for all of them under a
/// budget that carries `EARLIER` bytes, then under a short budget; with `release` it drops the held
/// buffer and calls once more.
fn run(release: bool) -> Seen {
    let shared = arena(BUFFERS);
    let free = || shared.report(PoolKind::ReadResponse).free;
    let spec = shared.report(PoolKind::ReadResponse);
    let pool = (spec.count, spec.buffer_len >= FRAGMENT_LEN);
    let mut held = shared.acquire(PoolKind::ReadResponse).ok();
    let mut budget = EngineBudget::new(LIMIT);
    budget.charge(EARLIER).ok();
    let before = (budget.used(), free());
    let call = |budget: &mut EngineBudget| {
        let slots = sources(&shared, BUFFERS, budget);
        Call {
            outcome: slots
                .as_ref()
                .map(|slots| slots.len())
                .map_err(|error| *error),
            used: budget.used(),
            free: free(),
        }
    };
    let quiet = crate::instrument::allocations();
    let exhausted = call(&mut budget);
    let allocated = crate::instrument::allocations() - quiet;
    let mut short = EngineBudget::new(slots_bytes() - 1);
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
        short,
        off_stack,
        released,
        after,
    }
}

/// A call that finds the pool one buffer short refuses `Exhausted` from the pool's count, before a
/// buffer leaves the free stack and before it allocates, and leaves the caller's budget as it was. A
/// budget too small for the slots refuses `Budget`, unchanged, with no buffer taken at any moment of
/// the call.
#[test]
fn a_refused_sources_call_leaves_the_budget_and_takes_no_buffer() {
    let seen = run(false);
    assert_eq!(
        (seen.pool, seen.before),
        ((BUFFERS, true), (EARLIER, BUFFERS - 1)),
        "premise: eight buffers of a whole fragment, one held, and the earlier charge: {seen:?}"
    );
    assert_eq!(
        seen.exhausted,
        Call {
            outcome: Err(SourcesError::Exhausted),
            used: EARLIER,
            free: BUFFERS - 1,
        },
        "an `Exhausted` refusal leaves the budget's used bytes and the pool's free count as \
         they were before the call: {seen:?}"
    );
    assert_eq!(
        (seen.off_stack, seen.allocated),
        (1, 0),
        "neither refusal takes a buffer, so only the held one ever left the stack, and the \
         short pool's refusal allocates nothing: {seen:?}"
    );
    assert!(
        matches!(seen.short.outcome, Err(SourcesError::Budget(_))),
        "a budget one byte short of the slots refuses `Budget`: {seen:?}"
    );
    assert_eq!(
        (seen.short.used, seen.short.free),
        (0, BUFFERS - 1),
        "a `Budget` refusal charges nothing and takes no buffer: {seen:?}"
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
        (seen.pool, seen.before),
        ((BUFFERS, true), (EARLIER, BUFFERS - 1)),
        "premise: eight buffers of a whole fragment, one held, and the earlier charge: {seen:?}"
    );
    assert_eq!(
        seen.released,
        Some(Call {
            outcome: Ok(BUFFERS as usize),
            used: EARLIER + slots_bytes(),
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
