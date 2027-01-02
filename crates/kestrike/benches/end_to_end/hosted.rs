//! The handle's side of the adapter's seam: each call of the seam that reaches a cache is one
//! call of the hosted client's handle, but for the peer rows, which take two; a snapshot is the
//! handle's counters under their names with the port's six counts, the instant of their read,
//! the count of the polling thread's turns and the longest turn of the span that an opening
//! snapshot began; the polling thread's CPU time is the handle's read of that thread's own
//! clock; and the wall clock is the host's.
//!
//! The handle copies its peer rows into a slice the caller sizes and answers their count. So
//! this side asks the count with a slice of no row, then the rows with a slice of that count,
//! and [`shown`] reads from the rows whether one shows an active session.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use kestrike::native::hosted::{
    Completion, Counters, Handle, Lent, Outcome, PeerRow, Refusal, Ticket,
};
use kestrike::net::{AdmissionRefusals, FetchReport, OutcomeCounts, SessionObserved, SessionState};

use super::adapter::{Done, Hosted, Loan, Snapshot, Taken};
use super::client::Port;

/// A row that shows nothing, which fills the slice ahead of the handle's copy: the handle
/// writes every row it counts or none, so no answer reads this row.
const BLANK: PeerRow = PeerRow {
    slot: 0,
    admitted: false,
    fault: None,
    session: SessionObserved {
        state: SessionState::Idle,
        activations: 0,
        active: None,
    },
    other_version: None,
};

/// Whether a row of `rows` shows an active session, and `None` for no row: the seam's answer
/// on the handle's peer rows.
pub(crate) fn shown(rows: &[PeerRow]) -> Option<bool> {
    let active = rows.iter().any(|row| row.session.active.is_some());
    (!rows.is_empty()).then_some(active)
}

impl Hosted for Handle {
    type Loan = Lent;
    type Done = Completion;

    fn now_us(&self) -> u64 {
        Handle::now_us(self)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the samples header states the wall clock at the run's start, which a measuring program on a host reads and no simulated code does"
    )]
    fn unix_us(&self) -> u64 {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        since.map_or(0, |since| {
            u64::try_from(since.as_micros()).unwrap_or(u64::MAX)
        })
    }

    fn get(&self, key: [u8; 32], intended_us: u64, deadline_us: u64) -> Result<Ticket, Refusal> {
        let submitted = Handle::get(self, key, intended_us, deadline_us);
        submitted
            .map(|taken| taken.ticket)
            .map_err(|refused| refused.cause)
    }

    fn lend(&self) -> Result<Lent, Refusal> {
        Handle::lend(self).map_err(|refused| refused.cause)
    }

    fn take(&self, ticket: Ticket) -> Taken<Completion> {
        match Handle::take(self, ticket) {
            kestrike::native::hosted::Taken::Pending => Taken::Pending,
            kestrike::native::hosted::Taken::Done(done) => Taken::Done(done),
            kestrike::native::hosted::Taken::Gone => Taken::Gone,
        }
    }

    fn active(&self) -> Option<bool> {
        // The handle counts no row until a turn has finished and its configured endpoints
        // from then on. A second count other than the first is of a first turn that finished
        // between the two calls: the handle then copied no row, and this call answers none.
        let count = Handle::peers(self, &mut []);
        let mut rows = vec![BLANK; count];
        if Handle::peers(self, &mut rows) != count {
            return None;
        }
        shown(&rows)
    }

    fn snapshot(&self) -> Snapshot {
        mapped(&Handle::counters(self))
    }

    fn opening(&self) -> Snapshot {
        mapped(&Handle::counters_opening(self))
    }

    fn poll_cpu_us(&self) -> Option<u64> {
        Handle::poll_cpu_us(self)
    }
}

impl Loan for Lent {
    fn write(&mut self, bytes: &[u8]) -> bool {
        Lent::write(self, bytes)
    }

    fn put(
        self,
        key: [u8; 32],
        version: u64,
        (metadata_len, body_len): (u32, u32),
        ttl_ms: u32,
        intended_us: u64,
        deadline_us: u64,
    ) -> Result<Ticket, Refusal> {
        let submitted = Lent::put(
            self,
            key,
            version,
            metadata_len,
            body_len,
            ttl_ms,
            intended_us,
            deadline_us,
        );
        submitted
            .map(|taken| taken.ticket)
            .map_err(|refused| refused.cause)
    }
}

impl Done for Completion {
    fn outcome(&self) -> Outcome {
        Completion::outcome(self)
    }

    fn status(&self) -> Option<u16> {
        Completion::status(self)
    }

    fn endpoint(&self) -> Option<u32> {
        Completion::endpoint(self)
    }

    fn admitted_us(&self) -> Option<u64> {
        Completion::admitted_us(self)
    }

    fn metadata_len(&self) -> u32 {
        Completion::metadata_len(self)
    }

    fn bytes(&self) -> &[u8] {
        Completion::bytes(self)
    }
}

/// The handle's counters as the seam's snapshot. The port's six counts and the instant of
/// their read stand as the handle gives them, a count the port did not give absent. Every
/// other count but the three named below as having no name stands under its field path, with
/// an array's places numbered from zero, and a member that is absent gives no name: a counter
/// the handle does not have is never a zero.
/// `last_failure` is an error number, `link` a state and `key_epoch` a key's epoch, and none of
/// them is a count, so none has a name. The request driver's counts of the puts and the
/// invalidates that an engine refused at admission and of the puts' waits for a source slot
/// have no name either: the seam names the three members and hands none of them on. The count
/// of the polling thread's turns stands as the
/// snapshot's turns and the longest turn of the open span as its longest turn, as the handle
/// states it or states none, each under no name. The thread's CPU time is no member of the
/// handle's counters, and the seam takes it apart from the snapshot. Each pattern
/// names every field of its type, so a member
/// that the handle's snapshot gains is a member this function names.
pub(crate) fn mapped(counters: &Counters) -> Snapshot {
    let Counters {
        fetch,
        refusals,
        entries_in_use,
        busy,
        late_results,
        strangers,
        received,
        stale,
        bw_in_allowance_exceeded,
        bw_out_allowance_exceeded,
        pps_allowance_exceeded,
        conntrack_allowance_exceeded,
        linklocal_allowance_exceeded,
        rx_missed,
        port_read_us,
        failed_polls,
        last_failure: _,
        port_resets,
        port_recoveries,
        link: _,
        poll_turns,
        poll_longest_us,
        key_epoch: _,
        rekeys_decided,
        put_refusals: _,
        invalidate_refusals: _,
        put_source_waits: _,
    } = *counters;
    let mut names = BTreeMap::from([
        ("entries_in_use".to_owned(), entries_in_use),
        ("busy".to_owned(), busy),
        ("late_results".to_owned(), late_results),
        ("strangers".to_owned(), strangers),
        ("received".to_owned(), received),
        ("stale".to_owned(), stale),
        ("rekeys_decided".to_owned(), rekeys_decided),
    ]);
    for (name, count) in [
        ("failed_polls", failed_polls),
        ("port_resets", port_resets),
        ("port_recoveries", port_recoveries),
    ] {
        if let Some(count) = count {
            names.insert(name.to_owned(), count);
        }
    }
    if let Some(report) = fetch {
        let FetchReport {
            get_retries,
            ack_retries,
            gap_acks,
            parked_answers,
            reordered,
            dropped,
            data_pressure,
            outcomes,
            gets_per_datagram,
            first_send_us,
            first_sends,
        } = report;
        let OutcomeCounts {
            complete,
            missing,
            pressure,
            failed,
            incomplete,
            timed_out,
            cancelled,
            session_ended,
        } = outcomes;
        let single = [
            ("get_retries", get_retries),
            ("ack_retries", ack_retries),
            ("gap_acks", gap_acks),
            ("parked_answers", parked_answers),
            ("reordered", reordered),
            ("dropped", dropped),
            ("data_pressure", data_pressure),
            ("outcomes.complete", complete),
            ("outcomes.missing", missing),
            ("outcomes.pressure", pressure),
            ("outcomes.failed", failed),
            ("outcomes.incomplete", incomplete),
            ("outcomes.timed_out", timed_out),
            ("outcomes.cancelled", cancelled),
            ("outcomes.session_ended", session_ended),
            ("first_send_us", first_send_us),
        ];
        let arrays = [
            ("gets_per_datagram", &gets_per_datagram[..]),
            ("first_sends", &first_sends[..]),
        ];
        for (name, count) in single {
            names.insert(format!("fetch.{name}"), count);
        }
        for (name, counts) in arrays {
            for (at, count) in counts.iter().enumerate() {
                names.insert(format!("fetch.{name}.{at}"), *count);
            }
        }
    }
    if let Some(counts) = refusals {
        let AdmissionRefusals {
            no_session,
            receive_pressure,
            request_pressure,
            unrouted,
        } = counts;
        for (name, count) in [
            ("no_session", no_session),
            ("receive_pressure", receive_pressure),
            ("request_pressure", request_pressure),
            ("unrouted", unrouted),
        ] {
            names.insert(format!("refusals.{name}"), count);
        }
    }
    Snapshot {
        counters: names,
        port: Port {
            bw_in_allowance_exceeded,
            bw_out_allowance_exceeded,
            pps_allowance_exceeded,
            conntrack_allowance_exceeded,
            linklocal_allowance_exceeded,
            rx_missed_frames: rx_missed,
        },
        port_read_us,
        turns: Some(poll_turns),
        longest_us: Some(poll_longest_us),
    }
}
