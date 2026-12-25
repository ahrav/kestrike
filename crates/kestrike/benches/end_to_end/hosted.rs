//! The handle's side of the adapter's seam: each call of the seam that reaches a cache is one
//! call of the hosted client's handle, a snapshot is the handle's counters under their names
//! with the port's six counts and the instant of their read, and the wall clock is the host's.
//!
//! The handle's snapshot holds no row for a peer and no count of its polling thread's turns.
//! So this side answers no peer row and no count of turns, and each becomes one mapped member
//! where the handle's snapshot gains it.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use kestrike::native::hosted::{Completion, Counters, Handle, Lent, Outcome, Refusal, Ticket};
use kestrike::net::{AdmissionRefusals, FetchReport, OutcomeCounts};

use super::adapter::{Done, Hosted, Loan, Snapshot, Taken};
use super::client::Port;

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
        None
    }

    fn snapshot(&self) -> Snapshot {
        mapped(&Handle::counters(self))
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
/// other count stands under its field path, with an array's places numbered from zero, and a
/// member that is absent gives no name: a counter the handle does not have is never a zero.
/// `last_failure` is an error number and no count, so it has no name. The handle counts no
/// turn of its polling thread. Each pattern names every field of its type, so a member that
/// the handle's snapshot gains is a member this function names.
pub(crate) fn mapped(counters: &Counters) -> Snapshot {
    let Counters {
        fetch,
        refusals,
        entries_in_use,
        busy,
        late_results,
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
    } = *counters;
    let mut names = BTreeMap::from([
        ("entries_in_use".to_owned(), entries_in_use),
        ("busy".to_owned(), busy),
        ("late_results".to_owned(), late_results),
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
        turns: None,
    }
}
