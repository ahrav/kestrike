//! A poll whose replies fill the batch while a request is marked ready makes the
//! next poll stage requests first, and a requests-first poll hands the next poll back to replies
//! unless the shaper refused its data round, so replies and ready requests alternate under
//! continuous load.
//!
//! Each test runs a real `ServeCore` with a batch of 2 and an unshaped shaper for a fixed number of
//! polls, records what every poll sent into a plain value, and checks the record with one equality.
//! The first test floods the core with one peer's replies while another peer's GET is ready; its
//! control runs the same GET and the same polls without the flood.

use super::datagram::PeerId;
use super::frame::{Kind, Status};
use super::requests::RequestTable;
use super::serve::{GetOutcome, Manifest, ReadEnd};
use super::serve_tests::{CONFIG, Core, get, payload, session};
use crate::storage::EngineBudget;

/// Frames a poll may send: the core's batch.
const BATCH: usize = 2;
/// DATA fragments of the served GET, all inside its grant.
const FRAGMENTS: u32 = 12;
/// Polls each test runs.
const POLLS: u64 = 20;

/// What one poll sent, in the order it staged the frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Poll {
    /// Nothing.
    Idle,
    /// This many replies of the flooding peer and no frame of the GET.
    Replies(usize),
    /// This many frames of the GET first, then this many replies of the flooding peer.
    RequestsFirst(usize, usize),
    /// This many replies of the flooding peer first, then at least one frame of the GET.
    RepliesThenRequests(usize),
}

/// What a run left behind.
#[derive(Debug, PartialEq, Eq)]
struct Run {
    /// What each poll sent, from the first.
    polls: Vec<Poll>,
    /// The GET's frames in the order they were sent: kind and fragment index.
    served: Vec<(Kind, u32)>,
}

/// Starts one GET of `FRAGMENTS` delivered fragments for peer 1 and polls `POLLS` times, one
/// microsecond apart, every send accepted. With `flood`, peer 0 queues a batch of refusals before
/// every poll.
fn run(flood: bool) -> Run {
    let mut core = Core::<Box<[u8]>>::new(
        CONFIG,
        RequestTable::new(4, 2, 2),
        2,
        BATCH as u32,
        0,
        4,
        &mut EngineBudget::new(1 << 20),
    )
    .expect("premise: the core fits its budget");
    let flooding = session(8);
    let served = super::session::Admitted {
        peer: PeerId(1),
        ..session(16)
    };
    let len = FRAGMENTS * super::geometry::FRAGMENT_LEN;
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: len,
    };
    let GetOutcome::Read { id, .. } = core.get(served, &get(1, 0, FRAGMENTS), 0) else {
        panic!("premise: the core admits the GET");
    };
    core.read_started(id);
    let delivered = core.chunk(
        id,
        manifest,
        0..u64::from(len),
        payload(len as usize).into(),
        &[],
        0,
    );
    assert!(delivered, "premise: the core takes the GET's chunk");
    core.read_done(id, ReadEnd::Complete(manifest), 0);
    let mut polls = Vec::new();
    let mut frames = Vec::new();
    for step in 1..=POLLS {
        if flood {
            for _ in 0..BATCH {
                // A grant above the session's window is refused, which queues an ERROR reply.
                let refused = core.get(flooding, &get(2, 0, 9), step);
                assert_eq!(
                    refused,
                    GetOutcome::Refused(Status::InvalidRequest),
                    "premise: the flooding peer's GET is refused"
                );
            }
        }
        let mut sent = Vec::new();
        core.poll(step, 64, |out| {
            out.map(|frame| sent.push((frame.peer, frame.header.kind, frame.header.index)))
                .count()
        });
        let of_get = |frame: &&(PeerId, Kind, u32)| frame.0 == PeerId(1);
        let requests = sent.iter().filter(of_get).count();
        let replies = sent.len() - requests;
        polls.push(match sent.first() {
            None => Poll::Idle,
            Some(first) if first.0 == PeerId(1) => Poll::RequestsFirst(requests, replies),
            Some(_) if requests == 0 => Poll::Replies(replies),
            Some(_) => Poll::RepliesThenRequests(replies),
        });
        frames.extend(sent.iter().filter(of_get).map(|frame| (frame.1, frame.2)));
    }
    core.check_indexes();
    Run {
        polls,
        served: frames,
    }
}

#[unit_fixture]
/// The GET's START and its fragments in order.
fn every_frame() -> Vec<(Kind, u32)> {
    std::iter::once((Kind::Start, 0))
        .chain((0..FRAGMENTS).map(|index| (Kind::Data, index)))
        .collect()
}

/// Under a flood that holds a batch of replies at every poll, the first poll's batch goes to the
/// replies, and from then on every poll that stages the GET's frames first is followed by a poll
/// the replies fill, until the GET has sent its START and every fragment: thirteen frames, two to
/// each of six requests-first polls and the last with one reply behind it. The replies fill every
/// poll after that.
#[test]
fn replies_and_a_ready_request_alternate_poll_by_poll_under_a_reply_flood() {
    let mut polls = Vec::new();
    for _ in 0..6 {
        polls.extend([Poll::Replies(BATCH), Poll::RequestsFirst(BATCH, 0)]);
    }
    polls.extend([Poll::Replies(BATCH), Poll::RequestsFirst(1, 1)]);
    polls.resize(POLLS as usize, Poll::Replies(BATCH));
    assert_eq!(
        run(true),
        Run {
            polls,
            served: every_frame(),
        }
    );
}

/// Control without the flood: the same GET over the same polls sends the same thirteen frames two
/// to a poll in consecutive polls, and the polls after them send nothing.
#[test]
fn the_same_get_without_the_flood_sends_in_consecutive_polls() {
    let mut polls = vec![Poll::RequestsFirst(BATCH, 0); 6];
    polls.push(Poll::RequestsFirst(1, 0));
    polls.resize(POLLS as usize, Poll::Idle);
    assert_eq!(
        run(false),
        Run {
            polls,
            served: every_frame(),
        }
    );
}
