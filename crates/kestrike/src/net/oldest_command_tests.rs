//! A request may have its read's next command granted only while "the client's grant admits
//! the read's first fragment not yet read: the oldest outstanding command's, or the new command's when none
//! is outstanding".
//!
//! A `ServeCore` that reads one command ahead serves one GET whose chunks hold one fragment each. The
//! test follows the read as an owner does: `read_started` for the first command, `get_granted` after
//! each `wants_grant` that answers true, and `chunk` for each delivery, in payload order. It counts the
//! outstanding commands itself and asks `wants_grant` at five points:
//!
//! 1. the command for fragment 0 is outstanding: a command ahead is granted;
//! 2. two commands are outstanding: none is granted, by the command count;
//! 3. fragment 0 arrived and the command for fragment 1 is outstanding: the command for fragment 2 is granted;
//! 4. fragment 1 arrived: two chunks and one command fill the three buffers, so none is granted;
//! 5. the core sent its fragments and the client acknowledged fragment 0 without raising its grant: one chunk
//!    and one command are left, so the command count and the buffer bound admit another command, and the
//!    oldest outstanding command starts at fragment 2.
//!
//! Point 5 is the one under test. Under a grant of two fragments the oldest outstanding command starts at the
//! grant, outside it, and no command is granted until an ACK raises the grant to three. The control runs the
//! same steps under a grant of three fragments, which admits fragment 2, and the command is granted at point
//! 5. The two runs differ in the grant alone, so the refusal is the grant clause's.
//!
//! Each run decides what it saw into plain values and the test asserts last.

use crate::storage::EngineBudget;

use super::frame::Kind;
use super::geometry::{BUFFERS_PER_READ, FRAGMENT_LEN};
use super::requests::RequestTable;
use super::serve::{GetOutcome, Manifest};
use super::serve_tests::{CONFIG, Core, ack, get, payload, session};
use super::served::Request;

/// The session's window, above every grant a run uses.
const WINDOW: u32 = 8;

/// Commands a core that reads one command ahead keeps outstanding or granted for one request.
const COMMANDS: u32 = 2;

/// What one run showed.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// Whether the core took each of the two chunks.
    taken: [bool; 2],
    /// `wants_grant` at points 1 to 4.
    followed: [bool; 4],
    /// The DATA fragments the core sent before the ACK of fragment 0.
    sent: Vec<u32>,
    /// At point 5: the chunks the request retains and the commands the test counts outstanding.
    left: (usize, u32),
    /// `wants_grant` at point 5, under the first grant.
    at_first_grant: bool,
    /// `wants_grant` after an ACK that raises the grant by one fragment and acknowledges nothing more.
    at_raised_grant: bool,
}

/// Follows one GET's read under a first grant of `grant` fragments through the five points.
fn follow(grant: u32) -> Seen {
    let table = RequestTable::<Request<Box<[u8]>>>::new(4, 2, 2);
    let mut core = Core::new(CONFIG, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20)).unwrap();
    core.read_ahead(1);
    let request = get(1, 0, grant);
    let GetOutcome::Read { id, .. } = core.get(session(WINDOW), &request, 0) else {
        panic!("the core admits a new GET");
    };
    let fragment = u64::from(FRAGMENT_LEN);
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 8 * FRAGMENT_LEN,
    };
    let chunk = || payload(FRAGMENT_LEN as usize).into_boxed_slice();
    // The commands outstanding or granted, as the test issues and completes them.
    let mut commands = 0;
    core.read_started(id);
    commands += 1;
    let mut followed = [false; 4];
    let mut taken = [false; 2];

    followed[0] = core.wants_grant(id);
    if followed[0] {
        core.granted(id);
        commands += 1;
    }
    followed[1] = core.wants_grant(id);
    taken[0] = core.chunk(id, manifest, 0..fragment, chunk(), &[], 0);
    commands -= 1;
    followed[2] = core.wants_grant(id);
    if followed[2] {
        core.granted(id);
        commands += 1;
    }
    taken[1] = core.chunk(id, manifest, fragment..2 * fragment, chunk(), &[], 0);
    commands -= 1;
    followed[3] = core.wants_grant(id);

    let mut sent = Vec::new();
    core.poll(0, 64, |frames| {
        frames
            .map(|out| {
                if out.header.kind == Kind::Data {
                    sent.push(out.header.index);
                }
            })
            .count()
    });
    core.ack(session(WINDOW), &ack(&request, &manifest, 1, grant), 0);
    let left = (core.retained(id), commands);
    let at_first_grant = core.wants_grant(id);
    core.ack(session(WINDOW), &ack(&request, &manifest, 1, grant + 1), 0);
    let at_raised_grant = core.wants_grant(id);
    Seen {
        taken,
        followed,
        sent,
        left,
        at_first_grant,
        at_raised_grant,
    }
}

/// The premises both runs share: the core took both chunks, granted the commands of points 1 and 3 and
/// refused at points 2 and 4, sent fragment 0 before its ACK, and at point 5 one chunk and one command are
/// left, so neither the command count nor the buffer bound refuses there.
fn assert_followed(seen: &Seen) {
    assert_eq!(seen.taken, [true; 2], "the core took both chunks: {seen:?}");
    assert_eq!(
        seen.followed,
        [true, false, true, false],
        "a command ahead at points 1 and 3, none at two commands or three buffers: {seen:?}"
    );
    assert!(
        seen.sent.contains(&0),
        "the ACK acknowledges a fragment the core sent: {seen:?}"
    );
    let (chunks, commands) = seen.left;
    assert_eq!(
        (chunks, commands),
        (1, 1),
        "one chunk and one command are left: {seen:?}"
    );
    assert!(
        commands < COMMANDS && chunks as u32 + commands < BUFFERS_PER_READ + COMMANDS - 1,
        "the command count and the buffer bound admit another command: {seen:?}"
    );
}

/// "the client's grant admits the read's first fragment not yet read: the oldest outstanding
/// command's". Under a grant of two fragments the one outstanding command starts at fragment 2, so no command
/// is granted although one command and one chunk leave room for it; an ACK that raises the grant to three
/// fragments and releases nothing lets it go.
#[test]
fn no_command_is_granted_while_the_oldest_outstanding_one_starts_at_the_grant() {
    let seen = follow(2);
    assert_followed(&seen);
    assert!(
        !seen.at_first_grant,
        "the oldest outstanding command starts at fragment 2, outside the grant of 2: {seen:?}"
    );
    assert!(
        seen.at_raised_grant,
        "the grant of 3 admits fragment 2: {seen:?}"
    );
}

/// The same steps under a grant of three fragments: at the same point, with the same chunk and command left,
/// the oldest outstanding command starts inside the grant and the next command is granted.
#[test]
fn a_command_is_granted_while_the_oldest_outstanding_one_starts_inside_the_grant() {
    let seen = follow(3);
    assert_followed(&seen);
    assert!(
        seen.at_first_grant,
        "the oldest outstanding command starts at fragment 2, inside the grant of 3: {seen:?}"
    );
    assert!(
        seen.at_raised_grant,
        "a higher grant still admits it: {seen:?}"
    );
}
