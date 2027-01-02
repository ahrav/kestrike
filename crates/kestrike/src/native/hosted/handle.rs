//! The hosted client's handle: the calls a service makes from any thread, over the completion table under its lock.
//!
//! Invariants owned by this module:
//!
//! - NO NATIVE MEMORY: a [`Handle`] shares the table and its heap buffers with the runtime and every other handle, and so does each [`Lent`] and each [`Completion`]: the whole table, with every entry's buffer, lives until the last of them all is gone, whatever the stop released. Completions, the clock, the counters and the endpoints' rows stay readable through a handle behind a stop and behind a containment.
//! - A CALL WAITS FOR THE TABLE'S LOCK ALONE, whose sections are bounded, but for three: [`Handle::counters`] and [`Handle::counters_opening`] wait beside it for the lock of the polling thread's last report, [`Handle::poll_cpu_us`] waits for the lock of the polling thread's clock alone, which that thread takes twice in its life, and [`Handle::peers`] waits for the report's lock alone, as the C boundary's call of the rows does through [`Handle::peers_with`]. The polling thread holds it while it writes a report's words, a call of the counters while it builds its record and a call of the rows for one copy, which the boundary's call makes into its caller's array; [`Handle::wait`] and [`Handle::rekey`] alone block, and no longer than the deadline they are given.
//! - A NOTE WAKES NO THREAD: [`Handle::counters`] leaves a note for the polling thread and returns its snapshot without waiting for a read of the client's port. Where the runtime's transport has a port, the next turn of the polling thread to reach its pickup takes the note: a note left behind a turn's pickup waits for the next turn's. A close of admission that a turn sees at its drain prevents that turn's pickup, and a close behind the drain does not; a stop begins with that close, and behind a stop that has ended no turn takes a note. A service that never calls the counters causes no read of the port, and neither does the C boundary's call of the counters, which copies the snapshot and leaves no note, nor [`Handle::peers`], which copies the rows and leaves none.
//! - NO ROW IS ALLOCATED BEHIND THE START: the rows of the endpoints stand in storage of one row an endpoint that [`Shell::new`] allocates, on the thread that starts the runtime. A turn's report writes its rows within that storage, under the lock of the report, and [`Handle::peers`] copies them into the caller's slice under the same lock, whole or not at all, as the C boundary's call does into its caller's array through [`Handle::peers_with`]. None of the three allocates.
//! - ONE WRITE HOLDS ONE READ: the snapshot's seven members of the client's port, six counts and the instant of their read, change together, in one write under the lock of the turn's report, so no snapshot holds counts of two reads. That write carries the port's two counts of its recoveries and the port's link as the same look found them, so the snapshot of the look that ends the seven counts the recovery that ended them and reads the link it left.
//! - A BUFFER MOVES: a [`Lent`] and a [`Completion`] each hold one entry's buffer and return it once, in their drop, a put by handing it on. No call copies an object byte under the lock: the caller writes a `Lent` and reads a `Completion` outside it.
//! - THE WRITTEN BYTES ARE WHAT A PUT PUBLISHES: a [`Lent`] is written through [`Lent::write`] alone, which counts the bytes of this loan from zero, and it hands out no slice and no pointer. A put whose declared lengths, summed by a checked addition, differ from that count, above it or below it, is refused ahead of its queueing. So a put publishes exactly the bytes written on its loan: no byte an earlier loan left in the buffer leaves with a later put, and no object leaves cut short of what its caller wrote, as two numbers passed in each other's place would cut it.
//! - A REFUSAL CHANGES NOTHING but the count of `Busy` refusals: it starts no request and issues no ticket, and a refused put returns its entry. Its cause is numbered as the contract numbers it: 1 `Busy`, 2 `Invalid`, 3 `Stopped`, 4 `Contained`. A contained runtime answers `Contained` first, in the stop's place where a stop began ahead of the containment.
//! - THE HANDLE IS THE TABLE'S ONE PUBLIC SURFACE: the completion table of `net::driver` is visible in the crate alone, and no caller outside the crate reaches its raw loan, whose buffer shows what an earlier request left. This module exports by name the items its signatures name, [`Ticket`], [`Submitted`], [`Refused`], [`Refusal`], [`Rekeyed`], [`Outcome`] and [`PeerRow`], and a service writes an entry's buffer through [`Lent::write`] alone and reads it through [`Completion::bytes`] alone.
//!
//! A [`Ticket`] is valid with the runtime that issued it alone, and nothing here enforces that: a handle tells no issuer and looks a ticket up by its entry and generation alone. A table's first generation is 1, so no ticket a runtime issues is all zero: the ticket of entry 0 at generation 0 names no request, reads [`Taken::Gone`] and cancels nothing. Every table starts at generation 1, so the first tickets of any two runs are equal pairs: a ticket carried from an earlier run, another runtime or another process matches a request of this one as a rule, not by chance. What then happens: [`Handle::take`] and [`Handle::wait`] hand the carried ticket that request's completion, another key's bytes among them, and the request's rightful ticket then reads [`Taken::Gone`]; [`Handle::cancel`] ends that request unread. The runtime neither detects nor refuses any of it, and [`Taken::Gone`] is certain only where the two generations differ. So a ticket stays inside the run that issued it: it is not restored behind a restart and not passed to another process, and a service that names its requests outside the owning process gives them names of its own, bound to its run, and keeps the ticket inside.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::super::bringup;
use super::super::burst::{Link, PortCounts};
use super::config::PrincipalKey;
use super::lock::{Monotonic, Shared, Tell};
use super::runtime::{StartError, Told};
use crate::net::driver::rekey_slot::Rekey;
use crate::net::driver::{self, InvalidateRefusals, PutRefusals, Request, table};
use crate::net::{AdmissionRefusals, FetchReport};
use crate::storage::{CacheVersion, serialize_before_sample};

pub use super::lock::{Refused, Submitted};
pub use crate::net::driver::rekey_slot::Rekeyed;
pub use crate::net::driver::table::Ticket;
pub use crate::net::driver::{Outcome, PeerRow, Refusal};

/// The members of the driver's counters that a turn's report takes only where the driver's word of its refusals read true behind the turn, which a put, an invalidate or a get that an engine turned down sets: the puts and the invalidates an engine refused at admission, and the puts' waits for a source slot.
pub(crate) type TurnedDown = (PutRefusals, InvalidateRefusals, u64);

/// What a runtime and its handles share: the completion table under its lock, and what the polling thread's finished turns left, under a lock of their own that no section of the table's takes: the engine's counters and each endpoint's row as the last turn left them, the count of those turns, the client port's counts as its last read gave them, the port's recoveries and its link as the last look found them, and the count of the reports the table refused. Beside the two locks stands the note a call of the counters leaves for the polling thread, which no lock guards.
pub(crate) struct Shell {
    pub(crate) lock: Shared<Monotonic>,
    turns: Mutex<Turns>,
    /// Whether a call of the counters came since a turn last took the note. A NOTE WAKES NO THREAD: the call sets it and returns, and the next turn to reach its pickup takes it where the runtime's transport has a port; over a transport with none it stands untaken. A turn that finds the table no work takes no lock of the table ahead of its pickup, though it can take one behind it, to publish; so no lock orders a posted note ahead of that pickup. The note's store, the pickup's read and the exchange behind it are sequentially consistent, and the promise stands by the exchange: the first exchange behind a call's store takes that call's note. It is the exchange of a pickup already under way where that pickup's read found an earlier note, since the read and the exchange are two steps, and else that of the first pickup whose read begins behind the call's store, which reads it on x86-64 and on AArch64: the call holds its store ahead of its snapshot and its return by the storage clock's barrier, [`serialize_before_sample`], directly behind the store, so the store is complete on every processor there, as far as that function's own text records for the target.
    noted: AtomicBool,
    /// The one word the polling thread tells its starter, and behind it the notice of a containment, which whichever thread contains tells: a start and a stop each wait here on the polling thread, and each returns on the notice with no join.
    pub(crate) tell: Arc<Tell<Told>>,
    /// The bring-up's stages the start has completed, in the start's order: what a containment's notice names as held. The polling thread writes one behind each stage, and the first containment takes the list for its notice, which leaves `None`: the thread that contains copies nothing.
    acquired: Mutex<Option<Vec<bringup::Stage>>>,
    /// The id of the polling thread's CPU-time clock while that thread runs its body: `None` until the thread names it, behind the block of its write signals and ahead of the polling body, and from the end of the thread's body on. THE NAMED CLOCK IS A LIVE THREAD'S: the polling thread alone writes the id, of its own clock, and takes it back in a section of this lock, and [`Handle::poll_cpu_us`] reads the clock inside a section of the same lock, so the thread that the id names is running its body for the whole read. The kernel gives the id of an ended thread to a later one, and no read is made through an id whose thread has ended. No turn takes this lock.
    poll_clock: Mutex<Option<libc::clockid_t>>,
}

/// The client port's six counts as one read gave them, with the instant that dates that read: what the snapshot's seven members of the port hold. All seven are absent until a first read, and from the turn whose look at the port first finds a recovery of it begun or its link other than up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PortRead {
    pub(crate) counts: PortCounts,
    /// The runtime's clock as the polling thread read it where its turn took the note that asked the read, ahead of the read's first device call.
    pub(crate) read_us: Option<u64>,
}

/// The recoveries of the client's port as one copy of the native transport's report counts them, over the runtime's life: what the snapshot's `port_resets` and `port_recoveries` hold. The record is two words, sixteen bytes, and the look hands the port's link beside it and not as a third member: the release build for AArch64 passes the record of two words in two registers and a record of three members through memory, which the loan's word would write at every turn. Rust fixes no calling convention, so that is a reading of that build and no rule of the language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Recoveries {
    /// The recoveries begun.
    pub(crate) begun: u64,
    /// The recoveries that left the link up.
    pub(crate) left_up: u64,
}

// The look's record is two words, and the option of the look's pair is as long as the option of the record alone: the link's spare values serve the pair's absent form, so the link adds no byte to the report.
const _: () = assert!(size_of::<Recoveries>() == 16);
const _: () = assert!(size_of::<Option<(Recoveries, Link)>>() == size_of::<Option<Recoveries>>());

/// What the polling thread's finished turns left.
///
/// THE MEMBERS STAND AS DECLARED: the structure has the C representation, so its members stand in the order of their declarations, each at the first offset of its alignment behind the member ahead of it. The order holds whatever the members hold; a member's offset holds while the sizes and the alignments of the members ahead of it do. The members aligned to eight bytes are declared first and, in the cases' build, the two narrower ones last, so that no padding stands between two of them. A turn's report writes `engine`, `refused_reports` and `poll_turns` in every pass and `peers` where the turn gives rows. Under the default representation the compiler orders a structure's members as it chooses, and its choice can follow the members' niches, which change with what a member holds: the option of the look's pair takes the link's spare values for its absent form, as the assertion beside [`Recoveries`] holds. Declared so, a member's niche moves no member. A new member aligned to eight bytes goes behind the last such member, and a narrower one goes last. The shell that holds this structure is aligned to 128 bytes, so eight bytes added here can add 128 to the shell. The order and the size are kept for the time of a polling turn, which a change of either can move: time an idle turn ahead of a change that moves a member or adds one, and behind it.
#[derive(Default)]
#[repr(C)]
struct Turns {
    /// The client port's counts and their instant, as the last look that wrote them left them.
    port: PortRead,
    /// The client port's recoveries and its link as the last look that wrote them found them, one pair of one write; absent until a look has written them, and for the runtime's life over a transport with no port. The snapshot reads the link of an absent pair as up. The link stands in the pair and is no member of its own: a member of its own takes eight bytes of this structure, and in the pair the link takes none, which the assertion beside [`Recoveries`] holds.
    looked: Option<(Recoveries, Link)>,
    /// One row for each endpoint, in endpoint order, as the last finished turn left them: written with the counters of the last turn that could have changed one, and kept by every turn since; no row until a turn has recorded them. NO ROW IS ALLOCATED BEHIND THE START: the capacity is the count of endpoints the shell was made for, and a report writes within it.
    peers: Vec<PeerRow>,
    /// The engine's counters as the last finished turn left them, recorded ahead of that turn's terminals; absent until one has recorded them. Its three members of [`TurnedDown`] are written by the last turn behind which the driver's word of its refusals read true and kept by every turn since.
    engine: Option<driver::Counters>,
    /// The driver's row of the runtime's first endpoint as the last finished turn of the serving loop left it: whether its last activating READY named the slot's declared shard, the slot's fault where it named another, and the client's session, whose count of activating READYs moves only where the client took one. Absent until a turn of the serving loop has finished: a turn of the planted start's wait writes none.
    #[cfg(test)]
    peer: Option<driver::PeerRow>,
    /// The driver's own whole snapshot, [`Driver::counters`](driver::Driver::counters), as the last finished turn of the serving loop left it.
    #[cfg(test)]
    driver_counters: Option<driver::Counters>,
    /// The reports the table refused over every finished turn: zero for a polling side that answers each start once under the start's key, the admission ahead of the terminal and the retirement behind it.
    refused_reports: u64,
    /// The finished turns, one for each report: written in the report's own section and by nothing else, so neither a stop nor a session's loss or return sets it back.
    poll_turns: u64,
    /// The count of finished turns at which the last turn that returned from its call stood: `poll_turns`, or one less while the last counted turn is between its report and its return. [`Shell::turned`] alone writes it.
    returned_turns: u64,
    /// The place among the finished turns of the first turn of the span that the last opening snapshot began, one above that snapshot's `poll_turns`; zero while no snapshot has opened a span.
    span_first: u64,
    /// The longest turn of the span, in microseconds, among its turns that returned; zero in a span of which none has.
    longest_us: u64,
    /// The starts the polling side's driver did not take and the table took back.
    #[cfg(test)]
    returned_starts: u64,
    /// The records the polling side read over every finished turn: the listed ones its pass reads, and every record where a turn listed its requests anew.
    #[cfg(test)]
    visited_records: u64,
    /// The writes the polling side's looks at the port made: one for each look that read the port, ended its counts or found its recoveries or its link changed.
    #[cfg(test)]
    port_writes: u64,
    /// The bytes the start's one budget held as used where the body told its starter, behind the last charge of the start.
    #[cfg(test)]
    charged: usize,
    /// What the polling side's body left behind its return, once it returned.
    #[cfg(test)]
    left_behind: Option<LeftBehind>,
    /// The data leases of the receive view as the last finished turn left them: the received fragments the engine still held.
    #[cfg(test)]
    leases_held: u32,
}

// The report of the product build is its members with no byte between two of them, so a member that joins the report is entered here. The sum holds no member's own size: the engine's counters grow the report as they grow.
#[cfg(not(test))]
const _: () = assert!(
    size_of::<Turns>()
        == size_of::<PortRead>()
            + size_of::<Option<(Recoveries, Link)>>()
            + size_of::<Vec<PeerRow>>()
            + size_of::<Option<driver::Counters>>()
            + size_of::<u64>()
            + size_of::<u64>()
            + size_of::<u64>()
            + size_of::<u64>()
            + size_of::<u64>()
);

/// What a case reads behind the return of the polling side's body and ahead of the pools' release: the data leases the receive view still counts, and the receive boxes the release board still counts as reserved, `None` where the board took no fresh fetch core to read them through.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LeftBehind {
    pub(crate) data_leases: u32,
    pub(crate) reserved: Option<u32>,
}

impl Shell {
    /// A shell over `table` for a runtime of `endpoints` endpoints, whose clock reads zero now and whose engine has reported nothing. NO ROW IS ALLOCATED BEHIND THE START: the storage of the endpoints' rows, one row an endpoint, is allocated here and nowhere else, with no row written.
    pub(crate) fn new(table: table::Table, endpoints: usize) -> Arc<Self> {
        let turns = Turns {
            peers: Vec::with_capacity(endpoints),
            ..Turns::default()
        };
        Arc::new(Self {
            lock: Shared::new(table, Monotonic::start()),
            turns: Mutex::new(turns),
            noted: AtomicBool::new(false),
            tell: Arc::new(Tell::new()),
            acquired: Mutex::new(Some(Vec::new())),
            poll_clock: Mutex::new(None),
        })
    }

    /// Names `clock`, the id of the calling thread's own CPU-time clock, as the polling thread's, or takes the name back with `None`. THE NAMED CLOCK IS A LIVE THREAD'S: the polling thread calls this ahead of its polling body and, with `None`, as the last act of its body, and nothing else calls it.
    pub(crate) fn clocked(&self, clock: Option<libc::clockid_t>) {
        *(self.poll_clock.lock()).unwrap_or_else(PoisonError::into_inner) = clock;
    }

    /// Notes a bring-up stage the start completed, behind the stages noted before it. Behind a containment's notice, which took the list, it notes nothing.
    pub(crate) fn acquired(&self, stage: bringup::Stage) {
        let mut acquired = self.acquired.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(acquired) = acquired.as_mut() {
            acquired.push(stage);
        }
    }

    /// Publishes a containment, from whichever thread contains. WAKE FIRST, THEN HOLD: the table is contained under its lock, which ends every request that has no terminal `Contained`, refuses every later lend, get, invalidate, put and rekey `Contained` and wakes every waiter, a rekey's caller and the polling thread; the notice is then told, naming the stages the start had completed, which wakes a start or a stop that waits on the polling thread. The call returns behind both, so its caller may hold its thread for good behind it.
    ///
    /// NOTHING IS ALLOCATED HERE, AND THE NOTICE IS TOLD ONCE: a thread that is asked to contain stands between the request and its park, where a refused allocation would end the process the park is there to keep. So the notice takes the list of the completed stages out of the shell in place of a copy, and the table's containment, its marks and its signals allocate nothing. Every containment is told behind the start's last acquisition, in a stage that refuses, in the release, while the runtime serves, behind its stop's join or behind the bring-up's call, so the list the first one takes is whole. A later call finds the list taken: it contains the table again, which ends no request, and tells no second notice, so it returns behind the table's containment alone. The first notice stands until a start or a stop reads it, and a second one would have held the same list.
    pub(crate) fn contain(&self) {
        self.lock.contain();
        let mut acquired = self.acquired.lock().unwrap_or_else(PoisonError::into_inner);
        let held = acquired.take();
        drop(acquired);
        if let Some(held) = held {
            self.tell.send(Err(StartError::Contained { held }));
        }
    }

    /// Records a polling turn's report: the driver's common counters as the turn left them, [`Driver::common`](driver::Driver::common), of which it takes every member but the three of [`TurnedDown`], which that read holds as zero; `turned_down`, those three where the driver's word of its refusals read true behind the turn, which a get that an engine refused sets as well, and `None` where it read false; `rows`, the driver's row of each endpoint in endpoint order where the turn could have changed one and `None` where the driver's word said that none changed, one turn more in the count of the finished turns, and `refused`, a count of reports that the table refused, added to the count of the turns before it. The polling side calls it once a turn, ahead of the turn's publication of its terminals, so no caller holds a completion of a turn whose counters it cannot read yet, and passes here the starts the table would not take back.
    ///
    /// Rows that are given replace the rows of the turn before whole, under the one take of the lock that writes the counters, and a report with none keeps the rows it holds, which the driver's word says are the turn's. The three counts of `turned_down` stand by the same rule: given, they replace the three the report holds, under the same take of the lock; a report with none keeps the three it holds, which the driver's word says are the turn's, and a first report with none holds each as zero, which a driver that has counted nothing holds. ONE DRIVER REPORTS INTO A SHELL: a start makes its shell and its body builds the one driver that reports into it, so the three that a report keeps are that driver's; a second driver's report under a false word would keep the first one's. So each read finds what one finished turn left. The same take of the lock adds the turn to the count, so a snapshot holds the counters and the count of one report. NO ROW IS ALLOCATED BEHIND THE START: the write stays within the storage the shell was made with, and a row past the count of endpoints the shell was made for is dropped. A driver gives one row for each of its endpoints, which are the configuration's clients, so no report of a runtime holds such a row.
    ///
    /// THE REPORT STANDS INLINE IN THE TURN: the counters are some hundreds of bytes that the turn sums in registers. Inline, the turn stores them once, under the lock; out of line it stores them to its stack and this function copies them again, which an idle turn pays in every pass. With the rows' trait object among its parameters the compiler left this function out of line at the turn's call, so the attribute forces it.
    #[inline(always)]
    pub(crate) fn report(
        &self,
        counters: driver::Counters,
        turned_down: Option<TurnedDown>,
        rows: Option<&mut dyn Iterator<Item = PeerRow>>,
        refused: usize,
    ) {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        match (&mut turns.engine, turned_down) {
            // A TURN UNDER A FALSE WORD WRITES NONE OF THE THREE: the pattern names every member of the driver's counters, so a member that joins them is entered here, among the turn's or among the three.
            (Some(held), None) => {
                let driver::Counters {
                    fetch,
                    refusals,
                    entries_in_use,
                    late_results,
                    failed_polls,
                    last_failure,
                    strangers,
                    received,
                    stale,
                    put_refusals: _,
                    invalidate_refusals: _,
                    put_source_waits: _,
                } = counters;
                held.fetch = fetch;
                held.refusals = refusals;
                held.entries_in_use = entries_in_use;
                held.late_results = late_results;
                held.failed_polls = failed_polls;
                held.last_failure = last_failure;
                held.strangers = strangers;
                held.received = received;
                held.stale = stale;
            }
            (held, turned_down) => {
                let (put_refusals, invalidate_refusals, put_source_waits) =
                    turned_down.unwrap_or_default();
                *held = Some(driver::Counters {
                    put_refusals,
                    invalidate_refusals,
                    put_source_waits,
                    ..counters
                });
            }
        }
        if let Some(rows) = rows {
            let reserved = turns.peers.capacity();
            turns.peers.clear();
            turns.peers.extend(rows.take(reserved));
        }
        turns.poll_turns = turns.poll_turns.saturating_add(1);
        turns.refused_reports = (turns.refused_reports).saturating_add(refused as u64);
    }

    /// Folds the length of the turn that returns into what the snapshot states of the longest turn. A TURN'S LENGTH ENDS AT ITS RETURN: `began_us` is the turn's own time, which its drain read, and `ended_us` one reading of the same clock that the turn makes as its last act, behind its publication and its count of refused reports. The polling side calls this once for each turn that made a report, behind that reading, and for no pass that found admission closed, which makes no report and returns ahead of it. The reading stands ahead of this call's section of the report's lock, so a turn's length holds no wait for that lock and nothing of the fold.
    ///
    /// The section marks the last counted turn as returned, so a snapshot can tell that the longest turn it holds is of the turns its count names, and keeps the maximum where the turn stands in the span that the last opening snapshot began. THE COST IS THE TURN'S: one reading of the clock, one section of the report's lock, a compare, and one or two stores.
    pub(crate) fn turned(&self, began_us: u64, ended_us: u64) {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.returned_turns = turns.poll_turns;
        if turns.span_first != 0 && turns.poll_turns >= turns.span_first {
            turns.longest_us = turns.longest_us.max(ended_us.saturating_sub(began_us));
        }
    }

    /// Takes the note a call of the counters left, and returns whether one stood. The polling side calls it once a turn where its transport has a port; a turn that finds none stores nothing to the note.
    pub(crate) fn take_note(&self) -> bool {
        self.noted.load(Ordering::SeqCst) && self.noted.swap(false, Ordering::SeqCst)
    }

    /// Adds `refused`, the count of the reports the table refused in a turn's publication, to the count of the turns before it. The polling side calls it behind that publication, and only for a turn the table refused a report of.
    pub(crate) fn refused(&self, refused: usize) {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.refused_reports = (turns.refused_reports).saturating_add(refused as u64);
    }

    /// Writes what a look at the client's port found: `recoveries`, the port's recoveries as the look's one copy of the transport's report counts them, `link`, the transport's own link as the same look read it, and `read`, the port's seven members where the look read the port or ended its counts: the six counts of one read with that read's instant, or all seven absent. ONE WRITE HOLDS ONE READ: the seven change together, and with them the recoveries and the link of the look that changes them, under one hold of the lock of the turn's report and nowhere else, so no snapshot holds counts of two reads, none holds the seven ended beside the recoveries of an earlier look, and none counts a recovery beside the link of the look before it. The polling side calls it behind a turn's publication, for a look that read the port, ended its counts or found its recoveries or its link changed, behind the port's read and with no lock held across that read.
    pub(crate) fn port(&self, read: Option<PortRead>, recoveries: Recoveries, link: Link) {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(read) = read {
            turns.port = read;
        }
        turns.looked = Some((recoveries, link));
        #[cfg(test)]
        {
            turns.port_writes += 1;
        }
    }

    /// The writes the polling side's looks at the port made.
    #[cfg(test)]
    pub(crate) fn port_writes(&self) -> u64 {
        let turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.port_writes
    }

    /// The reports the table refused over every finished turn.
    #[cfg(test)]
    pub(crate) fn refused_reports(&self) -> u64 {
        let turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.refused_reports
    }

    /// Notes a start that the polling side's driver did not take and the table took back: the request waits in its entry again, and nothing of it is lost.
    #[cfg(test)]
    pub(crate) fn returned(&self) {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.returned_starts += 1;
    }

    /// The starts the table took back from the polling side.
    #[cfg(test)]
    pub(crate) fn returned_starts(&self) -> u64 {
        let turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.returned_starts
    }

    /// Adds `visited`, the records a turn read, to the count of the turns before it.
    #[cfg(test)]
    pub(crate) fn visited(&self, visited: u64) {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.visited_records += visited;
    }

    /// The records the polling side's passes read, turn by turn: the listed records each pass read and every record where a turn listed its requests anew. A start's or a cancel's lookup of its own entry is outside the count, and a turn adds its count ahead of publishing its reports.
    #[cfg(test)]
    pub(crate) fn visited_records(&self) -> u64 {
        let turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.visited_records
    }

    /// Notes the bytes the start's one budget holds as used, where the body tells its starter.
    #[cfg(test)]
    pub(crate) fn charged(&self, used: usize) {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.charged = used;
    }

    /// The bytes the start's one budget held as used where the body told its starter.
    #[cfg(test)]
    pub(crate) fn charged_bytes(&self) -> usize {
        let turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.charged
    }

    /// Notes the data leases of the receive view as a polling turn left them.
    #[cfg(test)]
    pub(crate) fn leased(&self, held: u32) {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.leases_held = held;
    }

    /// The data leases of the receive view at the end of the last finished turn.
    #[cfg(test)]
    pub(crate) fn leases_held(&self) -> u32 {
        let turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.leases_held
    }

    /// Notes the driver's row of the runtime's first endpoint as a polling turn left it.
    #[cfg(test)]
    pub(crate) fn peered(&self, row: Option<driver::PeerRow>) {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.peer = row;
    }

    /// The driver's row of the runtime's first endpoint as the last finished turn of the serving loop left it, or `None` while no turn of that loop has finished.
    #[cfg(test)]
    pub(crate) fn peer(&self) -> Option<driver::PeerRow> {
        let turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.peer
    }

    /// Notes the driver's own whole snapshot as a polling turn left it.
    #[cfg(test)]
    pub(crate) fn counted(&self, counters: driver::Counters) {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.driver_counters = Some(counters);
    }

    /// The driver's own whole snapshot as the last finished turn of the serving loop left it, or `None` while no turn of that loop has finished. The report takes none of its members from it: a case holds the two against each other.
    #[cfg(test)]
    pub(crate) fn driver_counters(&self) -> Option<driver::Counters> {
        let turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.driver_counters
    }

    /// Notes what the polling side's body left behind its return.
    #[cfg(test)]
    pub(crate) fn left(&self, left: LeftBehind) {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.left_behind = Some(left);
    }

    /// What the polling side's body left behind its return, or `None` while it runs.
    #[cfg(test)]
    pub(crate) fn left_behind(&self) -> Option<LeftBehind> {
        let turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.left_behind
    }

    /// A handle to this shell's requests.
    pub(crate) fn handle(self: &Arc<Self>) -> Handle {
        Handle {
            shell: Arc::clone(self),
        }
    }
}

/// What a take or a wait of a ticket found.
#[derive(Debug)]
#[must_use = "the take removed the request's one completion: unread, its outcome and bytes are lost and the ticket reads `Gone`"]
pub enum Taken {
    /// The request has no terminal yet; a wait never answers so.
    Pending,
    /// The request's one completion, which this call removed from the table.
    Done(Completion),
    /// The ticket names no request: its completion was taken, it was cancelled, or its entry holds a later request.
    Gone,
}

/// One owned snapshot of the runtime's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    /// The engine's fetch counters over the client's life, as the last finished turn left them; absent until a turn has finished. A turn records them ahead of the terminals it publishes for the driver, so a caller that holds a completion the driver decided reads counters that hold that turn. A terminal the table wrote itself, at a deadline, at the stop or at a containment, stands behind no such record: its completion can be in hand while the counters are absent or hold an earlier turn. The classes are the engine's decisions and count no completion: a get the engine completed and the driver then ended `Failed`, for fragments whose manifest names allocation zero, counts as complete.
    pub fetch: Option<FetchReport>,
    /// The gets the engine refused at admission, by cause, as the last finished turn left them; absent until a turn has finished. Each field counts a get once, at its first admission offer that the engine refuses for that cause: later refusals of that get for that cause add nothing, one get can count in more than one field, and a turn that does not offer a get does not refuse it. So each field is the number of gets the engine refused at least once for its cause, at most the gets callers submitted. No field tells how many gets waited or how long one waited, and none counts callers, `Busy` calls that got no ticket, lost packets or the peer's refusals. The request driver keeps the four counts, and the engine's own counts of refused offers reach no field.
    pub refusals: Option<AdmissionRefusals>,
    /// Entries that hold something at this call, each once: lent, or holding a request, its unread completion, a taken completion not yet dropped, or what a request left to return. An entry outside the count is not thereby free: one that retired at its last generation, and one a proven stop discharged with its buffer gone, take no further request. A count, at the width the contract gives every count.
    pub entries_in_use: u64,
    /// The lends, puts and submits refused `Busy`, and no rekey.
    pub busy: u64,
    /// Results that a reply of the owner decided and that were dropped behind a terminal or a cancel: the table's, and the driver's own as of the last finished turn. A cancelled put's conclusive answer counts here when it arrives, which is no fault; an `Unknown` put and a get the engine failed with no deciding endpoint do not. The count says of no request whether it took effect. The sum of the two counts saturates at the largest value.
    pub late_results: u64,
    /// Datagrams the request driver dropped at its receive as of no configured endpoint, as the last finished turn left the count: the transport attributed them to no peer, or to a peer index the runtime holds no client for. None of them reached a client. Zero until a turn has finished, which is the count: no datagram is received ahead of the first turn. Over the native port the count stays zero: the port refuses a frame of a source that is no configured peer at its own frame check and counts it in its own report, of which the snapshot holds the two counts of recoveries alone, so a zero is no sign that no such frame came.
    pub strangers: u64,
    /// Datagrams the client's port handed the request driver, as the last finished turn left the count, the dropped ones among them.
    pub received: u64,
    /// Of `received`, the frames that arrived whole and that the client refused as too late: their sequence lies below the replay window of the active session they name. As the last finished turn left the count.
    pub stale: u64,
    /// The count of inbound packets the host's bandwidth allowance queued or dropped, as the last read of the client's port gave it. This member and the six behind it are the port's: all seven are absent until a first read of the port, on a transport that has no port, and, for the rest of the runtime's life, from the turn whose report first shows a recovery of the port begun or its link other than up. Between two reads the seven stay as written. A count the port has no name for, and a count whose read the port's driver reports as failed, is absent by itself, and hides none of its neighbours; only a zero that a read gave reads zero. A fetch of the five allowances that fails at the device gives each of the five absent, together, where the linked native install was built from the patches of `crates/spdk-sys/native/patches/`.
    pub bw_in_allowance_exceeded: Option<u64>,
    /// The count of outbound packets the host's bandwidth allowance queued or dropped.
    pub bw_out_allowance_exceeded: Option<u64>,
    /// The count of packets the host's allowance of packets a second queued or dropped.
    pub pps_allowance_exceeded: Option<u64>,
    /// The count of packets dropped because the host's allowance of tracked connections was spent.
    pub conntrack_allowance_exceeded: Option<u64>,
    /// The count of packets dropped because the rate of traffic to link-local services passed the most allowed for the client's network interface: this allowance is the interface's, not the host's.
    pub linklocal_allowance_exceeded: Option<u64>,
    /// The frames the client's port missed for want of a receive buffer, where the port reads such a count. The native port reads none: on it this member is absent at every read, which is no sign of zero missed frames. The count is withheld there because the safety of its read is not established.
    pub rx_missed: Option<u64>,
    /// The instant of the port read the six counts above are of: the runtime's clock, in microseconds, as the polling thread read it where its turn took the note that asked the read, ahead of the read's first device call. It dates the read even where a count is absent. A call of the counters waits for no read: it leaves a note, and the next turn to reach its pickup takes the note and reads the port where no read was made yet or [`PORT_READ_INTERVAL_US`](super::PORT_READ_INTERVAL_US) lie between the last read's instant and that turn's reading of the clock. A caller that needs counts read at or past an instant of its own takes that instant from [`Handle::now_us`] and calls again until this member is present and at or past it, bounding its wait by its own clock: behind a recovery of the port, and on a transport with no port, the member stays absent.
    pub port_read_us: Option<u64>,
    /// The client's polls in which the transport failed a receive or a send, or a frame failed to encode or tag, at least once, as the last finished turn left the count; absent until a turn has finished. It counts polls and not failures: a poll that fails twice counts once. A send the transport took short, or took none of with no error, is no failure, and neither is an invalidate the transport fails at its offer, which the engine reads as no room and the request driver offers again while it is pending. This member and the three behind it count over the runtime's life: no recovery, session, lost link or stop sets one back. Under an owner that stays silent on a serving port the count stays flat, so a rise of it tells a receive or a send that the transport failed from such an owner.
    pub failed_polls: Option<u64>,
    /// What the last failed poll recorded, its last failure where it failed more than once: absent while no poll has failed; `Some(None)` for a closed transport, a failure with no error number and a frame that failed to encode or tag alike; else the transport's error number. A send whose every packet the device refused to prepare carries the number the device's driver left, which is 0 where the driver set none: `Some(Some(0))` is a failure all the same. The value stays behind later polls that the transport served, so a rise of [`failed_polls`](Self::failed_polls) between two snapshots is what shows a new failure.
    pub last_failure: Option<Option<i32>>,
    /// The recoveries of the client's port begun. A recovery begins where the device announces a reset, where a checked reset-cause counter rises or cannot be read, and where a post may have left a frame with the device; none begins where the polling thread reads that a stop or a containment has closed admission, or while the link is not up; one whose watchdog could not arm counts, though it touched no device. This member and the one behind it are the native transport's own counts, as the last look at the port counted them. Until the first look's write they read absent, also over a port: that look stands behind the first turn's publication and the port's service. A transport that has no port reads them absent for the runtime's life. The polling thread's look at the port writes them, behind the call where a recovery of the port runs behind its turn's publication: a recovery shows only once it has returned, and the write that ends the seven members of the port carries them, so the snapshot of the look that ends the seven counts the recovery that ended them. The seven read absent ahead of a first read as well: where they are absent and this member reads `Some(0)`, no recovery had begun at the last look and no read of the port was made yet. A snapshot taken between the write of a turn's report and the look behind that turn holds [`failed_polls`](Self::failed_polls) and [`last_failure`](Self::last_failure) of that turn beside these two and the seven as the look before left them, for the whole of a recovery that runs between the two: behind the first turn's report these two and the seven are absent still, on a port as on a transport with none.
    pub port_resets: Option<u64>,
    /// The recoveries of the client's port that left its link up: every stage succeeded and the watchdog was disarmed before it expired. It equals [`port_resets`](Self::port_resets) or is one less. One less means that the last recovery left the link down or lost. Neither this member nor [`port_resets`](Self::port_resets), [`failed_polls`](Self::failed_polls) or [`last_failure`](Self::last_failure) tells which; [`link`](Self::link) does, which the same look writes with this member and with `port_resets`. Each poll then fails at its receive, so from the next finished turn on [`failed_polls`](Self::failed_polls) rises at every finished turn and [`last_failure`](Self::last_failure) reads `Some(None)`.
    pub port_recoveries: Option<u64>,
    /// The link of the client's port: the native transport's own state, copied as the polling thread's last look at the port read it, behind its turn's publication and the port's service. From the runtime's start until a look writes another value it reads [`Link::Up`]: for the runtime's life over a transport that has no port, and over a port ahead of the first look, where [`port_resets`](Self::port_resets) and [`port_recoveries`](Self::port_recoveries) read absent and so tell that no look has been made. It reads [`Link::Down`] behind a recovery whose restart failed and whose second stop of the port is proven, and [`Link::Lost`] where a look follows a recovery whose stop stayed unproven, whose watchdog expired or whose watchdog refused its arm. Under the parking supervisor no such look is known to follow: the polling thread parks ahead of it, and the snapshot keeps the link of the look before, `Up` where no recovery had failed, as the last paragraph here tells. Under the controller supervisor the polling thread goes on behind the controller's acknowledgement, and the look behind it writes `Lost`. `Lost` is never read as `Down`, and no other member decides the value. The look that counts a recovery writes the link that recovery left in the same write, so a snapshot in which [`port_recoveries`](Self::port_recoveries) reads one less than [`port_resets`](Self::port_resets) reads here which of the two the last recovery left.
    ///
    /// `Down` and `Lost` each serve no further request in this process. Behind `Down` the service stops the runtime, reads the stop's report and starts in a new process behind a completed release. `Lost` proves no stop and is never treated as `Down`: the service stops the runtime and reads the stop's report there too. A stop that returns its release leaves the process free to end, with the memory of a held stage kept for the life of the process; where the stop returns on a containment's notice, with no release, the device is not shown stopped, and the service keeps the process and its memory until the host or the device is contained from outside.
    ///
    /// The member is of the last look. A park stands behind the turn's publication and ahead of its look: under the parking supervisor a stop of the port that stays unproven and a recovery that passes its deadline park the polling thread inside the call where a recovery of the port runs, so the snapshot keeps the link of the look before, and a snapshot that reads `Up` does not show that the polling thread runs. A start refuses a recovery watch whose watchdog worker did not start, and a recovery's arm is refused otherwise only behind a recovery that passed its deadline, which parks the thread the same way: no path is known by which a started runtime under that supervisor finishes a look with the link lost, so a service does not wait for `Lost` to learn that its port's link is lost. Under the controller supervisor the polling thread goes on behind the controller's acknowledgement, and the look behind it writes `Lost`. A turn that finds admission closed makes no look. The member names the link's states and no state of the polling thread, and no link is written ahead of a park, where the runtime tells its containment. A caller that a completion of a turn woke can read the counters ahead of that turn's look or behind it, and the completion does not tell which; a completion that a later turn published stands behind that look, since the polling thread makes a turn's look ahead of the next turn's publication.
    pub link: Link,
    /// The turns of the polling thread that ended in a report, over the runtime's life: 0 until a turn has finished and one more behind each, whatever the turn did, an idle turn, one whose poll failed and one over a transport with no port alike. The count never falls and never starts again, across a session's loss and its return and behind a stop, where it reads the last turn's count; at the largest count it stands. A pass of the polling thread that finds admission closed returns ahead of the driver's turn, makes no report and is not counted.
    pub poll_turns: u64,
    /// The longest turn of the polling thread, in microseconds, among the turns that [`poll_turns`](Self::poll_turns) counts above the count of the last snapshot that opened a span, [`Handle::counters_opening`]: a maximum of that span, and none of the runtime's life or of its last turn. It is read in the section that reads `poll_turns`, so one snapshot states both for one range of turns.
    ///
    /// It reads absent, and never zero in a missing reading's place, in three cases: no snapshot has opened a span; no turn has been counted since the one that did; and the last counted turn has not returned from its call, so its length is not in the maximum yet. A snapshot taken a moment later, behind that return, states it.
    ///
    /// A TURN'S LENGTH ENDS AT ITS RETURN: a turn's length is the difference of two readings of the runtime's clock, in whole microseconds, so 0 and 1 are lengths. The first is the turn's own time, read as the turn takes the table's work; the second is read as the last act of the turn's call, behind the publication of what the turn decided, its wakes and the count of the reports the table refused. The length holds the turn's pickup of a note of the counters, the driver's turn with the cleanup the poll itself makes of what the device returned, and the publication. It holds no wait for the table's lock ahead of the turn's time, no recovery of the port and no look at the port with its read of the port's counts, which stand behind the call, and no wait between two turns. The fold of the length into the maximum stands behind the second reading, so the length holds no wait for the report's lock there. It is wall time: where the system had the thread off its processor inside a turn, the length holds that time. It is no bound on the wait of a datagram, which also waits through the work between two turns.
    ///
    /// Every turn that made a report is timed, an idle one and one whose poll failed among them; a pass that finds admission closed is neither counted nor timed. The runtime keeps no lengths beside the maximum, so it states no median and no percentile of them.
    pub poll_longest_us: Option<u64>,
    /// The key epoch the runtime's clients hold their key at, as the table holds it at this call: the configuration's `key_epoch` from the start, and from then on the epoch of the last rekey that read [`Rekeyed::Done`] or would have. It is written with [`rekeys_decided`](Self::rekeys_decided), in one section with it, so one snapshot tells the epoch in force behind the decision it counts.
    pub key_epoch: u32,
    /// The rekeys that a turn claimed and decided, the refused ones among them. A rekey's own number, the `decision` of its [`Rekeyed`], is the value this count takes when that decision is finished.
    pub rekeys_decided: u64,
    /// The puts the engine refused at admission, by cause, as the last finished turn left them; absent until a turn has finished, and present from then on, a zero being a count of zero. This member and the two behind it are the request driver's counts over the runtime's life and over all its clients: no read, session or stop sets one back, and behind a stop each reads as the last finished turn left it. Each field counts a put once, at its first admission offer that the engine refuses for that cause: no session, request pressure or no route. For a put, `request_pressure` counts the engine's answer `RequestPressure`, which the engine gives in each of these cases: the session's slot cap, the request table or the wire generations refuse the request; or the owner stated a share for the active session's uploads and the client's live uploads number that share or more; or the owner stated a share, at most one of the request slots in effect is left and the client's live uploads number half of the slots in effect or more, while a get holds a slot or was refused for request pressure. The live uploads are the client's and not the session's: an upload of an ended session stays live while the device holds a source slot of it, so a put can count here though the active session has begun no upload and request slots are free. The slots in effect are the least of the session's slot cap, the request table's slots and the table's cap on one peer's live requests, and half of them is rounded up. The field does not tell the cases apart. Later refusals of that put for that cause add nothing, one put can count in more than one field, and a turn that does not offer a put does not refuse it: behind a put the engine refused for its room a turn offers that engine no later put while the stop stands, so no field tells how many puts waited or how long one waited.
    pub put_refusals: Option<PutRefusals>,
    /// The invalidates the engine refused at admission, by the cause the engine returned, as the last finished turn left them; absent until a turn has finished. Each field counts an invalidate once, at its first admission offer that the engine refuses for that cause: no session, request pressure, no route, or request numbers that its client has spent. `request_pressure` counts the engine's answer `RequestPressure`: the session had no send sequence left, which ends the session, or the transport did not report the frame taken, because the frame failed to encode or tag or the transport refused it or failed its send; the field does not tell those apart. That no frame was reported taken is not the test: an engine with no session, with no route or with its request numbers spent reports none taken either and gives an answer of its own, which counts under its own field. The answer tells what the transport reported at that offer and nothing of delivery: an invalidate whose frame the transport reports taken counts nothing here, one that its device may hold among them. An invalidate that a turn does not offer adds nothing, one that waits behind a sent invalidate of its key and interval and one held back behind a frame the transport refused in that turn among them. One invalidate can count in two fields: where its send finds the send sequence spent it counts for request pressure, and for no session at its next offer.
    pub invalidate_refusals: Option<InvalidateRefusals>,
    /// The puts whose fragment the engine refused for want of a source slot, as the last finished turn left the count; absent until a turn has finished. A put counts once, the first time the engine refuses one of its fragments because no source slot is free for it, the last free slot that the engine keeps for another fragment among them; a fragment the engine refuses as not ready adds nothing. The count holds no admission refusal and no time spent waiting.
    pub put_source_waits: Option<u64>,
}

/// A handle to one runtime's requests, for any thread: `Send`, `Sync` and `Clone`.
///
/// A deadline is an instant on this runtime's clock, formed by a checked addition of a positive wait to [`now_us`](Self::now_us); it is never a duration, and never read off another clock. A ticket is kept until [`take`](Self::take) or [`wait`](Self::wait) returns [`Taken::Done`] for it, or until [`cancel`](Self::cancel): a ticket let go does neither, so its entry stays occupied until the table is dropped, and a service that loses every ticket reads `Busy` on an idle runtime.
///
/// A ticket is used with the runtime that issued it alone. The handle tells no issuer: it looks a ticket up by its entry and generation alone. Every table starts at generation 1, so the first tickets of any two runs are equal pairs, and a ticket carried from an earlier run, another runtime or another process matches a request of this one as a rule, not by chance. [`take`](Self::take) and [`wait`](Self::wait) then hand over that request's completion, another key's bytes among them, and its rightful ticket then reads [`Taken::Gone`]; [`cancel`](Self::cancel) ends it unread. The runtime neither detects nor refuses this, and [`Taken::Gone`] is certain only where the generations differ. A service that names requests outside the owning process gives them names of its own, bound to its run, and keeps the ticket inside.
#[derive(Clone)]
pub struct Handle {
    shell: Arc<Shell>,
}

/// A handle prints as its name alone: it holds no value of its own beside the runtime's shared table.
impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handle").finish_non_exhaustive()
    }
}

impl Handle {
    /// The reports the table refused over the polling thread's finished turns, which stays readable behind the runtime's stop.
    #[cfg(test)]
    pub(crate) fn refused_reports(&self) -> u64 {
        self.shell.refused_reports()
    }

    /// The writes the polling thread's looks at the port made, which a case reads between two turns.
    #[cfg(test)]
    pub(crate) fn port_writes(&self) -> u64 {
        self.shell.port_writes()
    }

    /// The data leases of the receive view at the end of the polling thread's last finished turn, which stays readable behind the runtime's stop.
    #[cfg(test)]
    pub(crate) fn leases_held(&self) -> u32 {
        self.shell.leases_held()
    }

    /// The driver's row of the runtime's first endpoint as the last finished turn of the polling thread's serving loop left it, which stays readable behind the runtime's stop: `None` while no turn of that loop has finished. A case reads here the session that the client's last activating READY left, and the count of its activating READYs. A READY frame that its transport handed in activated no session while neither shows it: a READY the client dropped changes neither, and no more does a repeat of the active session's READY, which the client accepts.
    #[cfg(test)]
    pub(crate) fn peer(&self) -> Option<driver::PeerRow> {
        self.shell.peer()
    }

    /// What the polling side's body left behind its return, which stays readable behind the runtime's stop.
    #[cfg(test)]
    pub(crate) fn left_behind(&self) -> Option<LeftBehind> {
        self.shell.left_behind()
    }

    /// The waiters the lock counts as parked on `entry`, for a case that waits until a caller stands in its wait before it wakes it.
    #[cfg(all(test, not(loom)))]
    pub(crate) fn parked_on(&self, entry: u32) -> u32 {
        self.shell.lock.sleepers(entry).1
    }

    /// Whether the runtime is contained, read from the table under its lock: for the client program's request words, which answer a contained runtime with one error. The read submits nothing and counts nothing.
    pub(crate) fn contained(&self) -> bool {
        self.shell.lock.contained()
    }

    /// The time on the runtime's one monotonic clock, in microseconds since the runtime's start.
    pub fn now_us(&self) -> u64 {
        self.shell.lock.now_us()
    }

    /// Submits a get of `key` under the configuration's caps, with `intended_us` as the caller's own instant and `deadline_us` on the runtime's clock.
    ///
    /// # Errors
    ///
    /// `Stopped` behind a stop, or `Contained` on a contained runtime; then `Busy` for a table with no free entry, and `Invalid` for a deadline not after the call. A refusal starts no request.
    pub fn get(
        &self,
        key: [u8; 32],
        intended_us: u64,
        deadline_us: u64,
    ) -> Result<Submitted, Refused> {
        (self.shell.lock).submit(key, Request::Get, intended_us, deadline_us)
    }

    /// Submits an invalidate of `key`'s cache versions `low..=high`.
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get) refuses, and `Invalid` for `low > high`.
    pub fn invalidate(
        &self,
        key: [u8; 32],
        low: u64,
        high: u64,
        intended_us: u64,
        deadline_us: u64,
    ) -> Result<Submitted, Refused> {
        let request = Request::Invalidate { low, high };
        (self.shell.lock).submit(key, request, intended_us, deadline_us)
    }

    /// Reserves one entry and lends its buffer for writing, metadata then body, with no ticket; the put's `attempted_us` is this call's. The loan names no key: it is no claim on one, and it starts no fill that a get can join.
    ///
    /// # Errors
    ///
    /// `Stopped` behind a stop, or `Contained` on a contained runtime, and `Busy` for a table with no free entry.
    pub fn lend(&self) -> Result<Lent, Refused> {
        let lent = self.shell.lock.lend()?;
        Ok(Lent {
            shell: Arc::clone(&self.shell),
            lent: Some(lent),
            written: 0,
        })
    }

    /// Reads and removes the completion of `ticket`'s request without waiting. At or after the request's deadline, with no terminal written, it writes the request's terminal and returns it: `Expired`, or `NotStarted` for a put that still waits in its entry, of which no send call was offered a frame.
    ///
    /// A put the polling thread has taken has two writers at its deadline, and either can come first. Where this call or a [`wait`](Self::wait) at or after the deadline writes the terminal, the put reads `Expired` whether or not a frame of it was offered: the table does not learn at a deadline that the engine never admitted a put. Where the polling thread's turn ends the put first, it reads the request driver's ending. The table writes `NotStarted` for a put only while it still waits in its entry, at its deadline and at a proven stop. A service treats each expired put as possibly published.
    pub fn take(&self, ticket: Ticket) -> Taken {
        self.taken(self.shell.lock.take(ticket))
    }

    /// Blocks until `ticket`'s request has its terminal or reaches its deadline, then answers as [`take`](Self::take) does; it never answers `Pending`. So a put the polling thread has taken reads `Expired` here where this call writes its terminal at the deadline, whether or not a frame of it was offered, and the request driver's ending where the polling thread's turn ended it first; the table writes `NotStarted` only where the put still waited in its entry. A service treats each expired put as possibly published.
    ///
    /// The wait does not spin ahead of its sleep. A ticket whose completion is already published returns at once, with no sleep; otherwise the caller's thread sleeps on its entry's condition and is woken at the completion. The polling thread makes that wake, at the end of the turn that published the completion, and every other request of the runtime waits for that wake. A wait can also be woken by a signal that an earlier request of its entry left behind, and by more than one; each time it reads its own request again, and it sleeps again only while that request is pending ahead of its deadline. A caller that polls [`take`](Self::take) spares itself its own wake and not another caller's. A service held to the product's latency has every caller of the runtime poll `take`, through every handle of it, a clone among them: the handles share the runtime's one polling thread. A caller that must sleep polls `take` up to a bound of its own and then calls `wait`.
    pub fn wait(&self, ticket: Ticket) -> Taken {
        self.taken(self.shell.lock.wait(ticket))
    }

    /// Cancels `ticket`'s request and returns whether this call did. The request ends once, unread, and an unread completion is discarded, a cancelled put's among them: no take follows a cancel. A cancel gives up the caller's interest; it does not confirm that the owner stopped a put, which may still publish or have published.
    pub fn cancel(&self, ticket: Ticket) -> bool {
        self.shell.lock.cancel(ticket)
    }

    /// Moves the runtime's one principal to `key` at `key_epoch` on the client of every endpoint, or on none, and blocks until the rekey is answered or `deadline_us`, an instant on the runtime's clock, has come.
    ///
    /// ALL OR NONE, AND NONE WHILE A REQUEST IS LIVE: one turn of the polling thread claims the rekey, behind every request submitted ahead of this call and ahead of every later one. It is refused `Busy` where one of the earlier ones still waits for the engine's room, is with the engine, or is an invalidate that awaits its acknowledgment; a [`Lent`] and an unread completion are no live request. Else every client changes its key and ends its session in that turn, or none does. The runtime drains nothing: its caller stops submitting and reads each request's end first.
    ///
    /// A session ends with a commit, and the runtime opens the next one under the new key by its session policy, which succeeds once the owner holds that key at that epoch. Until then a request that is offered while no endpoint of its slot has a session ends [`Outcome::OwnerUnavailable`], unsent; a put that waits in its entry to its deadline ends [`Outcome::NotStarted`], and a cancel ends its request as at any time: rekey the owner first, and count the gap as an outage. An error inside the commit, which is a defect, contains the runtime.
    ///
    /// The count of `Busy` refusals in [`Counters::busy`] counts no rekey. The call's answers come in this order: a closed table first, `Contained` ahead of `Stopped`; then another rekey's place, `Busy`; then the deadline, so a deadline not after the call reads [`Rekeyed::Expired`] behind those two refusals and not ahead of them.
    pub fn rekey(&self, key_epoch: u32, key: PrincipalKey, deadline_us: u64) -> Rekeyed {
        (self.shell.lock).rekey(Rekey::new(key_epoch, *key.bytes()), deadline_us)
    }

    /// An owned snapshot of the counters: the table's at this call, the engine's fetch counters and the request driver's counts as the last finished turn left them, with the count of those turns and the longest turn of the span a snapshot opened, the client port's as its last read gave them, and the port's recoveries and its link as the last look at the port found them.
    ///
    /// A NOTE WAKES NO THREAD: the call leaves a note for the polling thread and returns without waiting for a read of the port. Where the runtime's transport has a port, the next turn to reach its pickup takes the note and, at most once in [`PORT_READ_INTERVAL_US`](super::PORT_READ_INTERVAL_US), reads the port, which can cost that turn the port's admin-queue command; a service that never calls this causes no such read. A note left behind a turn's pickup waits for the next turn's, which a stop can forestall. The read can overlap the call that left its note: the polling thread can take the note and write the read while this call still copies, so the call can return that read's numbers.
    pub fn counters(&self) -> Counters {
        self.shell.noted.store(true, Ordering::SeqCst);
        serialize_before_sample();
        self.counters_unnoted()
    }

    /// The snapshot [`counters`](Self::counters) returns, with its note, whose section also opens a span of turns at the snapshot's own count: from this call on a snapshot's [`poll_longest_us`](Counters::poll_longest_us) is the longest of the turns counted above this snapshot's [`poll_turns`](Counters::poll_turns), until the next call opens another. The returned snapshot states the longest turn of the span that stood until it.
    ///
    /// A caller that measures a phase opens a span where the phase begins and reads plain snapshots where it ends. The count and the span open in one section, so the turn that the opening snapshot counts last belongs to the range ahead of it also where it returns behind this call, and the first turn of the span is the first one counted behind it. No call of [`counters`](Self::counters) empties the span, so the several snapshots a caller takes at one instant all state it. THE SPAN HAS ONE OPENER: the span is the runtime's, and a second caller that opens one ends the first caller's.
    pub fn counters_opening(&self) -> Counters {
        self.shell.noted.store(true, Ordering::SeqCst);
        serialize_before_sample();
        self.snapshot(true)
    }

    /// The CPU time, in microseconds, that the runtime's polling thread has run over its life, read at this call from that thread's own CPU-time clock; `None` until that thread has named its clock, which it does ahead of its polling body, from the end of the thread's body on, and where the clock gives no reading. A reading that is missing is `None` and never 0.
    ///
    /// THE NAMED CLOCK IS A LIVE THREAD'S: the read is one call of the kernel's inside a section of the lock under which the polling thread names its clock and takes the name back, so the clock read is of the thread that still runs the polling body. No turn takes that lock and no turn reads the clock, so a turn pays nothing for this reading; the call leaves no note and asks the polling thread nothing. The time is the thread's whole life's: the start's stages ran on the thread and are in it, so a caller that measures a range reads it where the range begins and where it ends and takes the difference.
    pub fn poll_cpu_us(&self) -> Option<u64> {
        let clock = (self.shell.poll_clock.lock()).unwrap_or_else(PoisonError::into_inner);
        let mut read = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `read` is a `timespec` that this frame owns and that stays valid for the write of one for the whole call, and the call keeps no pointer behind its return. The kernel resolves the clock's id at the call and writes nothing where it names no clock, so no memory rests on the id.
        let failed = unsafe { libc::clock_gettime((*clock)?, &raw mut read) };
        drop(clock);
        (failed == 0).then(|| micros(&read))?
    }

    /// The snapshot [`counters`](Self::counters) returns, with no note left and none taken: a copy that asks the polling thread nothing. The C boundary's call of the counters reads through it, since its record maps none of the port's seven members and a note of its own would ask a port read whose numbers no C caller reads.
    pub(crate) fn counters_unnoted(&self) -> Counters {
        self.snapshot(false)
    }

    /// One snapshot, built in one section of the report's lock, which opens a span of turns at the snapshot's count where `opens`.
    fn snapshot(&self, opens: bool) -> Counters {
        let table = self.shell.lock.counters();
        // The record is built under the report's lock, from a borrow of the engine's counters: copying them out of the lock first costs the call one more copy of the fetch report. With the lock held, the build takes no other lock and waits for nothing.
        let mut turns = (self.shell.turns.lock()).unwrap_or_else(PoisonError::into_inner);
        // ONE SNAPSHOT STATES THE COUNT AND THE LONGEST TURN FOR ONE RANGE: the longest turn is stated where a span stands open, a turn has been counted in it and the last counted turn has returned, so its length is in the maximum.
        let spanned = turns.span_first != 0 && turns.poll_turns >= turns.span_first;
        let longest =
            (spanned && turns.returned_turns == turns.poll_turns).then_some(turns.longest_us);
        if opens {
            (turns.span_first, turns.longest_us) = (turns.poll_turns.saturating_add(1), 0);
        }
        let (engine, port, looked) = (turns.engine.as_ref(), turns.port, turns.looked);
        let late = engine.map_or(0, |engine| engine.late_results);
        let [bw_in, bw_out, pps, conntrack, linklocal] = port.counts.allowances;
        Counters {
            fetch: engine.map(|engine| engine.fetch),
            refusals: engine.map(|engine| engine.refusals),
            entries_in_use: u64::from(table.entries_in_use),
            busy: table.busy,
            late_results: table.late_results.saturating_add(late),
            strangers: engine.map_or(0, |engine| engine.strangers),
            received: engine.map_or(0, |engine| engine.received),
            stale: engine.map_or(0, |engine| engine.stale),
            bw_in_allowance_exceeded: bw_in,
            bw_out_allowance_exceeded: bw_out,
            pps_allowance_exceeded: pps,
            conntrack_allowance_exceeded: conntrack,
            linklocal_allowance_exceeded: linklocal,
            rx_missed: port.counts.rx_missed,
            port_read_us: port.read_us,
            failed_polls: engine.map(|engine| engine.failed_polls),
            last_failure: engine.and_then(|engine| engine.last_failure),
            port_resets: looked.map(|(counted, _)| counted.begun),
            port_recoveries: looked.map(|(counted, _)| counted.left_up),
            // No look has written: the bring-up lends a port whose link is up, and a transport with no port has no link to lose.
            link: looked.map_or(Link::Up, |(_, link)| link),
            poll_turns: turns.poll_turns,
            poll_longest_us: longest,
            key_epoch: table.key_epoch,
            rekeys_decided: table.rekeys_decided,
            put_refusals: engine.map(|engine| engine.put_refusals),
            invalidate_refusals: engine.map(|engine| engine.invalidate_refusals),
            put_source_waits: engine.map(|engine| engine.put_source_waits),
        }
    }

    /// Copies the row of each configured endpoint, in configuration order, into `rows` and returns the count of rows: the rows are the request driver's own, as the last finished turn left them: a turn that could have changed a row writes them with its counters, ahead of the terminals its driver decided, and every other turn keeps them. Until a turn has finished the call returns 0 and writes nothing; from then on the count is the count of configured endpoints.
    ///
    /// A slice that holds fewer rows than the count is written none: the call returns the count, and the caller calls again with a slice that holds it. A longer slice keeps what stood behind the rows. The call waits for the lock of the turn's report alone, which is held for the copy, and allocates nothing. A NOTE WAKES NO THREAD: it leaves no note for the polling thread, so it causes no read of the client's port. The rows stay readable behind a stop, as the last turn left them.
    #[must_use = "the count says what was written: no row ahead of the first turn, and none into a slice that holds fewer rows than the count"]
    pub fn peers(&self, rows: &mut [PeerRow]) -> usize {
        self.peers_with(|held| {
            if let Some(room) = rows.get_mut(..held.len()) {
                room.copy_from_slice(held);
            }
            held.len()
        })
    }

    /// The rows [`peers`](Self::peers) copies, handed to `read` under the lock of the turn's report: the last finished turn's, in endpoint order, and none until a turn has finished. The C boundary's call of the rows reads through it, so it forms each row of the caller's record from the row held here with no copy between. `read` runs under the report's lock, which a turn's report waits for: it takes no lock and makes no call of the handle.
    pub(super) fn peers_with<R>(&self, read: impl FnOnce(&[PeerRow]) -> R) -> R {
        let turns = (self.shell.turns.lock()).unwrap_or_else(PoisonError::into_inner);
        read(&turns.peers)
    }

    fn taken(&self, taken: table::Taken) -> Taken {
        match taken {
            table::Taken::Pending { .. } => Taken::Pending,
            table::Taken::Gone => Taken::Gone,
            table::Taken::Done(done) => Taken::Done(Completion {
                shell: Arc::clone(&self.shell),
                done: Some(done),
            }),
        }
    }
}

/// `read`, a reading of a clock, in whole microseconds: a million for each of its seconds and one for each whole thousand of its nanoseconds. `None` for a reading with a negative member and for one whose microseconds pass a `u64`.
pub(crate) fn micros(read: &libc::timespec) -> Option<u64> {
    let whole = u64::try_from(read.tv_sec).ok()?.checked_mul(1_000_000)?;
    whole.checked_add(u64::try_from(read.tv_nsec).ok()? / 1_000)
}

/// One entry's buffer, lent for writing ahead of a put. Dropped unused, it returns its entry; held across a stop or a containment it stays valid, and its put is then refused `Stopped` or `Contained`.
#[must_use = "a lent buffer holds its entry until its put or its drop"]
pub struct Lent {
    shell: Arc<Shell>,
    /// The table's own lent buffer, until the put or the drop takes it.
    lent: Option<table::Lent>,
    /// The bytes [`write`](Self::write) copied on this loan.
    written: usize,
}

impl Lent {
    /// Copies `bytes` into the entry's buffer behind what this loan already wrote, metadata first and then the body, and returns whether it did: false, with nothing copied, where `bytes` pass the room left of the metadata cap plus the body cap. The copy runs outside the table's lock.
    #[must_use = "bytes that did not fit were not written"]
    pub fn write(&mut self, bytes: &[u8]) -> bool {
        let Some(buffer) = self.lent.as_mut().map(table::Lent::buffer) else {
            return false;
        };
        let Some(room) =
            (buffer.get_mut(self.written..)).and_then(|rest| rest.get_mut(..bytes.len()))
        else {
            return false;
        };
        room.copy_from_slice(bytes);
        self.written += bytes.len();
        true
    }

    /// The bytes written on this loan: zero at the lend, whatever an earlier loan left in the buffer.
    pub fn written(&self) -> usize {
        self.written
    }

    /// Submits a put of the bytes written on this loan for `key` at cache `version`, to live `ttl_ms` milliseconds. The three numbers stand in this order: the metadata's length, the body's length, the time to live. The two lengths sum to exactly the bytes written, which [`written`](Self::written) reads ahead of the put: the put publishes all of them and no others.
    ///
    /// The check holds the sum alone. A metadata length and a body length passed in each other's place keep the sum and are not refused.
    ///
    /// # Errors
    ///
    /// `Stopped` behind a stop, or `Contained` on a contained runtime, also for a buffer lent ahead of either; else `Invalid` for declared lengths whose checked sum differs from the bytes written on this loan, above them or below them, a length above its cap, a zero time to live or a deadline not after the call. A refused put starts no request, its entry returns to the table, and the bytes written into the loan are gone with it.
    #[expect(
        clippy::too_many_arguments,
        reason = "the contract's put: the key, the version, both lengths, the time to live and both instants"
    )]
    pub fn put(
        mut self,
        key: [u8; 32],
        version: u64,
        metadata_len: u32,
        body_len: u32,
        ttl_ms: u32,
        intended_us: u64,
        deadline_us: u64,
    ) -> Result<Submitted, Refused> {
        // The buffer stands until this call or the drop takes it, and this call consumes the loan.
        let lent = self.lent.take().expect("a lent buffer is put once");
        let declared = u64::from(metadata_len).checked_add(u64::from(body_len));
        // A BUFFER MOVES: this value pairs its loan with the table that lent it, so the table hands no loan of it back.
        let paired = "a loan is put through the table that lent it";
        // THE WRITTEN BYTES ARE WHAT A PUT PUBLISHES: the declared lengths sum to exactly what this loan wrote.
        if declared != Some(self.written as u64) {
            return Err(self.shell.lock.refuse(lent).expect(paired));
        }
        let request = Request::Put {
            version: CacheVersion(version),
            metadata_len,
            body_len,
            ttl_ms,
        };
        (self.shell.lock)
            .put(lent, key, request, intended_us, deadline_us)
            .expect(paired)
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        if let Some(lent) = self.lent.take() {
            // A BUFFER MOVES: the loan goes back to the table that lent it, which hands none of its own back. A loan it did hand back ends here, behind the table's lock, with no panic inside a drop.
            drop(self.shell.lock.unlend(lent));
        }
    }
}

impl std::fmt::Debug for Lent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lent")
            .field("written", &self.written)
            .finish_non_exhaustive()
    }
}

/// One request's completion. It holds its entry, and for a complete get the entry's buffer with the object's bytes, until it drops; held across a stop or a containment it stays valid. It is read once: the take that returned it removed it from the table.
#[must_use = "a completion is its request's one answer and holds its entry until it drops: unread, its outcome and bytes are lost and the ticket reads `Gone`"]
pub struct Completion {
    shell: Arc<Shell>,
    /// The table's own record of the terminal, until the drop returns it.
    done: Option<table::Done>,
}

impl Completion {
    fn done(&self) -> &table::Done {
        // The record stands until the drop takes it.
        (self.done.as_ref()).expect("a completion holds its terminal until it drops")
    }

    /// How the request ended.
    pub fn outcome(&self) -> Outcome {
        self.done().terminal().outcome
    }

    /// The wire status, as the driver's terminal carries it: the engine's retained reason, which can be local, as on a failed get with no endpoint; a failed put's is the owner's; and the driver's own integrity status on a get the engine completed whose fragments came under a manifest that names allocation zero. Only a get that ends `Pressure` or `Failed` and a put that ends `Failed` carry one. Absent, the driver observed no status: it does not say that the owner gave none, and it is never the number 0.
    pub fn status(&self) -> Option<u16> {
        (self.done().terminal().status).map(|status| status as u16)
    }

    /// The index of the peer whose reply decided the request, as the driver's terminal carries it: a retained deciding peer. Absent, the driver observed no deciding reply: it does not say that the owner sent none, a reader infers nothing from it, and it is never the number 0 in an endpoint's place.
    pub fn endpoint(&self) -> Option<u32> {
        self.done().terminal().endpoint
    }

    /// A `Complete` get's bytes, metadata then body: one copy of what the wire carried. Empty under every other outcome. The completion gives neither the object's cache version nor how long the owner will still serve it.
    pub fn bytes(&self) -> &[u8] {
        self.done().terminal().bytes()
    }

    /// A `Complete` get's metadata length; zero under every other outcome.
    pub fn metadata_len(&self) -> u32 {
        (self.done().terminal().object).map_or(0, |object| object.metadata_len)
    }

    /// A `Complete` get's body length; zero under every other outcome.
    pub fn body_len(&self) -> u32 {
        (self.done().terminal().object).map_or(0, |object| object.body_len)
    }

    /// The manifest's allocation of a `Complete` get. Absent under every other outcome, and for a complete object with no byte, from which the driver took no fragment: the driver did not observe it, and it is never the number 0 in its place.
    ///
    /// Two present allocations compare only where both gets name one endpoint whose owner served both without restarting: equal ones there name one object and its bytes. Another endpoint or a restarted owner may reuse the number for other bytes, absence equals nothing, and unequal allocations say nothing about bytes; the completion proves neither continuity nor freshness.
    pub fn allocation(&self) -> Option<u64> {
        (self.done().terminal().object).and_then(|object| object.allocation)
    }

    /// The caller's own instant, as the submit gave it.
    pub fn intended_us(&self) -> u64 {
        self.done().terminal().intended_us
    }

    /// The time of the submitting call's entry, for a put its lend's.
    pub fn attempted_us(&self) -> u64 {
        self.done().terminal().attempted_us
    }

    /// The time of the turn in which the client's engine admitted the request: not its first send, not the owner's admission and not the start of device work. Absent means unknown, never that there was none: the terminal came ahead of the polling thread's publication of the admission, or the engine never admitted the request.
    pub fn admitted_us(&self) -> Option<u64> {
        self.done().terminal().admitted_us
    }

    /// The time of the deciding turn, or the clock read of the wait, the take, the stop or the containment that wrote the terminal; never the deadline.
    pub fn decided_us(&self) -> u64 {
        self.done().terminal().decided_us
    }

    /// The clock read behind the deciding turn; equal to [`decided_us`](Self::decided_us) where a wait, a take, the stop or a containment wrote the terminal.
    pub fn end_us(&self) -> u64 {
        self.done().end_us()
    }
}

impl std::fmt::Debug for Completion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Completion")
            .field("outcome", &self.outcome())
            .field("status", &self.status())
            .field("endpoint", &self.endpoint())
            .field("bytes", &self.bytes().len())
            .field("decided_us", &self.decided_us())
            .finish_non_exhaustive()
    }
}

impl Drop for Completion {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            // A BUFFER MOVES: the terminal goes back to the table it was taken from, which hands none of its own back. One it did hand back ends here, behind the table's lock, with no panic inside a drop.
            drop(self.shell.lock.release(done));
        }
    }
}
