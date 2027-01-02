//! The supervisor's shell: the loop of the parent process that runs the supervisor core of one volume. It
//! gives the core the events it reads, the clock's readings, each child's end and a stop request, and carries
//! out each output the core answers with: it starts the next incarnation as its child, forwards a stop to
//! the running child and exits. It writes the two record files of its state directory as it goes, and gives
//! the host agent it built behind its one read a turn in each of its own, which leaves the latest sealed
//! report in the state directory's report file and whose messages the shell writes to the running child's
//! inbox pipe.
//!
//! Invariants owned by this module:
//!
//! - CORE-DECIDES: every start, every backoff and the exit are outputs of `host::supervise::Core`, which this
//!   loop steps and does not change. The shell decides when to read its clock and its child, and nothing of
//!   the policy. It gives the core a status event for each status of the running child it takes from that
//!   child's status pipe, ahead of the child's end, so the core reads an incarnation that published
//!   `Serving` as having served. Which ends start the backoff over and which double it is the core's rule
//!   (`Core::end` of `host::supervise`): its count of ends starts over behind an incarnation that served,
//!   behind a planned end and behind a run longer than the restart grace.
//!   The shell marks the end as planned when the caller's table classifies the child's exit code
//!   as [`Exited::planned`].
//! - ONE-END-A-START: each start the core asks for is answered with one end, built by the keeper's
//!   constructor in one function (`Shell::end`) with the incarnation that start carried. The end of a child
//!   comes from the wait through that child's own descriptor. A start that made no child is answered at
//!   once, under the label the start carried, so the volume's last exit label stands for the start behind
//!   it.
//! - REAPED-BEFORE-NEXT: a child's end reaches the core only behind the wait that returned its status, which
//!   reaps it. The core starts nothing before that end, so no start of this shell finds an earlier child of
//!   it in the process table.
//! - DESCRIPTOR-ONLY: the shell signals a child through its process descriptor and by no process ID, and the
//!   one signal it sends is `SIGTERM`, for the core's forwarded stop. It sends no `SIGKILL`: a child that
//!   does not end on its stop request is ended by its unit's stop timeout. A forward the kernel refuses,
//!   other than for a child that has already ended, is sent again at each turn of the loop until the wait
//!   reads the child's end. The core is told nothing of a refused forward: it waits for the end that names
//!   the child, which is the one event that moves it. One call of [`supervise`] runs the whole loop, so a
//!   child's descriptor is opened, polled, signalled, waited through and closed on the thread of that call,
//!   which is what `descriptor`'s rule on the calling thread's descriptor table asks of its caller.
//! - FAILURE-ENDS-THE-SHELL: a child the shell holds no descriptor of, a refused `poll` and a refused wait
//!   each end the supervision with an error, and the shell signals nothing on that way out. A child that
//!   still stands then takes the signal its launch asked the kernel for at its starter's end, and the unit's
//!   control group ends what remains ahead of the unit's next start. A wait that an interruption cut short
//!   is no refusal: the shell waits again. The error's return drops the child's descriptor and the lock of
//!   the state directory, so the caller ends its process and calls no more ([`supervise`]).
//! - LAST-END: where the caller's table reads a child's exit code as the volume's last end under this
//!   supervisor, the shell gives the core that end as every other and then asks it to stop, once no
//!   hand-over is pending, so no child starts behind it. A last end wins over a stop: where a stop was
//!   asked and the child it reached exits with such a code, the supervision ends as by that last end.
//! - STATUSES-OF-THE-RUNNING-CHILD: a frame of the child's status pipe counts where it reads as a status
//!   (`frames`) that names the supervision's volume and the incarnation the child was started as. The shell
//!   publishes that status to the volume's cell, writes the record's `status` line for the child's first
//!   status, for each change of its phase and for a `Withdrawn` status under another withdrawal label than
//!   the child's last line, gives the core the status and keeps of it what the child's
//!   end reads: its phase, and the status itself only where the cell refused it. The withdrawal label of
//!   a line is that of an entry that is the status's own, by the host agent's rule (`Agent::own_entry` of
//!   `host::agent`): the link's decoder holds an entry's fields to their tables and not to its status, so a
//!   status can carry an entry of another volume, shard or tenure, whose label reaches no line and is no
//!   label of the child's. Such a status is published as it came, and the agent that takes it leaves
//!   its entry out of each report it seals while the status is fresh and counts it there, at the seal and
//!   not at the receipt (`entries_refused`). A frame the reader
//!   refuses, and a status of another volume or incarnation, is dropped with a line on the error stream:
//!   the pipe stays open, the next read takes the next frame, and the child is not ended for it. The first
//!   frame of a child that is refused for its link version is told to the supervision's agent as well, by
//!   the supervised volume and the incarnation the child was started as (LATEST-INSTALLED of `agent`). A
//!   publication the cell refuses is dropped while the child runs: the child's next status replaces it.
//! - HAND-OVER-BY-THE-KEEPER: behind an exit by status that the wait returned, the shell gives the keeper,
//!   as the final status the core's hand-over publishes, the child's newest status only where the cell
//!   refused it when it came and its phase is `Held`, `Closing` or `Parked`. So the shell publishes no
//!   status twice, an earlier status never follows a later one into the cell, and no status of a phase
//!   behind which a host agent counts an owner's silence (`Starting`, `Recovering`, `Standby`, `Serving`,
//!   `Withdrawn`: GRACE-SUM of the core) is published behind its incarnation's end, where it would start
//!   that count again for a process that has ended. A refused status of such a phase is dropped with its
//!   child, a final status the owner built under one among them, and the next child's first status states
//!   the end by its label. A death by signal leaves no status, so no hand-over opens and the cell keeps the
//!   status it held. That status is what the child's frames of that turn published; it stands in the cell
//!   at the wait, and the supervision's agent, where it has one, takes it behind the wait and the reading of
//!   the end's time. For each
//!   publish the core asks for, the
//!   shell publishes the status the keeper hands out for that incarnation, unchanged, and answers with what
//!   the cell said. It compares no status with
//!   an exit label: the label of an end is the one the caller's table gives the exit code. Behind an end
//!   whose label and whose final status differ, an owner whose last status says held and whose exit names
//!   a fault among them, the cell reads the final status until the agent's take or the next child's first
//!   status, and that status carries the end's label.
//! - AGENT-TURN: where the supervision built an agent (`agent`), the shell gives it a turn behind each
//!   `poll` of the loop, in a turn with a child behind that child's frames, and a turn ahead of every
//!   start, once the tick that asks the core for it is due. In the turn that reaps a child the agent's turn
//!   stands behind the wait and the reading of the end's time and ahead of the end's handing to the core:
//!   at the wait the cell holds what that turn's frames published, and the time that turn's install takes
//!   is no part of the child's run as the core reads it. The turn ahead of a start stands ahead of the one
//!   reading of the clock that the core takes for the start's spacing and for the tick that dates it, so
//!   the time that turn's install takes is no part of that start's run either. An install of a turn with a
//!   child that reaps nothing stands inside the reading of a run: it delays the reading of the child's end
//!   by the time it takes, as every other write of a turn
//!   does. So such an install can move, by its own length, what the core reads from a run's length
//!   (`Core::end` of `host::supervise`): its answer to a planned end at the roll's least period of 50 s,
//!   which backs off nothing behind a run of that length and the first backoff behind a shorter one, and
//!   its count of ends, which starts over behind a run longer than the restart grace of 60 s. An install of
//!   a turn with no child, in the loop's rest, stands in no run: behind the reading of the last end's time
//!   and ahead of the tick that dates the next start. It changes neither run's length nor the backoff the
//!   core chose. Where an install behind a `poll` runs past the backoff's end it delays that tick by as
//!   long, and a stop asked meanwhile is read ahead of the tick, so that the successor is not started; an
//!   install of a due tick's own turn delays the start by as long, and a stop asked meanwhile is read
//!   behind the start. A wait's error that
//!   ends the supervision is
//!   returned behind the agent's turn as well. A turn is the two takes of the cell and, where
//!   they gave a status, a notice of a child whose statuses are not read stands or the agent's work is
//!   due, the agent's own turn over what they gave and the notice, and the install of a report it sealed
//!   (`Sealer::turn`, DUE-TURN of `agent`). So a status the cell
//!   holds when a start falls due, a final status the keeper handed over among them, reaches the
//!   agent ahead of the successor's first status, which replaces an untaken one in the cell, and the turn
//!   ahead of the start seals it where a seal is due. A due tick's start comes back from the loop's rest
//!   with no `poll`, so the due tick's turn is the one take between a hand-over that closed at the
//!   backoff's end and the successor. That order is the shell's and not the cell's, and the agent rests on
//!   it: a child's final status reaches the agent ahead of each status of its successor and of the notice of
//!   a successor whose frames are refused. The turn is the shell's scheduling and gives the core no event: it
//!   changes no hand-over, and a start, the reading of a stop and a backoff only by the time an install
//!   takes, as stated above, and what a turn left undone is one line on the error
//!   stream, said where a seal or an install first fails and again only behind an install that succeeded
//!   (LATEST-INSTALLED of `agent`). A supervision with no agent takes nothing from the cell, and its due
//!   tick reads the clock once.
//! - MESSAGES-TO-THE-RUNNING-CHILD: each message a turn of the agent gave back for a volume of the
//!   supervision is the running child's: the shell takes it as owed to that child in the turn that gave it
//!   and offers the child's inbox pipe what is owed, at that turn and at each later turn with that child
//!   (OWED-TO-THE-RUNNING-CHILD of `child`). A message that a turn gave with no child running, in the
//!   loop's rest and ahead of a start, or in the turn that reaps the child, is dropped: the agent addressed
//!   it to the process whose status it held, and the successor is another process with a pipe of its own.
//!   A nomination comes with the incarnation of the status the agent addressed it by (`Sealer::given` of
//!   `agent`), and is that incarnation's alone: where the child that runs is another, as behind a restart
//!   whose predecessor's status the agent still holds fresh, the shell drops the nomination and says so in
//!   one line, so no child is nominated that has not itself shown the agent a status that stands by.
//!   What is owed to a child is dropped with it, and its pipe closes there with what it holds. A process
//!   of several ranges runs no standby's wait, so the shell writes no nomination to such a child's pipe. A
//!   nomination for a range, a nomination for another incarnation than the running child's, a message
//!   for a volume the supervision does not supervise, a message beyond the owed ones and a write the pipe
//!   refused for another reason than want of room are each said in one line on the error stream; behind
//!   such a write the child's pipe is closed and nothing more is written to that child. The delivery is the
//!   shell's scheduling, as the agent's turn is: it gives the core no event and changes no start, backoff
//!   or stop.
//! - IMAGE-OFF-LOOP: the digest that a child's `start` line states is read on a thread of its own, the one
//!   worker of the shell's set of helper threads (`kept_threads::Workers`, a set of one), and no open, no
//!   read of a file's type and no read of the image runs on the thread of the loop. The shell reserves
//!   that worker once, at the supervision's start, ahead of the record's open and of the first launch
//!   (`Workers::reserve`): the worker's thread starts with no child running and with the directory's lock
//!   not yet taken, no job runs to warm it, and where the reserve fails no start tries it again. A start
//!   makes one attempt at the most. It computes one deadline, [`IMAGE_WAIT`] behind the spawn's return on
//!   the monotonic clock, and offers the read of its child's image to the worker (`Workers::offer`). The
//!   offer starts no thread, joins none and waits for none: it takes the set's lock, which no thread but
//!   the loop's takes, reads the worker's flag and, where the worker stands idle, sends the read on the
//!   worker's channel, which has no bound. A start that finds the worker inside an earlier start's read,
//!   that finds no worker since the reserve failed, or that comes to its offer behind its deadline hands
//!   over no read and states `unread`: one read is outstanding at the most, and none waits behind
//!   another. A start whose read the worker took waits for the answer up to its deadline, an absolute
//!   cutoff: the line states the digest only where the shell holds the answer ahead of that instant, and
//!   `unread` where it does not, a digest that stands ready behind the deadline among them. The answer
//!   comes over a channel that the start makes and drops at its return, so a read that ends late, an
//!   earlier start's among them, finds no receiver and reaches no line. The line is the child's first:
//!   the shell takes no line, no frame and no end of a child ahead of it. While a start waits, the loop
//!   reads no stop flag, drains neither pipe of its child, takes no status frame and reaps nothing;
//!   [`IMAGE_WAIT`] states what the child meets meanwhile. The shell
//!   joins no worker that is inside a read: at the supervision's end such a worker's handle goes to the
//!   process's list of kept threads, and its thread ends with the process. So a read that never returns
//!   costs each later start its digest and holds nothing else: the directory's lock, the record, the
//!   pipes, the cell, the stop and the wait stay with the loop, which a start holds up to its deadline at
//!   the most. The child's descriptor stays on the loop's thread, as DESCRIPTOR-ONLY asks: the worker is
//!   given the child's process ID, which names that child while the shell holds it unreaped, and the
//!   shell reaps no child while it waits.
//! - UNPLANNED-END-SHOWS-FAULT: behind a child that a signal ended, and behind one that served a tenure and
//!   ended as a rerun that the caller's table reads as no planned end, the next start's words carry the
//!   label `fault`. Each later start keeps it behind a start that made no child and behind an exit code that
//!   keeps its start's label. The core reads the label of the caller's table, so its backoff, its kept
//!   takeover and the record's `end` line follow that table, and a label `takeover` that the core keeps
//!   stands in the words.

use std::ffi::OsString;
use std::fmt;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use kept_threads::Workers;

use super::super::descriptor;
use super::super::walk::leader_start_tick;
use super::agent::{BELOW, Sealer, Unlinked};
use super::child::{Child, LINE_BYTES, Launch, image, launch};
use super::keyed;
use super::record::{Record, Waited};
use super::syncs::ZoneRecords;
use super::volumes::Volumes;
use crate::failover::attachments::InstanceId;
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, Phase};
use crate::host::agent::RESTART_GRACE_US;
use crate::host::incarnation::OPEN;
use crate::host::link::{Inbound, Incarnation, LinkError, Status, StatusCell};
use crate::host::supervise::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event, Faulted, Output, PUBLISH_TRIES, Policy, State, Terms,
    Unpublished,
};
use crate::host::time_namespace::{Refused, Source};
use crate::host::zone_link::{TURN_US, ZoneLink};
use crate::storage::portable::PhysicalClock;
use crate::storage::{BootClock, ServingClock};

/// The shell's policy sets a 42 s bound on `Terms::run_behind_us`.
pub const RUN_BEHIND_US: u64 = 42_000_000;
/// The bound the shell's policy states for `Terms::start_us`, a start up to the host agent's receipt of its
/// first status, 10 s. A working value until a run on hardware records the time.
pub const START_US: u64 = 10_000_000;

/// The shell's restart policy: the core's backoff, cap and publish tries with the two bounds above. The
/// three times of one restart, the run behind the last status, the backoff's cap and the start, sum to the
/// restart grace: 42 s, 8 s and 10 s. The compiler evaluates it, so terms the core refuses fail the build.
/// The shell gives the core each status of the running child (CORE-DECIDES). Under this policy the backoff
/// after an unplanned end is 1 s for an incarnation that served or ran longer than the restart grace, and
/// doubles to 8 s over the consecutive ends the core counts (`Core::end` of
/// `host::supervise`).
pub const POLICY: Policy = {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: RUN_BEHIND_US,
        start_us: START_US,
        tries: PUBLISH_TRIES,
    };
    assert!(RUN_BEHIND_US + BACKOFF_CAP_US + START_US == RESTART_GRACE_US);
    match Policy::new(terms, None) {
        Ok(policy) => policy,
        Err(_) => panic!("the supervisor's terms are refused"),
    }
};

/// The timeout of one `poll` of the loop. A turn reads the stop flag once, so the flag is read again behind
/// a turn's `poll` and what the turn then reads and writes: this bounds the sleep, and no write of a turn.
const TURN: Duration = Duration::from_millis(50);
// A zone link's rule on its jitter counts in this turn (`LinkRule::LinkTurn` of `host::zone_link`).
const _: () = assert!(TURN.as_micros() == TURN_US as u128);
/// The pause behind a descriptor that reads ended while the wait reports no exit, as a traced child's does.
const PAUSE: Duration = Duration::from_millis(1);
/// The bound on a start's wait for the digest of its child's image: 1 s on the monotonic clock from the
/// spawn's return, an absolute cutoff (IMAGE-OFF-LOOP). A start takes a digest only where the shell holds
/// it ahead of that instant: a pass that ends inside the bound gives the digest, and every other leaves
/// the line `unread`. While a start waits, the loop reads no stop flag, drains neither pipe of the child,
/// takes no status frame and reaps nothing, and the child runs. Its standard output is a pipe whose read
/// end alone does not wait, so a child that fills that pipe meanwhile is held in its write until the loop
/// reads again. Its status pipe waits at neither end and takes a frame whole or refuses it: a frame the
/// child sends meanwhile stands in the pipe until the loop takes it, and a frame that a full pipe refuses
/// is not offered again by the owner's relay (ONE-FRAME-A-WRITE of `frames`). A stop request that comes
/// during the wait is read behind it, as much later. The unit kills a supervisor that still runs 150 s
/// behind a stop request (`TimeoutStopSec`), and this wait takes at most 1 s of them. The wait stands
/// inside the start bound of the policy ([`START_US`], 10 s up to the receipt of a start's first status),
/// of which it takes a tenth at the most, and it is as long as the policy's first backoff, so a read that
/// stays out lengthens a restart by no more than one such backoff.
pub const IMAGE_WAIT: Duration = Duration::from_secs(1);
/// The reads of a child's standard output, and of its status pipe, in one turn of the loop.
const READS: usize = 4;
/// The reads of a child's standard output behind its end, which take what the child left in the pipe: 256
/// reads of [`LINE_BYTES`], 1 MiB. The bound is a stated number of bytes and no count the kernel gives.
/// It is the largest capacity a pipe takes without privilege at the kernel's default `fs.pipe-max-size`,
/// and a new pipe's capacity where a page is 64 KiB, so no pipe that a child fills without privilege
/// passes it. A read of a pipe that holds [`LINE_BYTES`] or more is full, so such a pipe is taken whole. A
/// pipe that held the whole bound is told as cut all the same: the count ends ahead of the read that would
/// find the stream's end. The count also bounds the reads of a child's status pipe once its descriptor
/// reads ended: a read there takes one frame, and a frame holds a page of its pipe at the least, so the
/// largest such pipe holds no more frames than the count.
pub(super) const DRAIN: usize = (1 << 20) / LINE_BYTES;
/// The text every line of the shell on its error stream begins with.
const SAID: &str = "kestrike-owner: supervise: ";

/// What the caller's table makes of a child's exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exited {
    /// The exit label the code names, and `None` for a code that names none.
    pub label: Option<Ended>,
    /// Whether the code names the planned end of a serving tenure.
    pub planned: bool,
    /// Whether the shell starts no child behind this end (LAST-END).
    pub last: bool,
}

/// The child the shell starts for each incarnation.
pub struct Program<'p> {
    pub path: &'p Path,
    /// The words of the command line, behind the program's name, of the child the shell starts as an
    /// incarnation, with the exit label of the volume's last end, whether the start's takeover state reads
    /// unsettled, and the number of the descriptor the child writes its statuses to, the write end of its
    /// status pipe. The read end of the child's inbox pipe is named by no word: its number stands in the
    /// child's environment (INBOX-END-TO-THE-CHILD of `child`).
    pub words: &'p dyn Fn(Incarnation, Option<Ended>, bool, RawFd) -> Vec<OsString>,
    /// What an exit code of a child names, where that child's start carried the given label.
    pub exited: &'p dyn Fn(i32, Option<Ended>) -> Exited,
}

/// What one supervision runs over.
pub struct Supervision<'s> {
    /// The state directory, which holds the two record files and the report file.
    pub state: &'s Path,
    /// The volume the directory's owner serves, which every line of the record names.
    pub volume: VolumeId,
    /// The instance of the owner's attachment, as the owner's configuration names it. The shell's one read
    /// holds the state directory's assignment to it (`keyed`).
    pub instance: InstanceId,
    pub program: Program<'s>,
    pub policy: Policy,
    /// `Core::new` checks this time namespace source before `Record::open`.
    pub time: &'s Source<'s>,
    /// The volume's status cell, which takes each status of the running child and each hand-over, and from
    /// which the supervision's agent takes, where it built one (AGENT-TURN). The caller hands it empty: with
    /// no status in either of its two slots and no count of the statuses refused for their link version. A
    /// `take` that returns nothing shows the first and not the second, which `take_other_version` reads.
    /// While the supervision runs the shell alone publishes to the cell and, where the shell built an agent,
    /// the shell alone takes from it: a status the cell held at the call would be sealed into the report, a
    /// count it held would be stated as this writer boot's, and a status another taker removed would be
    /// kept from the report.
    pub cell: &'s StatusCell,
    pub ranges: &'s [VolumeId],
    /// The stop request, which the loop reads once a turn.
    pub stop: &'s AtomicBool,
    /// The stream that takes the shell's own lines, each offered once and whole in one `write` call, its line
    /// feed with it, so a writer that takes a line whole or refuses it serves. A line that it refuses, that
    /// it takes a part of or that it answers as interrupted is dropped: the shell offers no line a second
    /// time. A write that blocks holds the loop from its stop flag and from its child for as long, so the
    /// caller hands a stream that does not.
    pub err: &'s mut dyn Write,
    /// The zone link the owner's configuration states, and `None` for one that states none: the supervision's
    /// agent then hears no other host (LOCAL-ALONE of `agent`).
    pub zone: Option<Linked<'s>>,
}

/// The zone link of one supervision (LINKED of `agent`).
pub struct Linked<'s> {
    /// The setting as the configuration's loader admitted it.
    pub link: &'s ZoneLink,
    /// The clock provider whose reading in each turn of the agent says whether the agent trusts its clock,
    /// and `None` where the host shows no such clock: the agent then never trusts (CLOCK-SHOWN of `agent`).
    pub clock: Option<Box<dyn PhysicalClock>>,
    /// The reader of the zone's shard records, which the syncs' worker calls each sync period
    /// (ONE-READER-OF-RECORDS of `syncs`).
    pub records: Box<dyn ZoneRecords>,
}

/// How a supervision ended with every child reaped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// A stop request ended it.
    Requested,
    /// A child's exit with this code, which the caller's table reads as the volume's last end under this
    /// supervisor, ended it (LAST-END). A supervision whose stop was asked, and whose child then exited
    /// with such a code, ends so as well: the last end is what its caller must not lose.
    Last(i32),
}

/// Why a supervision ended short (FAILURE-ENDS-THE-SHELL).
#[derive(Debug)]
pub enum Failed {
    /// `time_namespace::check` refused the supervisor's process before `Record::open`.
    TimeNamespace(Refused),
    /// Another process holds the lock of the state directory: a supervisor of the same state directory.
    Supervised,
    /// The supervisor's record did not open.
    Record(io::Error),
    /// A launch made the child `pid` and no descriptor of it, so the shell cannot read its end.
    Partial { pid: u32, error: io::Error },
    /// The loop's `poll` was refused.
    Poll(io::Error),
    /// The wait through a child's descriptor was refused, so the shell cannot read its end.
    Wait(io::Error),
    /// The supervision states a zone link that was not kept, ahead of its first child
    /// (LINK-KEPT-OR-NO-START of `agent`).
    Unlinked(Unlinked),
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimeNamespace(refused) => write!(f, "refused: {refused}"),
            Self::Supervised => {
                f.write_str("refused: another supervisor holds this state directory")
            }
            Self::Record(error) => write!(f, "the supervisor's record: {error}"),
            Self::Partial { pid, error } => write!(
                f,
                "the child {pid} started and its process descriptor did not open, so its end cannot be read: \
                 {error}"
            ),
            Self::Poll(error) => write!(f, "the poll of the child: {error}"),
            Self::Wait(error) => write!(f, "the wait for the child's end: {error}"),
            Self::Unlinked(unlinked) => write!(f, "refused: {unlinked}"),
        }
    }
}

impl std::error::Error for Failed {}

/// A defect a control plants in the shell of the calling thread.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plant {
    /// Gives the core a child's end once its descriptor reads ended, ahead of the wait that reaps it.
    StartsUnreaped,
    /// Exits on the core's forwarded stop, ahead of the child's end.
    ExitsAheadOfTheEnd,
    /// Launches a child whose hook leaves out the request for a signal at its starter's end.
    AsksNoSignal,
    /// Keeps the owner lock's guard of the shell's one read across the starts.
    KeepsTheGuard,
    /// Builds its agent over the fixture's key and assignment, whatever the shell's one read answered.
    BuildsUnverified,
    /// Leaves out the agent's turn of a due tick, ahead of the start that tick asks for.
    StartsUntaken,
    DropsASecondRange,
    /// Reads no message of a turn of its agent, as a shell with no inbox pipe does.
    ReadsNoMessage,
}

#[cfg(test)]
thread_local! {
    pub(super) static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
    /// The descriptors of the children a planted shell left unreaped, for its control to reap.
    pub(super) static LEFT: std::cell::RefCell<Vec<std::os::fd::OwnedFd>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// What the reader answered each read that a shell of the calling thread offered it, in the offers'
    /// order: `Ok` for a read it took, and the kind of its refusal.
    pub(super) static OFFERS: std::cell::RefCell<Vec<Result<(), io::ErrorKind>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Runs the supervision of one volume to its end: a stop request carried out, or the volume's last end
/// under this supervisor, each with every child reaped.
///
/// Behind the supervisor's lock and ahead of its first start, the shell makes its one read of the state
/// directory's host key and assignment under the owner lock (`keyed`) and builds its host agent from them
/// (`agent`). A refusal of the read or of the construction leaves the supervision with no agent and is
/// said in one line on the error stream; the supervision then runs as it does with one, and seals nothing.
///
/// The calling process owes the shell five things. It calls from the thread it runs on to its end, since
/// the kernel's signal to a child at its starter's end is tied to that thread. It leaves `SIGCHLD` neither
/// ignored nor set with `SA_NOCLDWAIT`, and reaps no child of its own but through this call: the shell opens
/// a child's descriptor by the process ID the spawn returned, which names that child only while nothing
/// else has reaped it, and under either setting the kernel releases a process's children at their ends, so
/// that the shell could not read them. It hands an error stream that does not block
/// ([`Supervision::err`]). It hands the volume's cell with no status in either slot and no count of
/// refused statuses, and leaves it to the shell
/// ([`Supervision::cell`]). And it ignores or blocks `SIGXFSZ` and `SIGPIPE` ahead of the call, as
/// `native::ignore_write_signals` does for a process: the shell appends to its record, replaces the open
/// file and installs the report on the calling thread, and under the signal's default action a write at
/// the process's file size limit ends the process where the shell would say the write's error; and it
/// writes to its child's inbox pipe there, where a write to a pipe whose child has closed its end would
/// end the process in the same way. A caller
/// that blocks the signal and does not ignore it keeps the block for the calling thread's life, or takes
/// the pending signal ahead of its unblock: a write at the limit under a blocked signal leaves the signal
/// pending on that thread, and at the unblock its default action ends the process in place of the caller's
/// own exit status. The shell
/// sets no action of that signal, and a child it starts inherits an ignored one.
///
/// # Errors
///
/// The shell returns [`Failed::TimeNamespace`], [`Failed::Supervised`] and [`Failed::Record`] before starting a
/// child. On any other error, the shell leaves any running child to continue.
/// The return closes the child's descriptor, where the shell holds one, and releases the lock
/// of the state directory. The caller then ends its process, at which the kernel sends that child its
/// `SIGTERM`, and calls `supervise` no more: a further call of the same process would start a child beside
/// the one that stands.
pub fn supervise(supervision: Supervision<'_>) -> Result<Stopped, Failed> {
    let Supervision {
        state,
        volume,
        instance,
        program,
        policy,
        time,
        cell,
        ranges,
        stop,
        err,
        zone,
    } = supervision;
    let core = Core::new(policy, None, time).map_err(Failed::TimeNamespace)?;
    // IMAGE-OFF-LOOP: the reader's one thread starts here, ahead of the record's open and of the first
    // launch, so that no start starts a thread. A reserve that fails leaves the set empty: each start then
    // finds no idle worker and states `unread`, and none tries the reserve again.
    let reader = Workers::new("supervisor-image", 1);
    let _ = reader.reserve();
    let record = match Record::open(state, volume) {
        Ok(Some(record)) => record,
        Ok(None) => return Err(Failed::Supervised),
        Err(error) => return Err(Failed::Record(error)),
    };
    let mut shell = Shell {
        core,
        keeper: Unpublished::new(),
        record,
        volumes: Volumes::of(volume, cell, ranges),
        program,
        cell,
        err,
        clock: BootClock::default(),
        read_us: 0,
        reader,
        child: None,
        wake: None,
        spaced: false,
        forward: false,
        faulted: Faulted::default(),
        last: None,
        sealer: None,
    };
    // The one read of `keyed`, behind the supervisor's lock and ahead of the first start, and the agent's
    // construction behind it. A refusal of either is said in one line and changes no start, backoff or
    // stop.
    let read = keyed::read(shell.record.state(), state, (instance, volume));
    #[cfg(test)]
    let read = match PLANT.get() {
        Some(Plant::BuildsUnverified) => Ok(super::tests::fixture_pair()),
        _ => read,
    };
    let link = zone.as_ref().map(|zone| zone.link);
    let built = read.and_then(|(key, assignment)| Sealer::new(&key, &assignment, time, link));
    match (built, zone) {
        (Ok(sealer), None) => shell.sealer = Some(sealer),
        (Err(refused), None) => shell.say(format_args!("agent none: {refused}")),
        // LINK-KEPT-OR-NO-START: a stated link that is not kept ends the supervision ahead of its first
        // child, and the return releases the supervisor's lock.
        (Ok(sealer), Some(zone)) => {
            let Linked {
                link,
                clock,
                records,
            } = zone;
            let shown = clock.is_some();
            let linked = sealer.linked(link, shell.record.state(), clock, records);
            let sealer = linked.map_err(Failed::Unlinked)?;
            shell.say(sealer.in_force(link, shown));
            if sealer.below() {
                shell.say(BELOW);
            }
            shell.sealer = Some(sealer);
        }
        (Err(refused), Some(_)) => {
            return Err(Failed::Unlinked(Unlinked::Agent(refused.to_string())));
        }
    }
    shell.run(stop)
}

/// One reading of `clock` in microseconds, for the shell's waits and the record's times. A clock that refuses
/// a reading, as the boot clock does behind a suspend it detected until that is acknowledged, is
/// acknowledged and read once more: the shell's times bound no promise, so the time a suspend took counts as
/// time that passed, and a backoff that ended inside it has ended. A clock that refuses that reading as well
/// repeats `last`.
pub(super) fn reading(clock: &mut impl ServingClock, last: u64) -> u64 {
    if let Some(now_us) = clock.now_us() {
        return now_us;
    }
    clock.clear_suspend();
    clock.now_us().unwrap_or(last)
}

struct Shell<'s> {
    core: Core,
    keeper: Unpublished,
    record: Record,
    volumes: Volumes,
    program: Program<'s>,
    cell: &'s StatusCell,
    err: &'s mut dyn Write,
    clock: BootClock,
    /// The clock's last reading, which a refused read repeats.
    read_us: u64,
    /// The one thread that reads a child's image (IMAGE-OFF-LOOP).
    reader: Workers,
    /// The child that runs.
    child: Option<Child>,
    /// The time of the tick the core asked for.
    wake: Option<u64>,
    /// [`Core::spaced`] at the last tick the shell gave the core, for the start that tick asked for.
    spaced: bool,
    /// Whether the core's forwarded stop has yet to reach the child.
    forward: bool,
    faulted: Faulted,
    /// The exit code of the volume's last end under this supervisor, once a child ended with one.
    last: Option<i32>,
    /// The supervision's agent, where its one read and the agent's construction passed (AGENT-TURN).
    sealer: Option<Sealer>,
}

impl Shell<'_> {
    fn run(mut self, stop: &AtomicBool) -> Result<Stopped, Failed> {
        let mut asked = false;
        let mut output = None;
        loop {
            while let Some(carried) = output.take() {
                output = match carried {
                    Output::Start {
                        incarnation,
                        ended,
                        unsettled,
                    } => self.start(incarnation, ended, unsettled)?,
                    // HAND-OVER-BY-THE-KEEPER: the keeper says which status the publish carries, and a
                    // publish it names none for is a refused try. A cell refuses a publication only while
                    // its other side holds the status's slot for a take, so the thread yields behind a refused
                    // try, ahead of the next one the core asks for.
                    Output::Publish { incarnation } => {
                        let kept = self.keeper.status(incarnation);
                        let accepted = kept.is_some_and(|status| self.cell.publish(*status));
                        if !accepted {
                            std::thread::yield_now();
                        }
                        self.core.step(Event::Published {
                            incarnation,
                            accepted,
                        })
                    }
                    Output::Wake { at_us } => {
                        self.wake = Some(at_us);
                        None
                    }
                    Output::Forward => {
                        self.forward = true;
                        self.forwarded();
                        #[cfg(test)]
                        if PLANT.get() == Some(Plant::ExitsAheadOfTheEnd) {
                            let left = self.child.take().map(|child| child.descriptor);
                            LEFT.with_borrow_mut(|kept| kept.extend(left));
                            return Ok(Stopped::Requested);
                        }
                        None
                    }
                    Output::Exit => {
                        return Ok(self.last.map_or(Stopped::Requested, Stopped::Last));
                    }
                };
            }
            // LAST-END: behind the volume's last end the core gets its stop request once it stands in the
            // backoff, which is behind the close of any hand-over.
            let closing = self.last.is_some() && matches!(self.core.state(), State::Backoff { .. });
            if !asked && (closing || stop.load(Ordering::Acquire)) {
                asked = true;
                output = self.core.step(Event::Stop);
                continue;
            }
            output = match self.child.take() {
                Some(child) => self.attend(child)?,
                None => self.rest()?,
            };
        }
    }

    /// The boot clock's reading in microseconds, by [`reading`].
    fn now_us(&mut self) -> u64 {
        self.read_us = reading(&mut self.clock, self.read_us);
        self.read_us
    }

    /// Offers `line` to the shell's error stream once, whole and with its line feed, in one `write` call,
    /// and drops the stream's answer: an error, `Interrupted` among them, and a part taken offer the line
    /// no second time, where `write_all` would offer it again for as long as the stream answers
    /// `Interrupted` and would hold the turn that said the line.
    fn say(&mut self, line: impl fmt::Display) {
        let _ = self.err.write(format!("{SAID}{line}\n").as_bytes());
    }

    /// One turn of the supervision's agent, where it built one (AGENT-TURN): the cell's statuses, the
    /// agent's question to the record whether a reset emptied it (ERASED-ON-RESET of `agent`), the agent's
    /// turn at a reading of the clock and the install of a sealed report. What the turn returns as
    /// left undone is said and changes nothing else. The messages the turn gave back are `child`'s, the
    /// running child, which is then offered what it is owed; with no child they are dropped
    /// (MESSAGES-TO-THE-RUNNING-CHILD).
    fn turn(&mut self, child: Option<&mut Child>) {
        if self.sealer.is_none() {
            return;
        }
        let now_us = self.now_us();
        let (cells, record) = (self.volumes.cells(), &mut self.record);
        let turned = (self.sealer.as_mut()).map(|sealer| sealer.turn(&cells, record, now_us));
        let given = (self.sealer.as_mut()).map_or_else(Vec::new, Sealer::given);
        // A control plants a shell that reads no message of a turn.
        #[cfg(test)]
        let given = match PLANT.get() {
            Some(Plant::ReadsNoMessage) => Vec::new(),
            _ => given,
        };
        if let Some(Err(unsealed)) = turned {
            self.say(unsealed);
        }
        for line in (self.sealer.as_mut()).map_or_else(Vec::new, Sealer::said) {
            self.say(line);
        }
        let Some(child) = child else {
            return;
        };
        let several = self.volumes.several();
        for (volume, row, message) in given {
            if !self.volumes.names().any(|supervised| supervised == volume) {
                self.say(format_args!(
                    "a message for volume {} is dropped: the supervision does not supervise it",
                    volume.as_str()
                ));
            } else if several && matches!(message, Inbound::Nominate(_)) {
                self.say(format_args!(
                    "a nomination for range {} is dropped: a process of several ranges runs no standby's wait",
                    volume.as_str()
                ));
            } else if let Some(row) = row.filter(|row| *row != child.incarnation) {
                self.say(format_args!(
                    "a nomination for incarnation {} is dropped: it rests on that incarnation's status, and \
                     the child that runs is incarnation {}",
                    row.get(),
                    child.incarnation.get()
                ));
            } else if !child.outbox.owe(message) {
                self.say(format_args!(
                    "a message for incarnation {} is dropped: its inbox pipe takes none and as many are owed \
                     as an inbox holds",
                    child.incarnation.get()
                ));
            }
        }
        if let Err(error) = child.outbox.offer(now_us) {
            self.say(format_args!(
                "the inbox pipe of incarnation {} refused a message and is closed: {error}",
                child.incarnation.get()
            ));
        }
    }

    /// Reports a line of the record that the record refused or did not take whole.
    fn noted(&mut self, written: io::Result<()>, kind: &str) {
        if let Err(error) = written {
            self.say(format_args!(
                "the record's {kind} line was not written whole: {error}"
            ));
        }
    }

    /// Gives the core the end of the child it started as `incarnation`, read at `now_us` under `label`, with
    /// the final status `unpublished` that child left for the hand-over, where it left one (ONE-END-A-START,
    /// HAND-OVER-BY-THE-KEEPER).
    fn end(
        &mut self,
        incarnation: Incarnation,
        now_us: u64,
        (label, planned): (Option<Ended>, bool),
        unpublished: Option<Box<Status>>,
    ) -> Option<Output> {
        let (core, keeper) = (&mut self.core, &mut self.keeper);
        if planned {
            keeper.planned_end(core, incarnation, now_us, label, unpublished)
        } else {
            keeper.end(core, incarnation, now_us, label, unpublished)
        }
    }

    /// Carries out the core's start of `incarnation` behind the label `ended`: launches the child, takes the
    /// digest of the image it runs from the shell's reader ([`Shell::image`]) and writes the record's `start`
    /// line, or answers a launch that made no child with that start's end (ONE-END-A-START). A child whose
    /// digest the shell did not hold inside [`IMAGE_WAIT`] of its spawn's return is supervised as every
    /// other: its line states `unread` in the digest's place. The spawn is not held back for the digest,
    /// and the start makes one attempt at it at the most, which ends at that bound's cutoff. The order is
    /// the spawn, the attempt with its wait, the clock's reading for the line's `at_us`, the lookup of the
    /// tick the child's process started in, and the append. So the line's time is read behind the wait
    /// and ahead of that lookup and of the write, and the wait counts inside the policy's start bound.
    ///
    /// # Errors
    ///
    /// [`Failed::Partial`] for a launch that made a child and no descriptor of it.
    fn start(
        &mut self,
        incarnation: Incarnation,
        ended: Option<Ended>,
        unsettled: bool,
    ) -> Result<Option<Output>, Failed> {
        let shown = self.faulted.shown(ended);
        let words = |status: RawFd| (self.program.words)(incarnation, shown, unsettled, status);
        match launch(self.program.path, &words, (incarnation, self.spaced), ended) {
            Launch::Started(child) => {
                let image = self.image(&child);
                let at_us = self.now_us();
                let started = leader_start_tick(Path::new("/proc"), child.pid);
                let mut command = vec![self.program.path.as_os_str().to_owned()];
                command.extend(child.words.iter().cloned());
                let process = (child.pid, started, image);
                let written = (self.record).started(incarnation, at_us, process, &command);
                self.noted(written, "start");
                self.volumes.started();
                self.child = Some(child);
                Ok(None)
            }
            Launch::None(error) => {
                self.say(format_args!(
                    "incarnation {} did not start, and no child stands: {error}",
                    incarnation.get()
                ));
                self.volumes.start_ended_unsent();
                let now_us = self.now_us();
                Ok(self.end(incarnation, now_us, (ended, false), None))
            }
            Launch::Partial { pid, error } => Err(Failed::Partial { pid, error }),
        }
    }

    /// The digest of `child`'s image for its `start` line (IMAGE-OFF-LOOP). The call computes one deadline,
    /// [`IMAGE_WAIT`] behind the child's spawn, and makes one attempt at the most. Where the deadline has
    /// passed it offers no read. Otherwise it offers the read to the reader's one worker, by a call that
    /// starts no thread and waits for none (`Workers::offer`), and takes the answer only where it holds
    /// it ahead of the deadline ([`taken`]). `None` where the deadline had passed at the offer; where no
    /// worker stood idle, the worker being inside an earlier start's read or its thread not having started
    /// at the supervision's start; where the read gave no digest; and where the shell held no answer ahead
    /// of the deadline: an answer that comes later finds its channel closed and is dropped.
    fn image(&self, child: &Child) -> Option<[u8; 32]> {
        let deadline = child.spawned + IMAGE_WAIT;
        if Instant::now() >= deadline {
            return None;
        }
        let (answer, answered) = mpsc::sync_channel(1);
        let pid = child.pid;
        let read = move || {
            let _ = answer.send(image(pid));
        };
        let offered = self.reader.offer(read);
        #[cfg(test)]
        OFFERS.with_borrow_mut(|offers| {
            offers.push(offered.as_ref().map(|_| ()).map_err(io::Error::kind))
        });
        offered.ok()?;
        taken(&answered, deadline)
    }

    /// Sends the running child the core's forwarded stop through its descriptor (DESCRIPTOR-ONLY). A child
    /// that has already ended needs none; any other refusal leaves the forward owed.
    fn forwarded(&mut self) {
        let Some(child) = &self.child else {
            return;
        };
        match descriptor::signal(&child.descriptor, libc::SIGTERM) {
            Ok(()) => self.forward = false,
            Err(ended) if ended.raw_os_error() == Some(libc::ESRCH) => self.forward = false,
            Err(error) => self.say(format_args!(
                "the stop request did not reach the child and is sent again: {error}"
            )),
        }
    }

    /// One turn with no child: the tick the core asked for once its time has come, or the first tick of an
    /// idle core, each behind the agent's turn, and otherwise a sleep to that time, a turn at most, and the
    /// agent's turn behind it (AGENT-TURN). The core gets the clock's reading behind the agent's turn, for
    /// the spacing of the start and for the tick that dates it, so the time that turn's install takes is no
    /// part of the child's run. A supervision with no agent has no such turn, and its tick takes the reading
    /// the rest began with.
    fn rest(&mut self) -> Result<Option<Output>, Failed> {
        let now_us = self.now_us();
        let due = match self.wake {
            Some(at_us) => now_us >= at_us,
            None => matches!(self.core.state(), State::Idle),
        };
        if due {
            self.wake = None;
            #[cfg(test)]
            let untaken = PLANT.get() == Some(Plant::StartsUntaken);
            #[cfg(not(test))]
            let untaken = false;
            if !untaken {
                self.turn(None);
            }
            let agent = self.sealer.is_some();
            let now_us = if agent { self.now_us() } else { now_us };
            self.spaced = self.core.spaced(now_us);
            if let Some(output) = self.core.step(Event::Tick { now_us }) {
                return Ok(Some(output));
            }
        }
        let left = self.wake.map_or(TURN, |at_us| {
            Duration::from_micros(at_us.saturating_sub(now_us)).min(TURN)
        });
        descriptor::poll::<0>([], left).map_err(Failed::Poll)?;
        self.turn(None);
        Ok(None)
    }

    /// One turn with `child` running: a forward that is still owed, a `poll` of its descriptor, its
    /// standard output and its status pipe for a turn at most, its lines and its frames, the agent's turn
    /// behind them (AGENT-TURN), which in the turn that reaps the child stands behind the wait and the
    /// reading of the end's time, and the child's end once
    /// the wait through its descriptor returns its status (REAPED-BEFORE-NEXT). A child whose descriptor
    /// reads ended writes no further frame, so the frames it left are taken ahead of that wait, [`DRAIN`]
    /// reads at most. Behind the wait the shell takes what the child left in its standard output,
    /// [`DRAIN`] reads at most; where that count ends the take with the stream still open, the record's
    /// `cut` line says so ahead of the `end` line.
    fn attend(&mut self, mut child: Child) -> Result<Option<Output>, Failed> {
        let polled = descriptor::poll(
            [
                (Some(child.descriptor.as_raw_fd()), libc::POLLIN),
                (child.out.as_ref().map(AsRawFd::as_raw_fd), libc::POLLIN),
                (child.statuses(), libc::POLLIN),
            ],
            TURN,
        );
        let [ended, _, _] = polled.map_err(Failed::Poll)?;
        self.heard(&mut child, READS);
        let framed = self.framed(&mut child, if ended { DRAIN } else { READS });
        if let Some(output) = framed {
            self.turn(Some(&mut child));
            self.child = Some(child);
            return Ok(Some(output));
        }
        #[cfg(test)]
        if ended && PLANT.get() == Some(Plant::StartsUnreaped) {
            let now_us = self.now_us();
            LEFT.with_borrow_mut(|kept| kept.push(child.descriptor));
            return Ok(self.end(child.incarnation, now_us, (None, false), None));
        }
        let status = match ended {
            true => match descriptor::wait(&child.descriptor, false) {
                // An interrupted wait that does not block read nothing: the turn pauses and waits again.
                Err(interrupted) if interrupted.kind() == io::ErrorKind::Interrupted => None,
                // Any other error ends the supervision, behind the agent's turn over this turn's frames.
                waited => waited
                    .inspect_err(|_| self.turn(None))
                    .map_err(Failed::Wait)?,
            },
            false => None,
        };
        let Some(status) = status else {
            self.turn(Some(&mut child));
            if ended {
                descriptor::poll::<0>([], PAUSE).map_err(Failed::Poll)?;
            }
            self.child = Some(child);
            if self.forward {
                self.forwarded();
            }
            return Ok(None);
        };
        // The end's time is the reading right behind the wait: what the agent's turn installs and what the
        // drain writes is no part of the child's run, and the core counts its backoff from this time.
        let ended_us = self.now_us();
        // The child has ended: what this turn's agent gives back for it is dropped with it.
        self.turn(None);
        if self.heard(&mut child, DRAIN) {
            let at_us = self.now_us();
            let bound = DRAIN * LINE_BYTES;
            let written = self.record.cut(child.incarnation, at_us, bound);
            self.noted(written, "cut");
        }
        Ok(self.ended(child, status, ended_us))
    }

    /// Takes up to `reads` frames of `child`'s status pipe (STATUSES-OF-THE-RUNNING-CHILD), and returns the
    /// first output the core answers a status with, ahead of the frames behind it.
    fn framed(&mut self, child: &mut Child, reads: usize) -> Option<Output> {
        let running = child.incarnation;
        for _ in 0..reads {
            let frame = child.frame()?;
            let status = match frame {
                Ok(status) => status,
                Err(refused) => {
                    let versioned = refused == LinkError::Version;
                    if versioned {
                        self.volumes.count_other_version();
                        self.volumes.start_sent();
                        if std::mem::replace(&mut child.versioned, true) {
                            continue;
                        }
                        if let Some(sealer) = &mut self.sealer {
                            for volume in self.volumes.names() {
                                sealer.unread(volume, running);
                            }
                        }
                    }
                    let counted = match versioned {
                        true => {
                            "; the child's later frames of another link version are counted and not said"
                        }
                        false => "",
                    };
                    self.say(format_args!(
                        "a frame of incarnation {}'s status pipe is refused and dropped: {refused:?}{counted}",
                        running.get()
                    ));
                    continue;
                }
            };
            let (relayed, shard) = match self.volumes.admit(&status, running) {
                Ok(admitted) => admitted,
                Err(dropped) => {
                    self.say(dropped);
                    continue;
                }
            };
            // The cell takes the status ahead of the record's line, so a reader that finds the line knows
            // the publication was tried.
            relayed.cell.start_sent();
            let taken = relayed.cell.publish(*status);
            if let Some(withdrawal) = relayed.changed(&status) {
                let at_us = self.now_us();
                let told = (status.phase, withdrawal);
                let written = (self.record).status(running, at_us, told, shard);
                self.noted(written, "status");
            }
            let output = self.core.step(Event::Status {
                incarnation: running,
                served: status.served(),
            });
            // A status the cell took is in the cell, and one it refused replaces what an earlier frame left.
            child.unpublished = (!taken).then_some(status);
            if output.is_some() {
                return output;
            }
        }
        None
    }

    /// Takes the lines `child` has written to its standard output, in `reads` reads at most: an open line
    /// replaces the open file, and any other line goes into the record, each as [`Child::lines`] gives it,
    /// which is cut at [`LINE_BYTES`]. Returns what [`Child::lines`] does: whether that count ended the take
    /// with the stream still open.
    fn heard(&mut self, child: &mut Child, reads: usize) -> bool {
        let incarnation = child.incarnation;
        child.lines(reads, |line| {
            if line.starts_with(OPEN.as_bytes()) {
                // The error may be that of the sync behind the rename, with the new line already in place.
                if let Err(error) = self.record.opened(line) {
                    self.say(format_args!(
                        "the open file's replacement did not complete: {error}"
                    ));
                }
            } else {
                let at_us = self.now_us();
                let written = self.record.line(incarnation, at_us, line);
                self.noted(written, "line");
            }
        })
    }

    /// Reads the end `status` of `child`, which the wait through its descriptor returned at `now_us`, writes
    /// the record's `end` line and gives the core the end. An exit code names the label the caller's table
    /// gives it and leaves the child's newest status as its final one where the cell refused that status
    /// and its phase ends an incarnation's publications; a death by signal names no label and leaves no
    /// status (HAND-OVER-BY-THE-KEEPER). What the next start's words show is UNPLANNED-END-SHOWS-FAULT's.
    fn ended(&mut self, mut child: Child, status: ExitStatus, now_us: u64) -> Option<Output> {
        if !child.versioned {
            self.volumes.ended_unsent();
        }
        let (waited, ended, unpublished) = match status.code() {
            Some(code) => {
                let exited = (self.program.exited)(code, child.carried);
                let served = matches!(self.core.state(), State::Running { served: true, .. });
                let keeps = (self.program.exited)(code, Some(Ended::Fault)).label;
                let keeps = keeps == Some(Ended::Fault);
                self.faulted = (self.faulted).behind((exited.label, exited.planned), served, keeps);
                if exited.last {
                    self.last = Some(code);
                    self.volumes.starts_rest();
                }
                let left = child.unpublished.take();
                let handed = left.filter(|left| ends_publications(left.phase));
                (Waited::Exit(code), (exited.label, exited.planned), handed)
            }
            None => {
                let signal = status.signal().unwrap_or_default();
                self.faulted = Faulted::LATCHED;
                (Waited::Signal(signal), (None, false), None)
            }
        };
        let at_us = self.now_us();
        for (shard, late) in self.volumes.late() {
            let written = (self.record).counts(child.incarnation, at_us, late, shard);
            self.noted(written, "counts");
        }
        let written = self
            .record
            .ended(child.incarnation, now_us, waited, ended.0);
        self.noted(written, "end");
        self.forward = false;
        self.end(child.incarnation, now_us, ended, unpublished)
    }
}

/// The answer of a read of a child's image, taken from `answered` only where the calling thread holds it
/// ahead of `deadline`, an absolute cutoff on the monotonic clock. The call waits for the answer for what
/// is left up to that instant and reads the clock again behind the answer's receipt. `None` where the read
/// gave no digest, where no answer came by the deadline, and where the deadline had passed when the call
/// came or when the call held the answer: a digest that stands ready in the channel behind the deadline
/// is not taken from it, and one that the call received behind the deadline is discarded.
pub(super) fn taken(
    answered: &mpsc::Receiver<Option<[u8; 32]>>,
    deadline: Instant,
) -> Option<[u8; 32]> {
    let left = deadline.checked_duration_since(Instant::now())?;
    if left.is_zero() {
        return None;
    }
    let digest = answered.recv_timeout(left).ok().flatten()?;
    (Instant::now() < deadline).then_some(digest)
}

/// Whether a status of `phase` is one behind which its incarnation publishes no sample of a running owner:
/// a held, a closing and a parked one. Behind a status of each other phase a host agent counts the owner's
/// silence from its receipt (HAND-OVER-BY-THE-KEEPER).
const fn ends_publications(phase: Phase) -> bool {
    match phase {
        Phase::Held | Phase::Closing | Phase::Parked => true,
        Phase::Starting
        | Phase::Recovering
        | Phase::Standby
        | Phase::Serving
        | Phase::Withdrawn => false,
    }
}
