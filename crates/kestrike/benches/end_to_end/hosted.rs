//! The handle's side of the adapter's seam: each call of the seam that reaches a cache is one
//! call of the hosted client's handle, but for the peer rows, which take two; a snapshot is the
//! handle's counters under their names with the port's six counts, the instant of their read,
//! the count of the polling thread's turns and the longest turn of the span that an opening
//! snapshot began; the polling thread's CPU time is read from that thread's own clock, which
//! the host keeps and the handle does not give; and the wall clock is the host's.
//!
//! Invariant owned by this file:
//!
//! - THE CPU TIME IS THE NAMED THREAD'S OWN: [`thread_cpu_us`] reads the CPU-time clock of the
//!   one thread of this process that carries the name the runtime gives its polling thread,
//!   and no clock of the calling thread, of the process or of the wall. Where the process has
//!   no thread of that name, or more than one, it gives no reading, and a reading that was
//!   not taken is never a zero.
//!
//! The handle copies its peer rows into a slice the caller sizes and answers their count. So
//! this side asks the count with a slice of no row, then the rows with a slice of that count,
//! and [`shown`] reads from the rows whether one shows an active session.

use std::collections::BTreeMap;
use std::fs;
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

/// The name the hosted client's runtime gives the thread that turns its poll. The program
/// starts one hosted client, so one thread of the process carries it.
const POLLING_THREAD: &str = "kestrike-client";

/// The directory in which Linux lists the threads of the calling process, each under its
/// thread id with its name in the file `comm`.
const TASKS: &str = "/proc/self/task";

/// The CPU time, in microseconds, that the one thread of this process named `name` has run,
/// read from that thread's own CPU-time clock. THE CPU TIME IS THE NAMED THREAD'S OWN: the
/// answer is `None` where no thread of the process carries the name or more than one does,
/// since a thread carries its maker's name until it takes its own, and where the list of
/// threads or the clock cannot be read. A thread that ends between the list and the read of
/// its name is passed over.
///
/// Linux names the CPU-time clock of a thread by the thread's id: the complement of the id
/// above the low three bits, which hold 6 for the scheduler's clock of one thread. It is the
/// clock id that `pthread_getcpuclockid` answers for the thread, formed here from the id
/// since the runtime keeps the thread's handle.
pub(crate) fn thread_cpu_us(name: &str) -> Option<u64> {
    let mut named = None;
    for task in fs::read_dir(TASKS).ok()? {
        let task = task.ok()?;
        let Ok(held) = fs::read_to_string(task.path().join("comm")) else {
            continue;
        };
        if held.strip_suffix('\n') != Some(name) {
            continue;
        }
        if named.is_some() {
            return None;
        }
        named = Some(task.file_name().to_str()?.parse::<libc::pid_t>().ok()?);
    }
    let clock: libc::clockid_t = (!named? << 3) | 6;
    let mut read = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `read` is a `timespec` that this frame owns and that stays valid for the write
    // of one for the whole call, and the call keeps no pointer behind its return. The clock
    // id is a number that the kernel resolves at the call and holds to a thread of the
    // caller's own process, so no memory rests on its being valid: for an id whose thread has
    // ended, or that names no thread of this process, the call fails and writes nothing.
    #[expect(
        clippy::disallowed_methods,
        reason = "the samples file states the CPU time of the hosted client's polling thread, which a measuring program on a host reads from that thread's clock and no simulated code does"
    )]
    let failed = unsafe { libc::clock_gettime(clock, &raw mut read) };
    if failed != 0 {
        return None;
    }
    let whole = u64::try_from(read.tv_sec).ok()?.checked_mul(1_000_000)?;
    whole.checked_add(u64::try_from(read.tv_nsec).ok()? / 1_000)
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
        thread_cpu_us(POLLING_THREAD)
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
/// `last_failure` is an error number, `link` a state and `key_epoch` a key's epoch, and none of
/// them is a count, so none has a name. The count of the polling thread's turns stands as the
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
