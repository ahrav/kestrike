//! A pool buffer at the end of its incarnation counter.
//!
//! The oracle rule "a resource was retaken under an earlier incarnation": once a custodian
//! released a buffer at incarnation `n`, no later take names that buffer below `n`. The pool keeps the rule
//! at the end of the counter by retiring a buffer that is freed at incarnation `u64::MAX`: the buffer leaves
//! the free stack for good instead of returning at incarnation 0.
//!
//! Each test drives a four-buffer read-response pool of `storage::owner_fixture::arena` and records every
//! take and release with the identity the pool itself reports (`Buffer::identity`), plus the pool's held
//! count after each batch. `oracle::check` judges the recorded history.
//!
//! - Fault, `..._at_its_last_incarnation_...`: the buffer on top of the free stack starts at `u64::MAX`
//!   (`Pools::set_incarnation`), is acquired and dropped. The pool must count one retired buffer, and three
//!   rounds that acquire every free buffer must hand out the other three indices and never that one.
//! - Fault, `..._one_below_its_last_incarnation_...`: the buffer starts at `u64::MAX - 1`. Its first free
//!   returns it at `u64::MAX`, its second acquire names `u64::MAX`, and only its second free retires it.
//! - Counterpart, `..._below_its_last_incarnation_...`: the same steps with the counter untouched. The buffer
//!   returns to the free stack one incarnation higher and every round hands out all four buffers.
//!
//! Each test records what it sees into a value, drops every buffer and asserts afterwards. The premises (the scripted identity is the one the pool hands out) are
//! asserted before the judgment, and the oracle's verdict is the first judgment.

use super::device::{BufferArena, PoolKind};
use super::oracle_custody_tests::buffer;
use super::owner_fixture::arena;
use super::test_platform::TestPlatform;
use crate::oracle::{
    Custodian, Obligation, Recorder, ReportKind, ReportState, ResourceKind, Verdict, check,
};

const READ: PoolKind = PoolKind::ReadResponse;
/// Read-response buffers in the pool.
const COUNT: u32 = 4;
/// Rounds that acquire every free buffer after the scripted buffer's frees.
const ROUNDS: usize = 3;

/// What one history showed.
struct Seen {
    /// The index of the scripted buffer: the top of the free stack at the start.
    index: u32,
    /// The identity each acquire of the scripted steps named, in order.
    scripted: Vec<(u32, u64)>,
    /// The pool's retired count and free count after the scripted steps.
    retired: u32,
    free: u32,
    /// The free stack after the scripted steps.
    stack: Vec<u32>,
    /// The identities each later round's acquires named, in order.
    rounds: Vec<Vec<(u32, u64)>>,
    /// The pool's retired count after the last round.
    retired_at_end: u32,
    /// The oracle's verdict on every take and release recorded.
    verdict: Verdict,
}

/// Records the pool's held count as the oracle's pool report.
fn report(rec: &mut Recorder, arena: &BufferArena<TestPlatform>) {
    let report = arena.report(READ);
    rec.report(
        ResourceKind::Buffer,
        ReportKind::Pool,
        ReportState::Value(u64::from(report.count - report.free - report.retired)),
    );
}

/// Starts the buffer on top of the free stack at incarnation `start` when one is given, acquires and drops
/// it `uses` times, then runs [`ROUNDS`] rounds that acquire buffers until the pool refuses and drop them.
fn history(start: Option<u64>, uses: usize) -> Seen {
    let arena = arena(COUNT);
    let pools = arena.pools();
    let index = *pools.free_stack(READ).last().expect("a free buffer");
    if let Some(start) = start {
        pools.set_incarnation(READ, index as usize, start);
    }
    let mut rec = Recorder::new(1);
    let mut scripted = Vec::new();
    for _ in 0..uses {
        let Ok(held) = arena.acquire(READ) else { break };
        let identity = held.identity();
        scripted.push(identity);
        rec.take(buffer(identity), Custodian::Owner, None);
        report(&mut rec, &arena);
        drop(held);
        rec.release(buffer(identity), Custodian::Owner);
        report(&mut rec, &arena);
    }
    let after = arena.report(READ);
    let stack = pools.free_stack(READ);
    let mut rounds = Vec::new();
    for _ in 0..ROUNDS {
        let mut held = Vec::new();
        // One acquire more than the pool holds, so the round also sees the pool refuse.
        for _ in 0..=COUNT {
            let Ok(next) = arena.acquire(READ) else { break };
            rec.take(buffer(next.identity()), Custodian::Owner, None);
            held.push(next);
        }
        report(&mut rec, &arena);
        rounds.push(held.iter().map(|held| held.identity()).collect());
        for next in held {
            let identity = next.identity();
            drop(next);
            rec.release(buffer(identity), Custodian::Owner);
        }
        report(&mut rec, &arena);
    }
    let retired_at_end = arena.report(READ).retired;
    Seen {
        index,
        scripted,
        retired: after.retired,
        free: after.free,
        stack,
        rounds,
        retired_at_end,
        verdict: check(&rec.finish()),
    }
}

#[unit_fixture]
/// The indices a round's acquires named, sorted.
fn indices(round: &[(u32, u64)]) -> Vec<u32> {
    let mut indices: Vec<u32> = round.iter().map(|&(index, _)| index).collect();
    indices.sort_unstable();
    indices
}

#[unit_fixture]
/// The judgment both fault histories share: the oracle accepts the history, the scripted buffer retired once
/// and no later round names it.
fn retires_for_good(seen: &Seen) {
    assert_eq!(
        seen.verdict.violated(),
        None,
        "the oracle refused the history the pool produced"
    );
    assert!(
        seen.verdict.satisfies(&[Obligation::Custody]),
        "the oracle judged custody over the recorded takes and releases: {:?}",
        seen.verdict
    );
    assert_eq!(
        (seen.retired, seen.free),
        (1, COUNT - 1),
        "the buffer freed at its last incarnation retired and left the free stack"
    );
    assert!(
        !seen.stack.contains(&seen.index),
        "the retired buffer is on the free stack: {:?}",
        seen.stack
    );
    let others: Vec<u32> = (0..COUNT).filter(|&index| index != seen.index).collect();
    for (round, named) in seen.rounds.iter().enumerate() {
        assert_eq!(
            indices(named),
            others,
            "round {round} hands out the other buffers and never the retired one: {named:?}"
        );
    }
    assert_eq!(seen.retired_at_end, 1, "the retirement is counted once");
}

#[test]
fn a_buffer_freed_at_its_last_incarnation_retires_and_no_later_acquire_names_it() {
    let seen = history(Some(u64::MAX), 1);
    assert_eq!(
        seen.scripted,
        [(seen.index, u64::MAX)],
        "premise: the acquire names the scripted buffer at its last incarnation"
    );
    retires_for_good(&seen);
}

#[test]
fn a_buffer_one_below_its_last_incarnation_is_used_once_more_and_then_retires() {
    let seen = history(Some(u64::MAX - 1), 2);
    assert_eq!(
        seen.scripted.first(),
        Some(&(seen.index, u64::MAX - 1)),
        "premise: the first acquire names the scripted buffer one below its last incarnation"
    );
    assert_eq!(
        seen.scripted.get(1),
        Some(&(seen.index, u64::MAX)),
        "the first free returns the buffer at its last incarnation and the next acquire names it"
    );
    retires_for_good(&seen);
}

#[test]
fn a_buffer_freed_below_its_last_incarnation_returns_one_incarnation_higher() {
    let seen = history(None, 1);
    let &[(index, first)] = &seen.scripted[..] else {
        panic!("premise: one scripted acquire, saw {:?}", seen.scripted);
    };
    assert_eq!(
        index, seen.index,
        "premise: the acquire names the buffer on top of the free stack"
    );
    assert_eq!(
        seen.verdict.violated(),
        None,
        "the oracle refused the history the pool produced"
    );
    assert!(
        seen.verdict.satisfies(&[Obligation::Custody]),
        "the oracle judged custody over the recorded takes and releases: {:?}",
        seen.verdict
    );
    assert_eq!(
        (seen.retired, seen.free),
        (0, COUNT),
        "no buffer retired and every buffer is free"
    );
    assert_eq!(
        seen.stack.last(),
        Some(&index),
        "the freed buffer is back on top of the free stack"
    );
    let all: Vec<u32> = (0..COUNT).collect();
    for (round, named) in seen.rounds.iter().enumerate() {
        assert_eq!(
            indices(named),
            all,
            "round {round} hands out every buffer: {named:?}"
        );
        let again = named.iter().find(|&&(named, _)| named == index);
        assert_eq!(
            again,
            Some(&(index, first + 1 + round as u64)),
            "round {round} names the freed buffer one incarnation above its last use"
        );
    }
    assert_eq!(seen.retired_at_end, 0, "no buffer retired");
}
