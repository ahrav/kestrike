//! A logical end of a served request stops
//! every send except a queued ERROR at once and drops every retained chunk no device reads.
//!
//! One request on the owner's transfer core retains two chunks whose device hold the scenario controls
//! through the flag each `Tx` shares: the first chunk no device reads, the second a device reads. One poll
//! sends START and the first DATA fragment, so the second fragment is granted and still unsent. The request
//! then ends logically, by its deadline, by a failed read or by a CANCEL.
//!
//! What the scenario reads after the end: the frames of three polls (at most the one ERROR of a deadline or a
//! failed read, none after a CANCEL, and no START, DATA or COMPLETE); the request's retained chunk count and
//! the strong count of each flag (the chunk no device reads is dropped at the end, the device-held chunk
//! stays); what `release_drained` releases under a drain predicate that holds (nothing while the device
//! reads); and, once the hold ends, what a reap and the next `release_drained` return.
//!
//! Two counterparts run the same steps without the fault. In one no device reads either chunk, so the end drops
//! both and the request releases as soon as its ERROR is sent. In the other the request does not end, so the
//! next poll sends the granted fragment and both chunks stay.
//!
//! Each test computes what the core did into a plain value inside `episode`, which drops the core before it
//! returns, and asserts last.

use std::cell::Cell;
use std::rc::Rc;

use crate::storage::EngineBudget;

use super::frame::{Header, Kind, Status};
use super::requests::RequestTable;
use super::serve::{GetOutcome, Manifest, ReadEnd};
use super::serve_tests::{CONFIG, Core, Tx, get, payload, session};
use super::served::Request;

/// The client's window and its GET's initial grant, in fragments: both delivered fragments are granted.
const WINDOW: u32 = 4;
/// One chunk is one fragment long.
const CHUNK: u64 = 8192;
/// The time of the GET, the chunks and the first poll.
const START_US: u64 = 0;
/// The request's deadline: the GET's `remaining_ms` of 100 after `START_US`.
const DEADLINE_US: u64 = 100_000;
/// The time of a failed read or a CANCEL, before the deadline and before the first retry.
const EARLY_US: u64 = 10;

/// How the request ends logically, or that it does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// A tick at the request's deadline.
    Deadline,
    /// The read ends failed with a device error.
    FailedRead,
    /// The client's CANCEL under the request's key.
    Cancel,
    /// No end: the request keeps running.
    None,
}

/// What one episode did.
#[derive(Debug)]
struct Seen {
    /// Whether each chunk was accepted.
    delivered: [bool; 2],
    /// Retained chunks before the end.
    retained_before: usize,
    /// Strong counts of the two flags before the end: the scenario's own and one per retained chunk.
    shares_before: [usize; 2],
    /// Kind and index of each frame the poll before the end sent.
    sent_before: Vec<(Kind, u32)>,
    /// Whether the request is ended after the end step.
    ended: bool,
    /// Retained chunks right after the end step.
    retained_at_end: usize,
    /// Strong counts of the two flags right after the end step.
    shares_at_end: [usize; 2],
    /// Kind, index and status of each frame the three polls after the end step sent.
    sent_after: Vec<(Kind, u32, u16)>,
    /// What `release_drained` released under a predicate that holds, after those polls.
    released_while_held: u32,
    /// What a reap returned while the device hold, if any, lasted.
    reaped_while_held: u32,
    /// Retained chunks after that release and that reap.
    retained_while_held: usize,
    /// What a reap returned once no device read a chunk.
    reaped_after_return: u32,
    /// Retained chunks after that reap.
    retained_after_return: usize,
    /// Strong counts of the two flags after that reap.
    shares_after_return: [usize; 2],
    /// What `release_drained` released under a predicate that holds, after that reap.
    released_after_return: u32,
}

/// Sends what one poll at `now_us` offers, up to `budget` frames, and returns each frame's kind, index and
/// status.
fn poll(core: &mut Core<Tx>, now_us: u64, budget: usize) -> Vec<(Kind, u32, u16)> {
    let mut sent = Vec::new();
    core.poll(now_us, budget, |frames| {
        frames
            .map(|out| {
                sent.push((out.header.kind, out.header.index, out.header.status));
            })
            .count()
    });
    sent
}

#[unit_fixture]
/// Runs one request that retains two chunks, the second read by a device when `device_reads` is set, sends
/// START and the first fragment, ends the request as `end` says, polls three times, and then lets the device
/// return its chunk.
fn episode(end: End, device_reads: bool) -> Seen {
    let table = RequestTable::<Request<Tx>>::new(4, 2, 2);
    let mut core = Core::<Tx>::new(
        CONFIG,
        table,
        2,
        128,
        START_US,
        4,
        &mut EngineBudget::new(1 << 20),
    )
    .unwrap();
    let request = get(1, 0, WINDOW);
    let outcome = core.get(session(WINDOW), &request, START_US);
    let GetOutcome::Read { id, .. } = outcome else {
        panic!("premise: a new GET starts a read");
    };
    core.read_started(id);
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: (4 * CHUNK) as u32,
    };
    // The first chunk: no device reads it. The second: a device reads it while its flag is set.
    let flags = [Rc::new(Cell::new(false)), Rc::new(Cell::new(device_reads))];
    let shares =
        |flags: &[Rc<Cell<bool>>; 2]| [Rc::strong_count(&flags[0]), Rc::strong_count(&flags[1])];
    let first = core.chunk(
        id,
        manifest,
        0..CHUNK,
        Tx(payload(CHUNK as usize).into(), flags[0].clone()),
        &[],
        START_US,
    );
    core.granted(id);
    let second = core.chunk(
        id,
        manifest,
        CHUNK..2 * CHUNK,
        Tx(payload(CHUNK as usize).into(), flags[1].clone()),
        &[],
        START_US,
    );
    let retained_before = core.retained(id);
    let shares_before = shares(&flags);
    // START and the first fragment go out; the second fragment stays granted and unsent.
    let sent_before = poll(&mut core, START_US, 2)
        .into_iter()
        .map(|(kind, index, _)| (kind, index))
        .collect();
    let after_us = match end {
        End::Deadline => {
            core.tick(DEADLINE_US);
            DEADLINE_US
        }
        End::FailedRead => {
            core.read_done(id, ReadEnd::Failed(Status::DeviceError), EARLY_US);
            EARLY_US
        }
        End::Cancel => {
            core.cancel(
                session(WINDOW),
                &Header {
                    kind: Kind::Cancel,
                    ..request
                },
                EARLY_US,
            );
            EARLY_US
        }
        End::None => EARLY_US,
    };
    let ended = core.is_ended(id);
    let retained_at_end = core.retained(id);
    let shares_at_end = shares(&flags);
    let mut sent_after = Vec::new();
    for poll_at in 0..3 {
        sent_after.extend(poll(&mut core, after_us + poll_at, 64));
    }
    let released_while_held = core.release_drained(|_| true);
    let reaped_while_held = core.reap();
    let retained_while_held = core.retained(id);
    // The device returns its chunk.
    flags[1].set(false);
    let reaped_after_return = core.reap();
    let retained_after_return = core.retained(id);
    let shares_after_return = shares(&flags);
    let released_after_return = core.release_drained(|_| true);
    drop(core);
    Seen {
        delivered: [first, second],
        retained_before,
        shares_before,
        sent_before,
        ended,
        retained_at_end,
        shares_at_end,
        sent_after,
        released_while_held,
        reaped_while_held,
        retained_while_held,
        reaped_after_return,
        retained_after_return,
        shares_after_return,
        released_after_return,
    }
}

#[unit_fixture]
/// The premises every episode shares: the request retains both chunks, each shared with the scenario's
/// flag, and the poll before the end sends START and the first fragment only.
fn premises(seen: &Seen) {
    assert_eq!(
        seen.delivered,
        [true, true],
        "premise: both chunks are accepted: {seen:?}"
    );
    assert_eq!(
        (seen.retained_before, seen.shares_before),
        (2, [2, 2]),
        "premise: the request retains both chunks before its end: {seen:?}"
    );
    assert_eq!(
        seen.sent_before,
        [(Kind::Start, 0), (Kind::Data, 0)],
        "premise: the poll before the end sends START and the first fragment, so the second fragment \
         is granted and unsent: {seen:?}"
    );
}

#[unit_fixture]
/// What a logical end with a device reading the second chunk shows: only `error` is sent after it, the
/// chunk no device reads is dropped at the end, and the device-held chunk stays and keeps the request
/// draining until the device returns it and a reap drops it.
fn the_end_stops_sends_and_keeps_only_the_device_held_chunk(seen: &Seen, error: Option<Status>) {
    premises(seen);
    assert!(seen.ended, "premise: the request ended logically: {seen:?}");
    let errors: Vec<(Kind, u32, u16)> = error
        .map(|status| (Kind::Error, 0, status as u16))
        .into_iter()
        .collect();
    assert_eq!(
        seen.sent_after
            .iter()
            .map(|frame| (frame.0, frame.2))
            .collect::<Vec<_>>(),
        errors
            .iter()
            .map(|frame| (frame.0, frame.2))
            .collect::<Vec<_>>(),
        "after the end the polls send the queued ERROR, if any, and no START, DATA or COMPLETE: {seen:?}"
    );
    assert_eq!(
        (seen.retained_at_end, seen.shares_at_end),
        (1, [1, 2]),
        "the end drops the chunk no device reads and keeps the chunk a device reads: {seen:?}"
    );
    assert_eq!(
        (
            seen.released_while_held,
            seen.reaped_while_held,
            seen.retained_while_held
        ),
        (0, 0, 1),
        "while the device reads its chunk the request keeps draining under a drain predicate that \
         holds, and a reap drops nothing: {seen:?}"
    );
    assert_eq!(
        (
            seen.reaped_after_return,
            seen.retained_after_return,
            seen.shares_after_return
        ),
        (1, 0, [1, 1]),
        "once the device returns the chunk a reap drops it and the request stops holding: {seen:?}"
    );
    assert_eq!(
        seen.released_after_return, 1,
        "the request releases after the reap: {seen:?}"
    );
}

/// A request that ends by its deadline sends only its TimedOut ERROR, drops the chunk no device reads at
/// the end, and keeps the device-held chunk, and with it its slot, until the device returns it.
#[test]
fn a_deadline_end_sends_only_its_error_and_keeps_the_device_held_chunk_until_reaped() {
    let seen = episode(End::Deadline, true);
    the_end_stops_sends_and_keeps_only_the_device_held_chunk(&seen, Some(Status::TimedOut));
}

/// A request whose read fails sends only the read's ERROR, drops the chunk no device reads at the end, and
/// keeps the device-held chunk, and with it its slot, until the device returns it.
#[test]
fn a_failed_read_end_sends_only_its_error_and_keeps_the_device_held_chunk_until_reaped() {
    let seen = episode(End::FailedRead, true);
    the_end_stops_sends_and_keeps_only_the_device_held_chunk(&seen, Some(Status::DeviceError));
}

/// A cancelled request sends nothing more, drops the chunk no device reads at the end, and keeps the
/// device-held chunk, and with it its slot, until the device returns it.
#[test]
fn a_cancel_end_sends_nothing_and_keeps_the_device_held_chunk_until_reaped() {
    let seen = episode(End::Cancel, true);
    the_end_stops_sends_and_keeps_only_the_device_held_chunk(&seen, None);
}

/// The counterpart without a device hold: the same deadline end drops both chunks at once, so the request
/// releases as soon as its ERROR is sent and no reap finds a holder.
#[test]
fn a_deadline_end_with_no_device_reading_drops_both_chunks_and_releases_after_its_error() {
    let seen = episode(End::Deadline, false);
    premises(&seen);
    assert!(seen.ended, "premise: the request ended logically: {seen:?}");
    assert_eq!(
        seen.sent_after
            .iter()
            .map(|frame| (frame.0, frame.2))
            .collect::<Vec<_>>(),
        [(Kind::Error, Status::TimedOut as u16)],
        "after the end the polls send the queued ERROR only: {seen:?}"
    );
    assert_eq!(
        (seen.retained_at_end, seen.shares_at_end),
        (0, [1, 1]),
        "the end drops both chunks: {seen:?}"
    );
    assert_eq!(
        (
            seen.released_while_held,
            seen.reaped_while_held,
            seen.reaped_after_return
        ),
        (1, 0, 0),
        "the request releases once its ERROR is sent, and no reap finds a holder: {seen:?}"
    );
    assert_eq!(
        (
            seen.retained_after_return,
            seen.shares_after_return,
            seen.released_after_return
        ),
        (0, [1, 1], 0),
        "nothing is left to drop or release: {seen:?}"
    );
}

/// The counterpart without an end: the request keeps running, the next poll sends the granted fragment, and
/// both chunks stay retained, device-held or not, since the client has acknowledged neither.
#[test]
fn a_request_that_does_not_end_sends_its_granted_fragment_and_keeps_both_chunks() {
    let seen = episode(End::None, true);
    premises(&seen);
    assert!(!seen.ended, "the request still runs: {seen:?}");
    assert_eq!(
        seen.sent_after,
        [(Kind::Data, 1, 0)],
        "the granted fragment is sent: {seen:?}"
    );
    assert_eq!(
        (
            seen.retained_at_end,
            seen.shares_at_end,
            seen.retained_while_held
        ),
        (2, [2, 2], 2),
        "both chunks stay retained: {seen:?}"
    );
    assert_eq!(
        (
            seen.released_while_held,
            seen.reaped_while_held,
            seen.reaped_after_return
        ),
        (0, 0, 0),
        "a running request is not released and no reap drops an unacknowledged chunk: {seen:?}"
    );
    assert_eq!(
        (
            seen.retained_after_return,
            seen.shares_after_return,
            seen.released_after_return
        ),
        (2, [2, 2], 0),
        "the device's return changes nothing for a chunk the client has not acknowledged: {seen:?}"
    );
}
