//! A packet view whose data cap reaches zero.
//!
//! Retired buffers never
//! return, so a view whose `data_cap` reaches zero admits no data again, which
//! `PacketPoolReport::data_capacity_lost` reports; each later retirement takes a control reserve
//! buffer.
//!
//! Each scenario retires the buffers of a packet view one at a time, past the retirement that
//! brings `data_cap()` to 0, until no buffer is left. A buffer retires the only way a library test
//! can make it: a free buffer set to its last incarnation, leased for control and dropped. The
//! expected caps and free counts are the scenario's own arithmetic over the count, the reserve and
//! the retirements it made. A step that fails to set a scenario up panics with "premise:".

use super::packet::{PacketExhausted, PacketPool, PacketUse, test_arena};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{BufferArena, PoolKind};

const KIND: PoolKind = PoolKind::PacketReceive;
const STRIDE: u32 = 16384;
const DATA_REFUSED: Option<PacketExhausted> = Some(PacketExhausted {
    wanted: PacketUse::Data,
});

/// Retires the free stack's top buffer through a control lease on its last incarnation, and returns the buffer's index.
fn retire(arena: &BufferArena<TestPlatform>, pool: &PacketPool<'_>) -> u32 {
    let top = *arena
        .pools()
        .free_stack(KIND)
        .last()
        .expect("premise: a free buffer to retire");
    let before = arena.report(KIND).retired;
    arena.pools().set_incarnation(KIND, top as usize, u64::MAX);
    let control = pool
        .acquire(PacketUse::Control)
        .expect("premise: a control lease on the free stack's top");
    assert_eq!(
        control.identity(),
        (top, u64::MAX),
        "premise: the lease holds the buffer on its last incarnation"
    );
    drop(control);
    assert_eq!(
        arena.report(KIND).retired,
        before + 1,
        "premise: the drop retired the buffer"
    );
    top
}

#[unit_fixture]
/// Asserts that the view admits no data by either route while `free` buffers are free: a data lease refuses, and a control lease, granted while a buffer is free, refuses its conversion and stays a control lease.
fn assert_no_data_admitted(pool: &PacketPool<'_>, free: u32, at: &str) {
    assert_eq!(
        pool.acquire(PacketUse::Data).err(),
        DATA_REFUSED,
        "{at}: a data lease"
    );
    if free == 0 {
        return;
    }
    let mut control = pool.acquire(PacketUse::Control).unwrap_or_else(|refused| {
        panic!("{at}: {free} free buffers grant no control lease: {refused:?}")
    });
    assert_eq!(
        control.retain_as_data().err(),
        DATA_REFUSED,
        "{at}: a conversion to data"
    );
    assert_eq!(
        pool.report().data,
        0,
        "{at}: the refused conversion counted as data"
    );
}

#[unit_fixture]
/// Retires every buffer of a view of `count` buffers and `reserve` control buffers, one at a time, with no data lease live. The cap falls by one per retirement to 0 at `count - reserve` retirements; from there to the last buffer it stays 0, the report says the capacity is lost with no shortfall, no data is admitted, each retirement lowers the free count by one, and a control lease is granted while a buffer is left.
fn retire_past_zero(count: u32, reserve: u32) {
    let arena = test_arena(count, STRIDE);
    let pool = PacketPool::new(&arena, KIND, reserve).expect("premise: a view of the receive pool");
    let capacity = count - reserve;
    assert_eq!(pool.data_cap(), capacity, "premise: the configured cap");
    assert!(
        !pool.report().data_capacity_lost(),
        "premise: capacity at the start"
    );
    let mut retired = Vec::new();

    for made in 1..=capacity {
        retired.push(retire(&arena, &pool));
        assert_eq!(
            pool.data_cap(),
            capacity - made,
            "count {count}, reserve {reserve}: the cap after {made} retirements"
        );
    }
    let at_zero = pool.report();
    assert_eq!(
        (
            at_zero.data_cap,
            at_zero.free,
            at_zero.data,
            at_zero.control
        ),
        (0, reserve, 0, 0),
        "count {count}, reserve {reserve}: the reserve alone is left when the cap reaches 0"
    );
    assert!(at_zero.data_capacity_lost());
    assert_no_data_admitted(&pool, reserve, "at a cap of 0");

    for beyond in 1..=reserve {
        let at = format!("count {count}, reserve {reserve}, {beyond} retirements past a cap of 0");
        retired.push(retire(&arena, &pool));
        let left = reserve - beyond;
        assert_eq!(pool.data_cap(), 0, "{at}: the cap");
        let report = pool.report();
        assert_eq!(report.data_cap, 0, "{at}: the reported cap");
        assert!(
            report.data_capacity_lost(),
            "{at}: the report still says lost"
        );
        assert_eq!(report.reserve_shortfall(), 0, "{at}: no data lease is live");
        assert_eq!(
            (report.free, report.data, report.control),
            (left, 0, 0),
            "{at}: the retirement took a reserve buffer"
        );
        assert_eq!(
            arena.report(KIND).retired,
            capacity + beyond,
            "{at}: the arena's retired count"
        );
        assert_no_data_admitted(&pool, left, &at);
        let free = arena.pools().free_stack(KIND);
        assert!(
            free.iter().all(|index| !retired.contains(index)),
            "{at}: a retired buffer is free again: {free:?}"
        );
    }
    assert_eq!(
        pool.acquire(PacketUse::Control).err(),
        Some(PacketExhausted {
            wanted: PacketUse::Control
        }),
        "count {count}, reserve {reserve}: every buffer retired"
    );
    retired.sort_unstable();
    assert_eq!(
        retired,
        (0..count).collect::<Vec<_>>(),
        "each buffer retired once"
    );
}

#[test]
fn a_cap_of_zero_stays_zero_while_each_later_retirement_takes_a_reserve_buffer() {
    for (count, reserve) in [(4, 2), (6, 3), (5, 1), (3, 2)] {
        retire_past_zero(count, reserve);
    }
}

/// A data lease admitted before the cap reached 0 stays live across it. The report counts it as the shortfall; once it drops, the shortfall is 0 and the view still admits no data, at a cap of 0 and after each later retirement.
#[test]
fn data_that_drains_after_the_cap_reached_zero_is_not_admitted_again() {
    let (count, reserve) = (5, 2);
    let arena = test_arena(count, STRIDE);
    let pool = PacketPool::new(&arena, KIND, reserve).expect("premise: a view of the receive pool");
    let held = pool
        .acquire(PacketUse::Data)
        .expect("premise: data below the configured cap");
    for _ in 0..count - reserve {
        retire(&arena, &pool);
    }
    let live = pool.report();
    assert_eq!(
        (
            live.data_cap,
            live.data,
            live.free,
            live.reserve_shortfall()
        ),
        (0, 1, reserve - 1, 1),
        "the live data lease holds a reserve buffer"
    );
    assert!(live.data_capacity_lost());
    assert_eq!(pool.acquire(PacketUse::Data).err(), DATA_REFUSED);

    drop(held);
    let drained = pool.report();
    assert_eq!(
        (
            drained.data_cap,
            drained.data,
            drained.free,
            drained.reserve_shortfall()
        ),
        (0, 0, reserve, 0)
    );
    assert!(drained.data_capacity_lost());
    assert_no_data_admitted(&pool, reserve, "data drained at a cap of 0");

    for beyond in 1..=reserve {
        let at = format!("{beyond} retirements past a cap of 0, after data drained");
        retire(&arena, &pool);
        let report = pool.report();
        assert_eq!(
            (
                pool.data_cap(),
                report.data_cap,
                report.free,
                report.reserve_shortfall()
            ),
            (0, 0, reserve - beyond, 0),
            "{at}"
        );
        assert!(report.data_capacity_lost(), "{at}");
        assert_no_data_admitted(&pool, reserve - beyond, &at);
    }
}

/// The counterpart without the fault: the same control leases drop without reaching a last incarnation, so no buffer retires, the cap stays as configured and data is admitted up to it.
#[test]
fn control_leases_that_do_not_retire_leave_the_cap_and_data_admission() {
    let (count, reserve) = (4, 2);
    let arena = test_arena(count, STRIDE);
    let pool = PacketPool::new(&arena, KIND, reserve).expect("premise: a view of the receive pool");
    for _ in 0..count {
        drop(
            pool.acquire(PacketUse::Control)
                .expect("premise: a control lease"),
        );
    }
    assert_eq!(arena.report(KIND).retired, 0, "premise: no buffer retired");
    let report = pool.report();
    assert_eq!((report.data_cap, report.free), (count - reserve, count));
    assert!(!report.data_capacity_lost());
    let data: Vec<_> = (0..count - reserve)
        .map(|_| pool.acquire(PacketUse::Data).expect("data below the cap"))
        .collect();
    assert_eq!(
        pool.acquire(PacketUse::Data).err(),
        DATA_REFUSED,
        "data at the cap"
    );
    let mut control = pool.acquire(PacketUse::Control).expect("the reserve");
    assert_eq!(control.retain_as_data().err(), DATA_REFUSED);
    drop((data, control));
}
