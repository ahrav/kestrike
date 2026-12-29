//! The status pipe's cases: frames over pipes of the module's own making, written through [`write`] and as
//! raw bytes, and read through [`next`]; the child's side of the pipe ([`sink`]); and the relay of a cell.

use std::cell::Cell;
use std::fs::File;
use std::io::Write as _;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::time::Duration;

use super::super::tests::until;
use super::{Next, finish, next, pipe, relay, sink, write};
use crate::exact_child;
use crate::failover::records::VolumeId;
use crate::failover::report::{ENTRY_LEN, Phase, TENURE_ENTRY};
use crate::host::link::{
    Inbound, Incarnation, LinkError, PEER_LEN, READS, STATUS_LEN, STATUS_MOST, Status, StatusCell,
    VERSION, encode, encode_status,
};
use crate::net::ownership::Shard;

thread_local! {
    /// The plant of the control: a reader that reads no frame's version.
    static SKIPS_VERSION: Cell<bool> = const { Cell::new(false) };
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
    newest.extend([0; TENURE_ENTRY]);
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
    let (mut read, mut pipe) = piped();
    let cell = StatusCell::default();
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
        let (cell, pipe) = (&cell, &mut pipe);
        let relayed = scope.spawn(move || relay(cell, pipe, published));
        published_to(cell, starting);
        assert_eq!(*framed("the first frame"), starting);
        published_to(cell, serving);
        assert_eq!(*framed("the second frame"), serving);
        drop(publishing);
        relayed.join().unwrap();
    });
    // The publisher's last status stands in the cell behind the relay's end.
    assert!(cell.publish(withdrawn));
    finish(&cell, &mut pipe, Some(&parked));
    assert_eq!(*framed("the status the cell held"), withdrawn);
    assert_eq!(*framed("the unpublished status"), parked);
    finish(&cell, &mut pipe, None);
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
    let (mut read, mut pipe) = piped();
    let cell = StatusCell::default();
    let run = crate::host::link::tests::run(7);
    let wrote = record(1, OWN, None);
    let held = collided_load_final(&wrote, run);
    let recovering = Status::idle(held.shard, held.volume, run, Phase::Recovering);
    assert!(cell.publish(recovering) && cell.publish(held));
    finish(&cell, &mut pipe, None);
    let mut framed = || match next(&mut read) {
        Next::Frame(status) => Some(*status.unwrap()),
        Next::Empty | Next::Closed => None,
    };
    assert_eq!(framed(), Some(recovering));
    assert_eq!(framed(), Some(held), "the hold's final status");
    assert_eq!(framed(), None);
    assert!(!cell.waiting(), "a status is left in the cell");
}
