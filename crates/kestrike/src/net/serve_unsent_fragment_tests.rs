//! A live GET whose delivered fragment is unsent and inside the client's grant, on a peer whose pacer
//! holds a token for every frame of a batch and under an unshaped shaper with no refused frame waiting, has
//! that fragment staged by the next poll. Each test drives a real `ServeCore`, composed as the owner
//! composes it (`serve_tests::Core`), over an object of three fragments under a grant of eight.
//!
//! `a_fragment_delivered_after_an_idle_poll_is_staged_by_the_next_poll`:
//! the first chunk holds fragment 0 alone. One poll stages START and DATA 0, and a second poll stages
//! nothing, so the request is left with no frame to send. The second chunk, fragment 1, is then delivered,
//! and the next call is a poll: no ACK, tick, duplicate GET or grant comes between them. That one poll must
//! stage DATA 1 with the chunk's bytes.
//!
//! `fragments_delivered_before_the_first_poll_are_staged_by_it` is the control: the same request, chunks
//! and sender, with both chunks delivered before the first poll, which stages START, DATA 0 and DATA 1.
//!
//! Premises, checked first in the first test: the GET is admitted as a read; both chunks are
//! taken; the first poll stages exactly START and DATA 0; the second poll stages nothing; the request is
//! not ended. The core is built from `serve_tests::CONFIG` (a pacing burst of 1,000 frames) with a batch of
//! 128, no `control` call ever shapes it, and the sender takes every frame it is offered, so the pacer,
//! the shaper and the batch's room cannot be what defers the fragment.
//!
//! Each test computes what the polls staged into plain values, drops the core, and asserts last, so a
//! failed check ends in the test's own result line.

use crate::storage::EngineBudget;

use super::frame::Kind;
use super::requests::{RequestId, RequestTable};
use super::serve::{GetOutcome, Manifest};
use super::serve_tests::{CONFIG, Core, get, payload, session};
use super::served::Request;

type Chunk = Box<[u8]>;

/// Bytes of one fragment.
const FRAGMENT: usize = 8192;
/// The object: three fragments, the last short.
const OBJECT: usize = 20_000;
/// The client's grant and window, above the object's three fragments.
const GRANT: u32 = 8;

const MANIFEST: Manifest = Manifest {
    allocation: 7,
    metadata_len: 1000,
    body_len: 19_000,
};

/// One staged frame: its kind, fragment index and payload bytes.
type Staged = (Kind, u32, Vec<u8>);

#[unit_fixture]
/// A core for two peers with a batch of 128 frames and four windows per chunk.
fn core() -> Core<Chunk> {
    let table = RequestTable::<Request<Chunk>>::new(4, 2, 2);
    Core::new(CONFIG, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20)).expect("a funded core")
}

/// Admits the GET and starts its read, or `None` when the core answers anything but a read.
fn started(core: &mut Core<Chunk>) -> Option<RequestId> {
    let GetOutcome::Read { id, .. } = core.get(session(GRANT), &get(1, 0, GRANT), 0) else {
        return None;
    };
    core.read_started(id);
    Some(id)
}

#[unit_fixture]
/// Delivers fragment `index` of `data` as one verified chunk and returns whether the core took it.
fn deliver(core: &mut Core<Chunk>, id: RequestId, data: &[u8], index: usize) -> bool {
    let range = index * FRAGMENT..data.len().min((index + 1) * FRAGMENT);
    core.chunk(
        id,
        MANIFEST,
        range.start as u64..range.end as u64,
        data[range].into(),
        &[],
        0,
    )
}

/// One poll with room for 64 frames whose sender takes every frame the core stages.
fn poll(core: &mut Core<Chunk>) -> Vec<Staged> {
    let mut staged = Vec::new();
    core.poll(0, 64, |frames| {
        frames
            .map(|out| {
                let bytes = [out.payload[0].bytes(), out.payload[1].bytes()].concat();
                staged.push((out.header.kind, out.header.index, bytes));
            })
            .count()
    });
    staged
}

#[unit_fixture]
/// The kind and fragment index of each staged frame.
fn kinds(staged: &[Staged]) -> Vec<(Kind, u32)> {
    staged
        .iter()
        .map(|(kind, index, _)| (*kind, *index))
        .collect()
}

#[test]
fn a_fragment_delivered_after_an_idle_poll_is_staged_by_the_next_poll() {
    let data = payload(OBJECT);
    let mut core = core();
    let id = started(&mut core);
    let (first_taken, first_poll, idle_poll, live, second_taken, next_poll) = match id {
        Some(id) => {
            let first_taken = deliver(&mut core, id, &data, 0);
            let first_poll = poll(&mut core);
            let idle_poll = poll(&mut core);
            let live = !core.is_ended(id);
            // Nothing comes between this delivery and the poll after it.
            let second_taken = deliver(&mut core, id, &data, 1);
            let next_poll = poll(&mut core);
            (
                first_taken,
                first_poll,
                idle_poll,
                live,
                second_taken,
                next_poll,
            )
        }
        None => (false, Vec::new(), Vec::new(), false, false, Vec::new()),
    };
    drop(core);

    assert!(id.is_some(), "premise: the GET is admitted as a read");
    assert!(first_taken, "premise: the core takes the first chunk");
    assert_eq!(
        kinds(&first_poll),
        [(Kind::Start, 0), (Kind::Data, 0)],
        "premise: the first poll stages START and fragment 0"
    );
    assert!(
        idle_poll.is_empty(),
        "premise: a poll with no new chunk leaves the request with nothing to send: {:?}",
        kinds(&idle_poll)
    );
    assert!(live, "premise: the request is live");
    assert!(second_taken, "premise: the core takes the second chunk");

    assert_eq!(
        kinds(&next_poll),
        [(Kind::Data, 1)],
        "the poll after the delivery stages the delivered fragment"
    );
    assert_eq!(
        next_poll[0].2,
        data[FRAGMENT..2 * FRAGMENT],
        "the staged DATA carries the delivered chunk's bytes"
    );
}

#[test]
fn fragments_delivered_before_the_first_poll_are_staged_by_it() {
    let data = payload(OBJECT);
    let mut core = core();
    let id = started(&mut core);
    let (taken, first_poll) = match id {
        Some(id) => {
            let taken = deliver(&mut core, id, &data, 0) && deliver(&mut core, id, &data, 1);
            (taken, poll(&mut core))
        }
        None => (false, Vec::new()),
    };
    drop(core);

    assert!(id.is_some(), "premise: the GET is admitted as a read");
    assert!(taken, "premise: the core takes both chunks");
    assert_eq!(
        kinds(&first_poll),
        [(Kind::Start, 0), (Kind::Data, 0), (Kind::Data, 1)],
        "one poll stages START and both delivered fragments"
    );
    assert_eq!(
        [&first_poll[1].2[..], &first_poll[2].2[..]].concat(),
        data[..2 * FRAGMENT],
        "the staged DATA carries the delivered bytes in order"
    );
}
