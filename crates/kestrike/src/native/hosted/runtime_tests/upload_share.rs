//! With five puts and one get occupying all six entries, `Handle::get` returns `Refusal::Busy` immediately. The first put and the get share an admission timestamp; the remaining puts have later timestamps.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::{Custody, FAR_US, Gate, done, get, handed, link_config, link_up_over, stop_returned};
use crate::native::hosted::handle::{Handle, Ticket};
use crate::net::driver::{Outcome, Refusal};

const ENTRIES: u32 = 6;

fn queued(handle: &Handle, place: u8) -> Ticket {
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(&[place; 300]), "the object fits the caps");
    let deadline_us = handle.now_us() + FAR_US;
    let put = lent.put([place; 32], 1, 0, 300, 60_000, 0, deadline_us);
    put.expect("the table takes the put").ticket
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_get_in_the_last_entry_of_a_table_of_waiting_puts_is_admitted_ahead_of_them() {
    let gate: Arc<Gate> = Arc::default();
    gate.shares.store(true, Ordering::SeqCst);
    let mut config = link_config();
    config.entries = ENTRIES;
    let runtime = link_up_over(config, None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let shut = gate.stall();
    let puts: Vec<_> = (1..ENTRIES as u8)
        .map(|place| queued(&handle, place))
        .collect();
    let read = get(&handle, [0xEE; 32]);
    let refused = handle.get([0xEE; 32], 0, handle.now_us() + FAR_US);
    assert_eq!(refused.expect_err("no entry is free").cause, Refusal::Busy);
    drop(shut);
    let read = done(handle.wait(read));
    assert_eq!(read.outcome(), Outcome::Missing);
    let admitted: Vec<_> = (puts.into_iter())
        .map(|put| {
            let put = done(handle.wait(put));
            assert_eq!(put.outcome(), Outcome::Published);
            put.admitted_us()
        })
        .collect();
    assert_eq!(admitted[0], read.admitted_us(), "the session's one upload");
    assert!(admitted[1..].iter().all(|put| *put > read.admitted_us()));
    // The get's completion, read above, still holds its entry of the table, so the stop runs on a thread and its return is bounded. That thread keeps the completion across the stop and drops it behind the stop's return: the completion's drop takes the table's lock, which this thread's unwind behind a failed bound would wait for where the stop held it.
    let stopper = handed((runtime, read), |(runtime, read)| {
        let report = runtime.stop();
        drop(read);
        report
    });
    let report = stop_returned(&gate, stopper);
    assert_eq!(report.outcome, Outcome::Stopped);
}
