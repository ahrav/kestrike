//! The cases of the two pipes: frames over pipes of the module's own making, written through [`write`] and
//! [`send`] and as raw bytes, and read through [`next`] and through a relay; the child's side of the pipes
//! ([`sink`], [`Ends`]); and the relay of a cell and of an inbox pipe.

use std::cell::Cell;
use std::fs::File;
use std::io::Write as _;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::time::{Duration, Instant};

use super::super::tests::until;
use super::{
    Ends, HEARD, INBOX_NAME, Inlet, Next, OFFERS, RELAY, Relayed, Untaken, finish, finish_each,
    inbound, next, pipe, relay, relay_each, send, sink, write,
};
use crate::exact_child;
use crate::failover::detect::host::Revalidated;
use crate::failover::records::{Host, VolumeId};
use crate::failover::report::{ENTRY_16, ENTRY_LEN, Ended, Phase};
use crate::failover::retire::Target;
use crate::host::gone::{Gone, Named};
use crate::host::link::{
    INBOX, Inbound, Incarnation, Link, LinkError, NOMINATE_LEN, PEER_LEN, READS, Request, Road,
    STATUS_LEN, STATUS_MOST, Status, StatusCell, VERSION, encode, encode_status,
};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::{BootClock, ServingClock};

thread_local! {
    /// The plant of the control: a reader that reads no frame's version.
    static SKIPS_VERSION: Cell<bool> = const { Cell::new(false) };
}

/// The plant of the inbox pipe's control: a relay that drops a message its inbox refused. It is read on the
/// relay's thread, so it is the process's and no thread's own; the control sets it in a fresh process.
static DROPS_REFUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the control's relay drops what its inbox refused.
pub(super) fn drops_refused() -> bool {
    DROPS_REFUSED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Bounds the fresh process of the case that runs in one, from its spawn.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// For the control's planted reader: `frame` with the link's own version in place of the one it carries.
pub(super) fn versioned(frame: &[u8]) -> Option<Vec<u8>> {
    let mut patched = SKIPS_VERSION.get().then(|| frame.to_vec())?;
    if let Some(version) = patched.get_mut(..2) {
        version.copy_from_slice(&VERSION.to_be_bytes());
    }
    Some(patched)
}

/// A status of the incarnation `incarnation` in `phase`, with nothing observed.
fn status(incarnation: u64, phase: Phase) -> Status {
    let run = (7, Incarnation::new(incarnation).unwrap());
    let volume = VolumeId::new("vol-0a").unwrap();
    Status::idle(Shard::new(1).unwrap(), volume, run, phase)
}

/// The frame of `status`, as the link's encoder writes it.
fn frame(status: &Status) -> Vec<u8> {
    let mut frame = vec![0; STATUS_LEN];
    assert_eq!(encode_status(status, &mut frame), Ok(STATUS_LEN));
    frame
}

/// A new status pipe with its write end as a file.
fn piped() -> (std::io::PipeReader, File) {
    let (read, write) = pipe().unwrap();
    (read, File::from(write))
}

/// The ends of a process whose supervisor named the status pipe `pipe` and no inbox pipe, over a
/// descriptor of their own on that pipe.
fn ends(pipe: &File) -> Ends {
    Ends {
        statuses: pipe.try_clone().unwrap(),
        inlet: None,
    }
}

/// The descriptor's close-on-exec flag.
fn close_on_exec(descriptor: RawFd) -> bool {
    // SAFETY: `fcntl` with `F_GETFD` takes its arguments by value and reads the descriptor's flags.
    let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFD) };
    assert!(flags >= 0, "{}", std::io::Error::last_os_error());
    flags & libc::FD_CLOEXEC != 0
}

/// Publishes `status` to `cell`, again where a take holds the cell.
fn published_to(cell: &StatusCell, status: Status) {
    until("the publication", || cell.publish(status).then_some(()));
}

/// Waits for `read` to read closed. A process that another case forked holds a copy of each descriptor of
/// this process until its exec, so a write end that this case has dropped can stand open for that long.
fn closed(read: &mut std::io::PipeReader) {
    until("the pipe's close", || match next(read) {
        Next::Closed => Some(()),
        Next::Empty => None,
        Next::Frame(frame) => panic!("a frame behind the last one: {frame:?}"),
    });
}

/// A status written as a frame reads back as the status it was, each frame by one read and in the order of
/// the writes; a pipe with no frame reads empty, and one whose write end is closed reads closed behind its
/// last frame.
#[test]
fn a_status_written_as_a_frame_reads_back_whole_and_in_order() {
    let (mut read, mut pipe) = piped();
    assert_eq!(next(&mut read), Next::Empty);
    let starting = status(5, Phase::Starting);
    let serving = Status {
        io: 3,
        completions: 9,
        pending: 1,
        read_age_us: Some(40),
        ..status(5, Phase::Serving)
    };
    write(&starting, &mut pipe).unwrap();
    write(&serving, &mut pipe).unwrap();
    assert_eq!(next(&mut read), Next::Frame(Ok(Box::new(starting))));
    assert_eq!(next(&mut read), Next::Frame(Ok(Box::new(serving))));
    assert_eq!(next(&mut read), Next::Empty);
    write(&serving, &mut pipe).unwrap();
    drop(pipe);
    assert_eq!(next(&mut read), Next::Frame(Ok(Box::new(serving))));
    closed(&mut read);
}

/// The judge of the frames a reader cannot read: each row is written to a pipe as one write and read back
/// by one read, and the judge names the first row that read otherwise than the row states.
fn refused_rows() -> Result<(), String> {
    let (mut read, mut pipe) = piped();
    let whole = frame(&status(5, Phase::Serving));
    let mut long = whole.clone();
    long.extend([0; 40]);
    let mut foreign = whole.clone();
    foreign[..2].copy_from_slice(&(READS.1 + 1).to_be_bytes());
    let entry_at = STATUS_LEN - ENTRY_LEN - 8;
    let mut newest = whole[..entry_at].to_vec();
    newest.extend([0; ENTRY_16]);
    newest.extend(&whole[entry_at + ENTRY_LEN..]);
    newest[..2].copy_from_slice(&READS.1.to_be_bytes());
    assert_eq!(newest.len(), STATUS_MOST);
    let mut peer = vec![0; PEER_LEN];
    assert_eq!(
        encode(&Inbound::Peer { read_at: Some(1) }, VERSION, &mut peer),
        Ok(PEER_LEN)
    );
    let rows = [
        (
            "a frame one byte short",
            &whole[..STATUS_LEN - 1],
            Err(LinkError::Length),
        ),
        ("a frame 40 bytes long", &long[..], Err(LinkError::Length)),
        (
            "a frame of another link version",
            &foreign[..],
            Err(LinkError::Version),
        ),
        (
            "a message that is no status",
            &peer[..],
            Err(LinkError::Kind),
        ),
        (
            "a frame of the newest link version the decoder reads",
            &newest[..],
            Ok(()),
        ),
        ("a whole frame behind them", &whole[..], Ok(())),
    ];
    for (what, bytes, stated) in rows {
        assert_eq!(pipe.write(bytes).unwrap(), bytes.len());
        let Next::Frame(decoded) = next(&mut read) else {
            return Err(format!("{what} is one frame of the pipe"));
        };
        let decoded = decoded.map(drop);
        if decoded != stated {
            return Err(format!("{what} reads {stated:?}: it read {decoded:?}"));
        }
    }
    match next(&mut read) {
        Next::Empty => Ok(()),
        left => Err(format!("the rows leave the pipe empty: it held {left:?}")),
    }
}

/// A frame that is cut short, one that is too long and one of a link version the decoder does not read are
/// each refused with the decoder's error, a message that is no status is refused as one, and the frame
/// behind them reads whole: a refused frame takes nothing of the next.
#[test]
fn a_truncated_an_oversized_and_a_foreign_version_frame_are_each_refused_and_the_next_frame_reads()
{
    assert_eq!(refused_rows(), Ok(()));
}

/// Control: a reader that reads no frame's version takes the frame of another version as a status, and the
/// judge of the refused rows names that row.
#[test]
fn control_a_reader_that_skips_the_version_fails_the_foreign_version_row() {
    SKIPS_VERSION.set(true);
    let judged = refused_rows();
    SKIPS_VERSION.set(false);
    let refusal = "a frame of another link version reads Err(Version): it read Ok(())";
    assert_eq!(judged, Err(refusal.to_owned()));
}

/// The child's side takes a descriptor of its own on the write end its starter left open under a number,
/// writes frames through it and marks that number close-on-exec; it refuses a standard stream's number, a
/// number that names no open descriptor, a pipe's read end and the write end of a pipe that lacks packet
/// mode, the flag that does not wait, or both. The case clears the close-on-exec flag of a descriptor, as a
/// starter does in its forked child, so it runs in a fresh process of the test executable, where no other
/// case starts a process that would take the descriptor with it.
#[test]
fn the_child_s_side_takes_the_write_end_by_its_number_and_refuses_any_other_descriptor() {
    exact_child::run(
        "bind::supervise::frames::tests::the_child_s_side_takes_the_write_end_by_its_number_and_refuses_any_other_descriptor",
        CHILD_DEADLINE,
        by_number,
    );
}

/// The body of the case of the child's side.
fn by_number() {
    let (mut read, theirs) = pipe().unwrap();
    let number = theirs.as_raw_fd();
    // The starter leaves the number open across the exec: it clears the flag in the forked child.
    // SAFETY: `fcntl` with `F_SETFD` takes its arguments by value and sets the flags of a descriptor this
    // case owns.
    assert_eq!(unsafe { libc::fcntl(number, libc::F_SETFD, 0) }, 0);
    assert!(!close_on_exec(number));
    let mut own = sink(number).unwrap();
    assert_ne!(own.as_raw_fd(), number);
    assert!(close_on_exec(number) && close_on_exec(own.as_raw_fd()));
    let serving = status(8, Phase::Serving);
    write(&serving, &mut own).unwrap();
    assert_eq!(next(&mut read), Next::Frame(Ok(Box::new(serving))));
    // The pipe ends once both descriptors of its write end are closed.
    drop(theirs);
    assert_eq!(next(&mut read), Next::Empty);
    drop(own);
    assert_eq!(next(&mut read), Next::Closed);

    let invalid = |refused: std::io::Result<File>| refused.unwrap_err().kind();
    let standard = sink(libc::STDERR_FILENO);
    assert_eq!(invalid(standard), std::io::ErrorKind::InvalidInput);
    let closed = sink(RawFd::MAX).unwrap_err();
    assert_eq!(closed.raw_os_error(), Some(libc::EBADF));
    let (read, theirs) = pipe().unwrap();
    let reads = sink(read.as_raw_fd());
    assert_eq!(invalid(reads), std::io::ErrorKind::InvalidInput);
    drop(theirs);
    let (_stream, plain) = std::io::pipe().unwrap();
    let plain = OwnedFd::from(plain);
    let unpacketed = sink(plain.as_raw_fd());
    assert_eq!(invalid(unpacketed), std::io::ErrorKind::InvalidInput);
    // A pipe with one of a status pipe's two flags is refused as one with neither: packet mode whose ends
    // wait, and ends that do not wait with no packet mode.
    for one in [libc::O_DIRECT, libc::O_NONBLOCK] {
        let mut ends: [libc::c_int; 2] = [-1; 2];
        // SAFETY: `ends` is storage for the two descriptor numbers `pipe2` writes, and it outlives the call.
        let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | one) };
        assert_eq!(made, 0, "a pipe under the flag {one:#o}");
        // SAFETY: `pipe2` returned 0, so the two numbers are new descriptors that no other value owns.
        let (_read, write) =
            unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
        let half = sink(write.as_raw_fd());
        assert_eq!(invalid(half), std::io::ErrorKind::InvalidInput, "{one:#o}");
    }
}

/// The relay writes each status its cell holds as a frame, in the order of the publications it took, and
/// returns once its publisher has dropped the sender. The status the publisher left in the cell and the final
/// status it kept out of the cell are then written as the last two frames, in that order.
#[test]
fn the_relay_writes_each_status_of_its_cell_and_the_publisher_s_last_statuses_follow_its_end() {
    let (mut read, pipe) = piped();
    let link = Link::default();
    let cell = link.status.clone();
    let (publishing, published) = std::sync::mpsc::channel();
    let mut framed = |what: &str| {
        until(what, || match next(&mut read) {
            Next::Frame(status) => Some(status.unwrap()),
            Next::Empty => None,
            Next::Closed => panic!("{what}: the pipe closed"),
        })
    };
    let (starting, serving) = (status(5, Phase::Starting), status(5, Phase::Serving));
    let (withdrawn, parked) = (status(5, Phase::Withdrawn), status(5, Phase::Parked));
    std::thread::scope(|scope| {
        let (cell, link, ends) = (&cell, &link, ends(&pipe));
        let relayed = scope.spawn(move || relay(link, &ends, published));
        published_to(cell, starting);
        assert_eq!(*framed("the first frame"), starting);
        published_to(cell, serving);
        assert_eq!(*framed("the second frame"), serving);
        drop(publishing);
        relayed.join().unwrap();
    });
    // The publisher's last status stands in the cell behind the relay's end.
    assert!(cell.publish(withdrawn));
    finish(&cell, &ends(&pipe), Some(&parked));
    assert_eq!(*framed("the status the cell held"), withdrawn);
    assert_eq!(*framed("the unpublished status"), parked);
    finish(&cell, &ends(&pipe), None);
    drop(pipe);
    closed(&mut read);
}

/// A cell that holds two statuses at its publisher's end gives both to the pipe: a status of the incarnation
/// and the final status of a bring-up held on a load that ended `collided`, which the cell keeps beside the
/// first and gives behind it. A finish that takes the cell once writes the first frame alone and leaves the
/// hold's final status in the cell.
#[test]
fn the_last_frames_carry_both_statuses_a_cell_holds_at_its_publisher_s_end() {
    use crate::host::agent::tests::{OWN, collided_load_final, record};
    let (mut read, pipe) = piped();
    let cell = StatusCell::default();
    let run = crate::host::link::tests::run(7);
    let wrote = record(1, OWN, None);
    let held = collided_load_final(&wrote, run);
    let recovering = Status::idle(held.shard, held.volume, run, Phase::Recovering);
    assert!(cell.publish(recovering) && cell.publish(held));
    finish(&cell, &ends(&pipe), None);
    let mut framed = || match next(&mut read) {
        Next::Frame(status) => Some(*status.unwrap()),
        Next::Empty | Next::Closed => None,
    };
    assert_eq!(framed(), Some(recovering));
    assert_eq!(framed(), Some(held), "the hold's final status");
    assert_eq!(framed(), None);
    assert!(!cell.waiting(), "a status is left in the cell");
}

fn relayed_of(cells: &[StatusCell]) -> Vec<Relayed<'_>> {
    let named = |at: u32| Named {
        shard: Shard::new(at + 1).unwrap(),
        volume: VolumeId::new(&format!("vol-0123456789abcd2{at}")).unwrap(),
        process: Incarnation::new(3).unwrap(),
    };
    let relayed = |(at, cell)| Relayed {
        cell,
        named: named(at),
    };
    (0..).zip(cells).map(relayed).collect()
}

fn own(relayed: &Relayed<'_>, phase: Phase) -> Status {
    let run = (7, Incarnation::new(5).unwrap());
    Status::idle(relayed.named.shard, relayed.named.volume, run, phase)
}

#[test]
fn the_relay_of_two_owners_offers_the_end_of_one_again_each_period_and_never_as_serving() {
    let (mut read, pipe) = piped();
    let cells = [StatusCell::default(), StatusCell::default()];
    let owners = relayed_of(&cells);
    let (publishing, published) = std::sync::mpsc::channel();
    let mut framed = |what: &str| {
        until(what, || match next(&mut read) {
            Next::Frame(status) => Some(*status.unwrap()),
            Next::Empty => None,
            Next::Closed => panic!("{what}: the pipe closed"),
        })
    };
    std::thread::scope(|scope| {
        let (owners, ends) = (&owners, ends(&pipe));
        let relaying = scope.spawn(move || relay_each(owners, &ends, published));
        for (cell, relayed) in cells.iter().zip(owners) {
            published_to(cell, own(relayed, Phase::Serving));
            assert_eq!(framed("a first frame"), own(relayed, Phase::Serving));
        }
        let ended = Instant::now();
        cells[0].leave(Some(Gone {
            label: Some(Ended::Fault),
            incarnation: None,
        }));
        for (offer, least) in [(1, 1_900), (2, 2_900), (3, 3_900)] {
            let status = framed("the ended owner's frame");
            assert!(
                ended.elapsed() >= Duration::from_millis(least),
                "offer {offer} at {:?}",
                ended.elapsed()
            );
            assert_eq!(
                (status.volume, status.phase, status.ended),
                (owners[0].named.volume, Phase::Parked, Some(Ended::Fault))
            );
        }
        cells[0].leave(None);
        published_to(&cells[0], own(&owners[0], Phase::Recovering));
        let later = framed("the next start's frame");
        assert_eq!(later, own(&owners[0], Phase::Recovering));
        drop(publishing);
        relaying.join().unwrap();
    });
}

#[test]
fn the_last_frames_of_eight_owners_all_reach_a_reader_that_comes_late() {
    let (mut read, mut pipe) = piped();
    let cells: Vec<StatusCell> = (0..8).map(|_| StatusCell::default()).collect();
    let owners = relayed_of(&cells);
    let mut stood = 0;
    while write(&own(&owners[0], Phase::Serving), &mut pipe).is_ok() {
        stood += 1;
    }
    for (cell, relayed) in cells.iter().zip(&owners) {
        assert!(cell.publish(own(relayed, Phase::Closing)));
    }
    let refused = std::thread::scope(|scope| {
        let (owners, ends) = (&owners, ends(&pipe));
        let finishing = scope.spawn(move || finish_each(owners, &ends));
        std::thread::sleep(Duration::from_millis(100));
        let mut frames = Vec::new();
        until("every frame", || {
            if let Next::Frame(status) = next(&mut read) {
                frames.push(*status.unwrap());
            }
            (frames.len() == stood + 8).then_some(())
        });
        let last: Vec<Status> = frames.split_off(stood);
        let wanted: Vec<Status> = owners.iter().map(|one| own(one, Phase::Closing)).collect();
        assert_eq!(last, wanted);
        finishing.join().unwrap()
    });
    assert!(refused.is_empty(), "{refused:?}");
}

#[test]
fn the_last_frames_stop_at_their_bound_and_name_each_owner_whose_frame_was_not_taken() {
    let bound = RELAY * OFFERS;
    for (gone, kind) in [
        (false, std::io::ErrorKind::WouldBlock),
        (true, std::io::ErrorKind::BrokenPipe),
    ] {
        let (read, mut pipe) = piped();
        let cells = [StatusCell::default(), StatusCell::default()];
        let owners = relayed_of(&cells);
        while write(&own(&owners[0], Phase::Serving), &mut pipe).is_ok() {}
        for (cell, relayed) in cells.iter().zip(&owners) {
            assert!(cell.publish(own(relayed, Phase::Closing)));
        }
        let kept = (!gone).then_some(read);
        let began = Instant::now();
        let refused = finish_each(&owners, &ends(&pipe));
        let took = began.elapsed();
        let refused: Vec<_> = refused
            .iter()
            .map(|(at, error)| (*at, error.kind()))
            .collect();
        assert_eq!(refused, [(0, kind), (1, kind)]);
        assert_eq!(took >= bound, !gone, "{took:?}");
        assert!(took < 4 * bound, "{took:?}");
        drop(kept);
    }
}

/// A nomination of shard 1 that is valid below `until_us`.
fn nomination(until_us: u64) -> Inbound {
    Inbound::Nominate(Revalidated {
        shard: Shard::new(1).unwrap(),
        target: Target {
            generation: ShardGeneration::new(3).unwrap(),
            owner: Host::new(2).unwrap(),
            attempts: 1,
        },
        until_us,
    })
}

/// One reading of the boot clock, which a relay reads a nomination's expiry against.
fn boot_us() -> u64 {
    BootClock::default()
        .now_us()
        .expect("a reading of the boot clock")
}

/// The pipes of a supervised process: the supervisor's read end of the status pipe, its write end of the
/// inbox pipe, and the process's ends of the two.
fn supervised() -> (std::io::PipeReader, File, Ends) {
    let (statuses, status) = pipe().unwrap();
    let (inbox, messages) = pipe().unwrap();
    let ends = Ends {
        statuses: File::from(status),
        inlet: Some(Inlet::over(inbox)),
    };
    (statuses, File::from(messages), ends)
}

/// Runs `body` beside a relay of `link` over `ends`, which ends behind it.
fn relayed_beside(link: &Link, ends: &Ends, body: impl FnOnce()) {
    let (publishing, published) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let relaying = scope.spawn(move || relay(link, ends, published));
        body();
        drop(publishing);
        relaying.join().unwrap();
    });
}

/// What the inbox of `link` holds, taken as its owner's drain takes it.
fn drained(link: &Link) -> Vec<Inbound> {
    let mut held = Vec::new();
    link.inbox.drain(|message| held.push(message));
    held
}

/// The next status frame of `statuses`, once it stands there.
fn next_status(statuses: &mut std::io::PipeReader) -> Status {
    until("a status frame", || match next(statuses) {
        Next::Frame(status) => Some(*status.unwrap()),
        Next::Empty => None,
        Next::Closed => panic!("the status pipe closed"),
    })
}

/// Each message the supervisor's side writes to the inbox pipe reaches the link's inbox through the relay,
/// in the order of the writes, and a nomination that came so is taken with the road `supervisor-pipe`. A
/// relay that read no inbox pipe would leave the inbox empty, and one that delivered through the door of
/// every other road would say `other`.
#[test]
fn a_message_sent_to_the_inbox_pipe_reaches_the_link_s_inbox_in_the_order_of_the_writes_by_the_pipe_s_road()
 {
    let (_statuses, mut messages, ends) = supervised();
    let link = Link::default();
    let far = boot_us() + 600_000_000;
    let peer = Inbound::Peer { read_at: Some(9) };
    let request = Inbound::Request(Request::new(b"ask").unwrap());
    relayed_beside(&link, &ends, || {
        for message in [peer, request, nomination(far)] {
            send(&message, &mut messages).unwrap();
        }
        until("the three messages", || {
            (link.inbox.hold().len() == 3).then_some(())
        });
        assert_eq!(drained(&link), [peer, request, nomination(far)]);
        send(&nomination(far), &mut messages).unwrap();
        let taken = until("the nomination", || link.inbox.nomination());
        assert_eq!(Inbound::Nominate(taken), nomination(far));
        let arrived = link.inbox.arrived().expect("the take's road");
        assert_eq!(
            (arrived.witness, arrived.road),
            (taken, Road::SupervisorPipe)
        );
        assert_eq!(link.inbox.arrived(), None, "a take is said once");
    });
    assert_eq!(ends.inlet.as_ref().map(Inlet::refused), Some(0));
}

/// The controls of the inbox pipe's reader: a frame that is cut short, one that is too long, one of a link
/// version the decoder does not read and a status are each refused by the link's decoder alone, each is
/// one counted refusal, the message behind them arrives, and the count stands in the next status frame the
/// relay writes and in the last frames. A reader that ended on a refused frame would deliver nothing
/// behind it, one that took a frame's prefix would deliver a nomination for the first two rows, and one
/// that counted nothing would write the status as its owner published it.
#[test]
fn a_refused_frame_of_the_inbox_pipe_is_one_counted_refusal_that_the_next_status_frame_states() {
    let (mut statuses, mut messages, ends) = supervised();
    let link = Link::default();
    let mut whole = [0; NOMINATE_LEN];
    let far = boot_us() + 600_000_000;
    assert_eq!(
        encode(&nomination(far), VERSION, &mut whole),
        Ok(NOMINATE_LEN)
    );
    let mut later = whole;
    later[..2].copy_from_slice(&(READS.1 + 1).to_be_bytes());
    let long = [&whole[..], &[0][..]].concat();
    let standby = status(5, Phase::Standby);
    let rows: [(&[u8], LinkError); 4] = [
        (&whole[..NOMINATE_LEN - 1], LinkError::Length),
        (&long, LinkError::Length),
        (&later, LinkError::Version),
        (&frame(&standby), LinkError::Kind),
    ];
    assert_eq!(
        inbound(&whole),
        Ok(nomination(far)),
        "premise: the whole frame reads"
    );
    for (row, refusal) in rows {
        assert_eq!(inbound(row), Err(refusal));
        assert_eq!(messages.write(row).unwrap(), row.len());
    }
    let peer = Inbound::Peer { read_at: Some(3) };
    send(&peer, &mut messages).unwrap();
    relayed_beside(&link, &ends, || {
        until("the message behind the refused frames", || {
            (link.inbox.hold().len() == 1).then_some(())
        });
        assert_eq!(drained(&link), [peer]);
        published_to(&link.status, standby);
        let stated = Status {
            other_version_frames: 4,
            ..standby
        };
        assert_eq!(next_status(&mut statuses), stated);
    });
    assert_eq!(ends.inlet.as_ref().map(Inlet::refused), Some(4));
    let parked = status(5, Phase::Parked);
    assert!(link.status.publish(standby));
    finish(&link.status, &ends, Some(&parked));
    let last = [next_status(&mut statuses), next_status(&mut statuses)];
    assert_eq!(last.map(|status| status.other_version_frames), [4, 4]);
    assert_eq!(
        last.map(|status| status.phase),
        [Phase::Standby, Phase::Parked]
    );
}

/// A nomination that ran out is not delivered: one whose `until_us` the boot clock passed long ago and one
/// whose `until_us` is a reading the clock has just given are dropped at the relay, the message behind them
/// arrives, and neither counts as a refused frame. A relay that delivered whatever decodes would leave a
/// nomination in the inbox beside the message.
#[test]
fn a_nomination_that_ran_out_is_dropped_at_the_relay_and_is_no_refused_frame() {
    let (_statuses, mut messages, ends) = supervised();
    let link = Link::default();
    let peer = Inbound::Peer { read_at: None };
    for message in [nomination(1), nomination(boot_us()), peer] {
        send(&message, &mut messages).unwrap();
    }
    relayed_beside(&link, &ends, || {
        until("the message behind the nominations", || {
            link.inbox.hold().back().copied()
        });
        assert_eq!(drained(&link), [peer]);
    });
    assert_eq!(ends.inlet.as_ref().map(Inlet::refused), Some(0));
}

/// A full inbox loses no nomination and takes the two in their order. The inbox holds as many requests as
/// it takes, so it refuses a nomination; the supervisor's side writes an older nomination and a newer one
/// behind it. While the inbox is full neither is in it. Once the owner's take has emptied it, the takes
/// give the newer nomination, alone or behind the older one, and nothing follows it: the older one never
/// arrives behind the newer. The judge names the first of these that does not hold.
fn full_inbox_takes() -> Result<(), String> {
    let (_statuses, mut messages, ends) = supervised();
    let link = Link::default();
    for nth in 0..INBOX {
        let request = Request::new(&[nth as u8 + 1]).unwrap();
        assert!(link.inbox.deliver(Inbound::Request(request)));
    }
    let far = boot_us() + 600_000_000;
    let (older, newer) = (nomination(far), nomination(far + 1));
    assert!(!link.inbox.deliver(older), "premise: a full inbox refuses");
    let mut judged = Ok(());
    relayed_beside(&link, &ends, || {
        send(&older, &mut messages).unwrap();
        send(&newer, &mut messages).unwrap();
        std::thread::sleep(8 * RELAY);
        let held = link.inbox.hold().clone();
        let requests = |held: &std::collections::VecDeque<Inbound>| {
            held.iter()
                .all(|message| matches!(message, Inbound::Request(_)))
        };
        assert!(held.len() == INBOX && requests(&held), "{held:?}");
        // The owner's take of a wait empties the inbox and finds no nomination in it.
        assert_eq!(link.inbox.nomination(), None);
        let mut takes = Vec::new();
        let bound = Instant::now() + 100 * RELAY;
        while takes.last() != Some(&newer) && Instant::now() < bound {
            takes.extend(link.inbox.nomination().map(Inbound::Nominate));
            std::thread::sleep(RELAY / 4);
        }
        std::thread::sleep(8 * RELAY);
        takes.extend(link.inbox.nomination().map(Inbound::Nominate));
        if takes != [newer] && takes != [older, newer] {
            let gave = takes.len();
            judged = Err(format!(
                "the takes end at the newer nomination, alone or behind the older one: they gave {gave}"
            ));
        }
    });
    assert_eq!(ends.inlet.as_ref().map(Inlet::refused), Some(0));
    judged
}

/// A full inbox loses no nomination ([`full_inbox_takes`]). A relay that read on past a refused message
/// could deliver the two in the other order, and the takes would then end at the older one.
#[test]
fn a_full_inbox_loses_no_nomination_and_the_older_one_never_follows_the_newer() {
    assert_eq!(full_inbox_takes(), Ok(()));
}

/// Control: a relay that drops a message its inbox refused, in the place of holding it for its next turn,
/// loses both nominations at the full inbox, and the judge of the full inbox names the takes that gave
/// none. The plant is the process's, so the control runs in a fresh process of the test executable.
#[test]
fn control_a_relay_that_drops_what_a_full_inbox_refused_fails_the_full_inbox_s_takes() {
    exact_child::run(
        "bind::supervise::frames::tests::control_a_relay_that_drops_what_a_full_inbox_refused_fails_the_full_inbox_s_takes",
        CHILD_DEADLINE,
        || {
            DROPS_REFUSED.store(true, std::sync::atomic::Ordering::Relaxed);
            let judged = full_inbox_takes();
            let refusal =
                "the takes end at the newer nomination, alone or behind the older one: they gave 0";
            assert_eq!(judged, Err(refusal.to_owned()));
        },
    );
}

/// The relay of a process of several owners, none of which has an inbox, reads its inbox pipe and counts
/// each message as refused, a nomination among them, and the first owner's next frame states the count
/// while the second owner's states none. A relay that left the pipe unread would state no count.
#[test]
fn the_relay_of_several_owners_counts_each_message_of_its_inbox_pipe_in_the_first_owner_s_frames() {
    let (mut statuses, mut messages, ends) = supervised();
    let cells = [StatusCell::default(), StatusCell::default()];
    let owners = relayed_of(&cells);
    let far = boot_us() + 600_000_000;
    for message in [Inbound::Peer { read_at: Some(1) }, nomination(far)] {
        send(&message, &mut messages).unwrap();
    }
    let (publishing, published) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let (owners, ends) = (&owners, &ends);
        let relaying = scope.spawn(move || relay_each(owners, ends, published));
        let counted = || ends.inlet.as_ref().map(Inlet::refused) == Some(2);
        until("the two messages' count", || counted().then_some(()));
        for (cell, relayed) in cells.iter().zip(owners) {
            published_to(cell, own(relayed, Phase::Serving));
        }
        let frames = [next_status(&mut statuses), next_status(&mut statuses)];
        let first = frames
            .iter()
            .find(|frame| frame.volume == owners[0].named.volume);
        let second = frames
            .iter()
            .find(|frame| frame.volume == owners[1].named.volume);
        let counts = [first, second].map(|frame| frame.map(|frame| frame.other_version_frames));
        assert_eq!(counts, [Some(2), Some(0)]);
        drop(publishing);
        relaying.join().unwrap();
    });
}

/// The rows of a start's two descriptors. A start that names neither has no ends, and one that names a
/// status pipe alone has the ends of a supervisor that hands on no message: no inlet. A start that names
/// both takes a descriptor of its own on each and marks both numbers close-on-exec. An inbox descriptor
/// with no status descriptor is refused by name, and so is a text that is no number, a standard stream's
/// number, a number that names no open descriptor, the write end of an inbox pipe and the read end of a
/// pipe whose ends wait. The case clears the close-on-exec flag of descriptors, as a starter does in
/// its forked child, so it runs in a fresh process of the test executable.
#[test]
fn a_start_s_ends_are_taken_by_their_numbers_and_half_a_pair_or_another_descriptor_is_refused_by_name()
 {
    exact_child::run(
        "bind::supervise::frames::tests::a_start_s_ends_are_taken_by_their_numbers_and_half_a_pair_or_another_descriptor_is_refused_by_name",
        CHILD_DEADLINE,
        ends_by_number,
    );
}

/// The body of the case of a start's two descriptors.
fn ends_by_number() {
    use std::ffi::OsStr;
    let kept_open = |number: RawFd| {
        // SAFETY: `fcntl` with `F_SETFD` takes its arguments by value and sets the flags of a descriptor
        // this case owns.
        assert_eq!(unsafe { libc::fcntl(number, libc::F_SETFD, 0) }, 0);
    };
    assert!(matches!(Ends::taken(None, None), Ok(None)));
    let (mut statuses, status) = pipe().unwrap();
    let (inbox, theirs) = pipe().unwrap();
    let mut messages = File::from(theirs);
    let numbers = [status.as_raw_fd(), inbox.as_raw_fd()];
    numbers.into_iter().for_each(kept_open);
    let text = numbers[1].to_string();
    let alone = Ends::taken(Some(numbers[0]), None)
        .unwrap()
        .expect("a supervised start");
    assert!(alone.inlet.is_none(), "a status pipe alone names no inbox");
    drop(alone);
    kept_open(numbers[0]);
    let ends = Ends::taken(Some(numbers[0]), Some(OsStr::new(&text)))
        .unwrap()
        .expect("both ends");
    assert!(numbers.into_iter().all(close_on_exec));
    let far = boot_us() + 600_000_000;
    let link = Link::default();
    send(&nomination(far), &mut messages).unwrap();
    relayed_beside(&link, &ends, || {
        let taken = until("the nomination", || link.inbox.nomination());
        assert_eq!(Inbound::Nominate(taken), nomination(far));
        published_to(&link.status, status_of(5));
        assert_eq!(next_status(&mut statuses), status_of(5));
    });
    drop((ends, status, inbox));

    let said = |refused: Result<Option<Ends>, Untaken>| refused.unwrap_err().to_string();
    let named = format!("the inbox descriptor of {INBOX_NAME} is refused: ");
    let half = said(Ends::taken(None, Some(OsStr::new("7"))));
    assert_eq!(
        half,
        format!("{named}the command line names no status descriptor beside it")
    );
    let row = |inbox: &str| {
        let (_statuses, status) = pipe().unwrap();
        kept_open(status.as_raw_fd());
        said(Ends::taken(
            Some(status.as_raw_fd()),
            Some(OsStr::new(inbox)),
        ))
    };
    assert_eq!(
        row("seven"),
        format!("{named}\"seven\" is no descriptor's number")
    );
    let standard = format!("{named}an inbox descriptor stands above the standard streams");
    assert_eq!(row("2"), standard);
    let closed = row(&RawFd::MAX.to_string());
    assert!(
        closed.starts_with(&named) && closed.ends_with("(os error 9)"),
        "{closed}"
    );
    let no_read_end =
        format!("{named}the inbox descriptor is no read end of a pipe that does not wait");
    let (_read, writes) = pipe().unwrap();
    assert_eq!(row(&writes.as_raw_fd().to_string()), no_read_end);
    // A pipe whose ends wait is refused. Packet mode is the write end's flag, which a read end does not
    // show: the read end of a pipe that does not wait and has no packet mode is taken.
    let (plain, _stream) = std::io::pipe().unwrap();
    assert_eq!(
        row(&OwnedFd::from(plain).as_raw_fd().to_string()),
        no_read_end
    );
    let unread = said(Ends::taken(
        Some(libc::STDERR_FILENO),
        Some(OsStr::new(&text)),
    ));
    assert_eq!(
        unread,
        "the status descriptor is refused: a status descriptor stands above the standard streams"
    );
}

/// A status of the incarnation `incarnation` that stands by.
fn status_of(incarnation: u64) -> Status {
    status(incarnation, Phase::Standby)
}
