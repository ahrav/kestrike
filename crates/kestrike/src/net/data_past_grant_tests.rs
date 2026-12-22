//! A command ahead reads while the client still drains the current command's
//! fragments, and its bytes wait in the request's own buffer until the grant reaches them.
//!
//! The history runs on the owner's transfer core reading one command ahead. One command is two
//! fragments of 8192 bytes. The session's window is four fragments, so it admits both commands,
//! and the GET grants fragments 0 and 1, the first command's. Both commands' chunks arrive, so the
//! second command's bytes are in the request's buffer while the grant stops at fragment 2. Each
//! ACK then names a grant below its base plus the window, so a frame the grant holds back is one
//! the window would admit. The scenario judges first sends only: every poll is at time 0, before
//! any retry interval, so no frame is a retransmission.

use super::frame::{Header, Kind};
use super::owner_tests::payload;
use super::requests::RequestId;
use super::serve::{GetOutcome, Manifest, ReadEnd};
use super::serve_tests::{Core, ack, get, session};

type Chunk = Box<[u8]>;

/// Bytes of one fragment and of one read command, which is two fragments.
const FRAGMENT: usize = 8192;
const COMMAND: usize = 2 * FRAGMENT;

/// Two commands, four fragments, no metadata.
const MANIFEST: Manifest = Manifest {
    allocation: 7,
    metadata_len: 0,
    body_len: 2 * COMMAND as u32,
};

/// A sent frame: its kind, fragment index and payload bytes.
#[derive(Debug, PartialEq, Eq)]
struct Sent {
    kind: Kind,
    index: u32,
    bytes: Vec<u8>,
}

/// Everything one poll at time 0 hands to the transport.
fn poll(core: &mut Core<Chunk>) -> Vec<Sent> {
    let mut sent = Vec::new();
    core.poll(0, 64, |frames| {
        frames
            .map(|out| {
                sent.push(Sent {
                    kind: out.header.kind,
                    index: out.header.index,
                    bytes: [out.payload[0].bytes(), out.payload[1].bytes()].concat(),
                });
            })
            .count()
    });
    sent
}

#[unit_fixture]
fn kinds(sent: &[Sent]) -> Vec<(Kind, u32)> {
    sent.iter().map(|frame| (frame.kind, frame.index)).collect()
}

/// The frames of the poll after one ACK, and of one more poll.
type AfterAck = (Vec<Sent>, Vec<Sent>);

/// What the history observed, read after it ran.
#[derive(Debug, Default)]
struct Seen {
    /// Whether `wants_grant` admitted the command ahead while the first command was outstanding.
    ahead_admitted: bool,
    /// Whether each chunk was taken into the request's buffer.
    chunks_taken: [bool; 2],
    /// Chunks the request retained once both arrived.
    retained_before_polls: usize,
    /// The frames of the first poll after both chunks arrived, and of the poll after it.
    first: Vec<Sent>,
    second: Vec<Sent>,
    /// Chunks the request retained after those polls.
    retained_after_polls: usize,
    /// For each ACK `(base, grant)` in order: the frames of the poll after it, and of one more poll.
    after_ack: Vec<AfterAck>,
    /// Chunks retained after the last ACK, and whether the request ended.
    retained_at_end: usize,
    ended: bool,
    /// ACKs the core refused and counted as stale, read after the last ACK.
    stale_acks: u64,
}

/// Runs the history: a GET that grants `grant` fragments under a window of `window`, the command
/// ahead granted and both chunks delivered, two polls, then each ACK of `acks` followed by two
/// polls.
fn history(window: u32, grant: u32, acks: &[(u32, u32)]) -> (Seen, Vec<u8>) {
    let mut core: Core<Chunk> = Core::reading_ahead(1);
    let request: Header = get(1, 0, grant);
    let GetOutcome::Read { id, .. } = core.get(session(window), &request, 0) else {
        panic!("premise: the GET opens a new request");
    };
    let id: RequestId = id;
    core.read_started(id);
    // A seeded payload: no two fragments carry the same bytes, so a fragment sent with another's shows.
    let data = payload(2 * COMMAND, 1109);
    let mut seen = Seen {
        ahead_admitted: core.wants_grant(id),
        ..Seen::default()
    };
    core.granted(id);
    seen.chunks_taken[0] = core.chunk(
        id,
        MANIFEST,
        0..COMMAND as u64,
        data[..COMMAND].into(),
        &[],
        0,
    );
    seen.chunks_taken[1] = core.chunk(
        id,
        MANIFEST,
        COMMAND as u64..2 * COMMAND as u64,
        data[COMMAND..].into(),
        &[],
        0,
    );
    core.read_done(id, ReadEnd::Complete(MANIFEST), 0);
    seen.retained_before_polls = core.retained(id);
    seen.first = poll(&mut core);
    seen.second = poll(&mut core);
    seen.retained_after_polls = core.retained(id);
    for &(base, grant) in acks {
        core.ack(session(window), &ack(&request, &MANIFEST, base, grant), 0);
        let released = poll(&mut core);
        let again = poll(&mut core);
        seen.after_ack.push((released, again));
    }
    seen.retained_at_end = core.retained(id);
    seen.ended = core.is_ended(id);
    seen.stale_acks = core.report().stale_acks;
    (seen, data)
}

#[unit_fixture]
/// The premises of a history: the command ahead was admitted, both commands' bytes are in the
/// request's buffer before the first poll, and each fragment of `data` differs from every other.
fn premises(seen: &Seen, data: &[u8]) {
    let fragments: Vec<&[u8]> = data.chunks(FRAGMENT).collect();
    assert!(
        (0..fragments.len()).all(|at| !fragments[at + 1..].contains(&fragments[at])),
        "premise: no two fragments of the payload carry the same bytes"
    );
    assert!(
        seen.ahead_admitted,
        "premise: wants_grant admits the command ahead of the first"
    );
    assert_eq!(
        seen.chunks_taken,
        [true, true],
        "premise: the request takes both chunks"
    );
    assert_eq!(
        seen.retained_before_polls, 2,
        "premise: both chunks are in the request's buffer before the first poll"
    );
}

/// The DATA frame of fragment `index` over `data`.
fn fragment(index: u32, data: &[u8]) -> Sent {
    let at = index as usize * FRAGMENT;
    Sent {
        kind: Kind::Data,
        index,
        bytes: data[at..at + FRAGMENT].to_vec(),
    }
}

/// With a grant that covers exactly the first command's fragments, the core sends START and
/// fragments 0 and 1 and nothing of the command ahead, whose chunk stays retained. Each ACK that
/// raises the grant by one fragment then releases exactly that fragment, with the bytes that
/// waited in the buffer, and the ACK of every fragment sends COMPLETE once.
#[test]
fn a_command_read_ahead_past_the_grant_waits_until_each_ack_grants_its_fragments() {
    let (seen, data) = history(4, 2, &[(1, 3), (2, 4), (4, 5)]);
    premises(&seen, &data);
    assert_eq!(
        kinds(&seen.first),
        [(Kind::Start, 0), (Kind::Data, 0), (Kind::Data, 1)],
        "under a grant of 2 the first poll sends START and the first command's two \
         fragments; a DATA frame of fragment 2 or 3 is the command ahead sent past the grant"
    );
    assert_eq!(
        seen.first[1..],
        [0, 1].map(|index| fragment(index, &data)),
        "each fragment of the first command carries its bytes while the command ahead waits"
    );
    assert_eq!(
        kinds(&seen.second),
        [],
        "the next poll sends nothing while the grant stays at 2"
    );
    assert_eq!(
        seen.retained_after_polls, 2,
        "the command ahead's chunk waits in the request's buffer"
    );
    let (released, again) = &seen.after_ack[0];
    assert_eq!(
        (released, kinds(again)),
        (&vec![fragment(2, &data)], vec![]),
        "the ACK that raises the grant to 3 releases fragment 2 alone, with its bytes"
    );
    let (released, again) = &seen.after_ack[1];
    assert_eq!(
        (released, kinds(again)),
        (&vec![fragment(3, &data)], vec![]),
        "the ACK that raises the grant to 4 releases fragment 3 alone, with its bytes"
    );
    let (released, again) = &seen.after_ack[2];
    assert_eq!(
        (kinds(released), kinds(again)),
        (vec![(Kind::Complete, 4)], vec![]),
        "the ACK of every fragment completes the transfer, and COMPLETE leaves once"
    );
    assert_eq!(
        (seen.retained_at_end, seen.ended),
        (0, true),
        "the acknowledged chunks left the buffer and the request ended"
    );
}

/// An ACK that receipts the first command's fragments and leaves the grant at 2 releases nothing,
/// though its base plus the window reaches both waiting fragments. One ACK that then raises the
/// grant over both releases both, in order. The core accepts both ACKs: a refused ACK releases
/// nothing either, and leaves the base where it was.
#[test]
fn one_ack_that_grants_both_waiting_fragments_releases_them_in_order() {
    let (seen, data) = history(4, 2, &[(2, 2), (2, 4)]);
    premises(&seen, &data);
    assert_eq!(
        kinds(&seen.first),
        [(Kind::Start, 0), (Kind::Data, 0), (Kind::Data, 1)],
        "under a grant of 2 the first poll sends nothing of the command ahead"
    );
    assert_eq!(
        seen.first[1..],
        [0, 1].map(|index| fragment(index, &data)),
        "each fragment of the first command carries its bytes while the command ahead waits"
    );
    assert_eq!(kinds(&seen.second), [], "and the next poll nothing");
    let (released, again) = &seen.after_ack[0];
    assert_eq!(
        (kinds(released), kinds(again)),
        (vec![], vec![]),
        "the ACK that receipts fragments 0 and 1 and keeps the grant at 2 releases nothing"
    );
    let (released, again) = &seen.after_ack[1];
    assert_eq!(
        (released, kinds(again)),
        (&vec![fragment(2, &data), fragment(3, &data)], vec![]),
        "the ACK that raises the grant to 4 releases fragments 2 and 3, in order"
    );
    assert_eq!(
        seen.stale_acks, 0,
        "the core accepted both ACKs, so the first moved the base to 2 at a grant of 2: an ACK the \
         core refuses as stale releases nothing either"
    );
}

/// The control: the same steps under a grant that reaches both commands send every fragment in
/// the first poll, so in the histories above the grant alone held the command ahead back.
#[test]
fn the_same_steps_under_a_grant_of_both_commands_send_every_fragment_at_once() {
    let (seen, data) = history(4, 4, &[]);
    premises(&seen, &data);
    assert_eq!(
        kinds(&seen.first),
        [
            (Kind::Start, 0),
            (Kind::Data, 0),
            (Kind::Data, 1),
            (Kind::Data, 2),
            (Kind::Data, 3)
        ],
        "a grant of 4 reaches the command ahead's fragments"
    );
    assert_eq!(
        seen.first[1..],
        [0, 1, 2, 3].map(|index| fragment(index, &data)),
        "each fragment carries its bytes"
    );
    assert_eq!(kinds(&seen.second), [], "and nothing is left to send");
}
