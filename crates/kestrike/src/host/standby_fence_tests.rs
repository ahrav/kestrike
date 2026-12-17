//! The production wait with FLIP-FENCE armed: C, the enrolled named standby, waits on the volume a flip displaces.

use super::*;
use crate::failover::flip_fence::{ARMED, OUTCOMES};

/// C's wait over four view periods, with the flip in period 2 and FLIP-FENCE armed when `armed`. Returns the wait's
/// result, the sequences the wait ran and the table's entries as `(pair, holder)`.
fn waited(armed: bool) -> (Stood, usize, Vec<(crate::failover::evidence::Pair, bool)>) {
    let store = store_with_spare(shard_record(), with_c());
    let registry = own_holds();
    let now = Cell::new(0);
    ARMED.set(armed);
    OUTCOMES.with_borrow_mut(Vec::clear);
    let stood = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |period, stop| {
            if period == 2 {
                flip(&store);
            }
            stop.store(period == 4, Ordering::Release);
            None
        },
        &no_persist,
    );
    ARMED.set(false);
    let ran = OUTCOMES.with_borrow(|outcomes| {
        assert!(outcomes.iter().all(Result::is_ok), "{outcomes:?}");
        outcomes.len()
    });
    let table = registry.borrow();
    let entries = table.entries.iter().map(|entry| (entry.pair, entry.holder));
    (stood, ran, entries.collect())
}

#[test]
fn an_armed_wait_fences_the_displaced_volume_at_its_first_retired_read() {
    let (present, ran, table) = waited(false);
    assert_eq!(
        (&present.exit, present.device),
        (&Some(Exit::Stopped), "unconnected")
    );
    assert_eq!(present.calls, two_reads().repeat(3));
    assert_eq!((ran, table), (0, vec![(own(), true), (c_pair(), false)]));

    let (armed, ran, table) = waited(true);
    println!(
        "ROW wait armed exit={:?} device={} periods={} marks={:?} calls={}",
        armed.exit,
        armed.device,
        armed.periods,
        armed.marks,
        armed.calls.len()
    );
    assert_eq!(
        (&armed.exit, armed.device),
        (&Some(Exit::Stopped), "driver")
    );
    assert_eq!((ran, table), (1, vec![(c_pair(), true)]));
    // The role read of period 2 follows the flip: the sequence adds its three reads of both records to that period.
    assert_eq!(armed.calls, two_reads().repeat(6));
    assert_eq!(armed.period(2), two_reads().repeat(4));
    assert!(writes(&armed.calls).is_empty());
}
