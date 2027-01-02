//! The lock of a hosted handle: one mutex over the completion table with its inbox, one condition for the polling thread, one for each entry and one for the caller of the table's one rekey, one mark for each entry that a take reads with no lock, and one timer for the clock and every timed wait. Beside it stands the word a start's polling thread tells its starter, under a mutex and a condition of its own.
//!
//! Invariants owned by this module:
//!
//! - ONE LOCK: every read and write of the table runs under the one mutex. A section is bounded by the table's entries, copies no object byte, since a buffer moves with its request, and makes no blocking call but a wait on a condition of this module, which releases the lock. No method takes a callback, so no driver turn and no stop runs under it.
//! - NO LOST WAKE: a call that queues a request, hands a start back, cancels a request, asks a rekey or closes admission signals the polling condition where the polling thread is parked, and a call that writes, takes or discards a request's terminal signals the waiters parked on its entry. Each waiter checks its condition under the lock ahead of each wait.
//! - A SIGNAL GOES WHERE A THREAD IS PARKED: the lock counts its sleepers under the mutex: whether the polling thread is parked in its idle, and for each entry the callers parked in a wait. A sleeper marks itself with the table locked, ahead of its wait, which releases the lock, and unmarks itself with the table relocked behind it. A call that would signal a condition reads the mark inside the section that changed the table, and signals only where it read a sleeper, so a call that finds none makes no system call for a wake. NO LOST WAKE holds as before: a sleeper that marked itself ahead of a section is signalled behind it, and a thread that comes behind the section reads the changed table ahead of its wait and does not park. The sleepers' marks are atomic words for the shared fields' sake alone: the mutex orders every read and write of them, and no read of one stands outside it.
//! - AN EMPTY TURN TAKES NO LOCK: the lock keeps one word beside the table, whether the table has work for the polling side: a cancel, a queued request, a rekey that waits for its claim or the close of admission. A section that can change that answer writes the word where it changed it, ahead of its release, and touches no line of the word otherwise: one that queues a request, cancels one, hands a start back or asks a rekey, and one that can only take such work away, a take or a wait that ends a queued request at its deadline, a rekey's caller that withdraws its unclaimed rekey at its deadline, a publication that retires a request whose cancel no turn took, and a discharge of an open table, which drops each such cancel. The discharge a runtime's stop makes stands behind the table's stop, where the table is closed and holds no cancel, so it finds the answer unchanged and stores nothing. So a call the table refused leaves the word's line to the turn, and so do a take and a wait but one that ends at its deadline the last queued request of a table that holds no cancel and is open, which stores. The close, the stop, a containment and the turn's own section, which takes the work, write the word from the table whatever it was. So the word's last store is the table's own answer at each release. The polling thread reads the word with no lock, twice in a turn that takes none: ahead of its read of the clock and behind it. A turn that reads it false both times takes no work, starts no request and answers with that time, as the turn's section would have done ahead of the section that wrote the word true, and a later turn takes that work; of that time's order against that section's release the rule claims what its bounds below say for the target, and no more; a turn that reads it true at either read takes its section. A turn with no report takes no lock to publish none, and an idle whose time has come returns ahead of the lock. Every store of the word and the turn's second read are sequentially consistent, so they stand in one order, which for the stores is the order of their sections. A second read that is false read the last store ahead of it in that order, a section's that left the table no work, or the word's first value where no store stands ahead of it. So each store behind that one stands behind that read, a close's among them, since admission stays closed and no store behind a close's is false; and so each stands behind the read of the turn's time: a processor may run a later load ahead of an earlier read of its counter, so the turn holds its second read behind the clock's sample by the storage clock's own serialization, [`serialize_after_sample`]. What that call holds differs by target, and this rule claims no more than the function's own text records: on x86-64 its `lfence` holds the second read behind the sample, where that instruction is dispatch serializing, the condition that text names; on AArch64 the order of the counter's read ahead of later loads is assumed there, from the clock call's path in the vDSO and from the exception return of its system call, and the `isb` does not prove it; under Miri, and on a target where the function's body is empty, the rule claims nothing of that order. The first read is relaxed: it chooses the turn's path and nothing rests on it. No ordering sets those reads and stores against a clock. That is the platform's, and it differs by target; a clock read behind another reads no less on each. On x86-64 a sequentially consistent store is complete when it has returned, so every such read that begins behind it reads it. On AArch64 a store that has returned can stand in its processor's buffer, and a read on another processor that begins while it stands there misses it. So the close and the stop call the storage clock's barrier, [`serialize_before_sample`], directly behind their store of the word, with the table still locked: as that function's own text records, on AArch64 its `dsb sy` waits until the store completes in the full system domain and its `isb` starts the release after it, and on x86-64 its fences stand behind a store that is complete already; under Miri, and on a target where the function's body is empty, the rule claims nothing of that completion. On these rest the rule's two bounds. A turn that answers open read its time ahead of the release of every close's and every stop's section whose store stands behind the one its second read took, on x86-64 and on AArch64, which is the bound the stop needs: its second read missed that store, so the read began ahead of the store's completion and so ahead of that release, and the turn's time was sampled ahead of the read. Ahead of the release of another section whose store stands behind that one, the turn read its time on x86-64; on AArch64 the rule claims for such a section the one order of the stores and the reads alone, and no order against the clock. Of a store ahead of the one its second read took the two reads say nothing: one section can give the table work and another take it away between them, and the turn that reads false twice may have read its time behind the first's release. And a turn whose second read begins behind a section's release reads the word as that section left it, or as a later one did, on x86-64, and behind a close's or a stop's release on AArch64 as well, so there the turn under way at the release is the one turn that takes no work behind it. On AArch64 a turn whose second read begins while another section's store stands in its processor's buffer reads the word as it stood ahead of that store: where the section gave the table work the turn takes none, as the turn under way at the release does, and a later turn takes it; where the section took the last work away the turn takes its section and finds none. The language bounds no count of the turns under way at a release, and the rule none of the turns that begin while a store stands in a buffer. The word and the timer, which such a turn reads, stand apart from the mutex and the table on cache lines of their own, so a section that leaves the word, a lend and its return among them, takes no line from the turn, and the turn none from it. The polling thread parks in its idle alone, behind a read of the table itself under the lock, so NO LOST WAKE reads no word of this rule.
//! - THE DEADLINE IS THE CALLER'S: [`Shared::wait`] returns at its request's deadline on the timer's clock whether or not the polling thread runs, and writes `Expired` there unless a terminal stands.
//! - INSTANTS: a call reads its `attempted_us` at its entry, ahead of the lock. The polling thread's turn time is read inside the section that takes the turn's work, so it is at or after the `attempted_us` of every request that turn starts; a turn that reads the word false on both sides of its time's read starts none, and reads that time with no lock: ahead of the release of every close's and every stop's section whose store of the word stands behind the one its second read took, on x86-64 and, by the barrier those two sections hold behind their store, on AArch64; and ahead of the release of every other such section on x86-64, where on AArch64 the rule claims no order against the clock. A terminal's `end_us`, and both instants of a terminal that a wait, a take, the stop or a containment writes, are read under the lock, so each is at or after every instant published before it. A take that answers `Pending` from its entry's mark reads its clock with no lock and writes no instant.
//! - PENDING NEEDS NO LOCK: beside the table stands one mark for each entry: the generation and the deadline of the request the entry holds queued or driven, as [`Table::pending`] reads them, and a generation of zero, which no ticket of the table names, for an entry that holds none. Each section that moves an entry into or out of such a request writes that entry's mark from the table ahead of its release of the lock, the deadline and then the generation for a request and the zero otherwise: a submit and a put that queue one, a cancel, a take and a wait that read a terminal, a turn that ends a queued request at its deadline, a publication that writes a terminal, the stop and a containment. [`Shared::take`] reads the mark first, generation, deadline, generation. Where both reads of the generation name the ticket's and the clock stands ahead of the deadline read between them, the take answers `Pending` with that deadline and takes no lock. Every other answer of a take, every [`Shared::wait`] and every write stay under the lock: a take reads nothing of the table without it and writes no terminal without it, and a deadline that has passed is answered under it. A TAKE THAT FOLLOWS A REQUEST'S END NEVER ANSWERS PENDING FOR IT: the section that writes or removes the request's terminal, or cancels it, writes the zero ahead of its release, so a take which that section happens before, through the lock, a join, a channel or its own thread, reads the zero or a later generation and asks the table. A take with no such order to the section may still read the ticket's generation, and answers `Pending` as a take ahead of the section would have; the hardware bounds that stretch and no ordering of the marks does. A PENDING NAMES ITS OWN REQUEST'S DEADLINE: an entry's generations only rise, each is stored once, and the marks are written release and read acquire, so a read of a generation reads the deadline stored ahead of it or a later one, and a read of a later request's deadline reads, at the second read of the generation, the zero stored ahead of that deadline or a later generation. That holds for a ticket its caller made up as for one a submit issued, which is why the deadline is stored ahead of the generation. A mark of a new lock reads zero, so a take asks the table until a section has written the entry's mark.
//! - A CONTAINMENT'S SECTION IS THE STOP'S WITH ANOTHER OUTCOME: [`Shared::contain`] closes admission and ends every request that has no terminal `Contained` in one section, with no close ahead of it. That section writes the word from the table, calls the storage clock's barrier behind the store, writes every entry's mark and signals every parked waiter, a rekey's caller that is owed an answer and the parked polling thread as the stop's section does, so each rule above that names the stop's section holds for a containment's: AN EMPTY TURN TAKES NO LOCK, INSTANTS, PENDING NEEDS NO LOCK and NO LOST WAKE. The supervisor that contains may hold its thread for good behind this call, so nothing a caller waits on stands behind the section's wakes.
//! - A REKEY IS ANSWERED ONCE: [`Shared::rekey`] asks the table for one rekey and parks its caller on a condition of its own until the table has an answer or the caller's deadline has come, by the timer's clock, whether or not the polling thread runs. The ask gives the polling side work, so its section writes the word and signals the polling condition where the polling thread is parked. NO LOST WAKE holds for the caller: the sections that can change its answer, a decision, a close, a stop and a containment, signal its condition behind their release where the table says that a caller is owed an answer, and the caller reads the table under the lock ahead of each wait. No mark counts that caller, so A SIGNAL GOES WHERE A THREAD IS PARKED is not this condition's rule: such a section signals a caller that is owed an answer whether or not it is parked. The turn that decides a rekey writes the decision in a section of its own, [`Shared::decide_rekey`], between its report and its publication. A claim changes no answer a caller waits for and signals no one. One rekey stands in the table at a time, so one caller at most is parked there.
//! - THE START'S WORD: [`Tell`] holds a started thread's one word and whether that thread's closure has ended, under a mutex that no section of the table's lock takes and that is held for those two writes, the starter's reads and its take of the word alone. NO LOST WAKE holds for it by the same rule: the thread writes its word, and the drop of the closure's [`Ending`] the end, under that mutex and signals behind the write, and the starter checks both under the mutex ahead of each wait. The closure owns its `Ending`, so the drop runs behind every frame of the closure's body, by a return or by an unwind, and with a closure that is dropped uncalled. So a starter returns where the thread told and where the closure ended with no word. A hosted runtime gives the word a second writer and a second reader, one waiter at a time: a containment writes its notice through [`Tell::send`], from whichever thread contains, and the runtime's stop waits here behind its start, for the closure's end or for that notice. The stop takes any word it finds for a notice, which holds by an order the runtime keeps: the polling thread tells the word of a start that came up ahead of every place that can contain, the serving loop, the release and its own park, and tells no word behind a notice. The wait is a condition's: the standard library's on Linux parks on the condition's own word, asks the Rust runtime for no handle of the waiting thread and allocates nothing, so it keeps nothing for that thread behind its return.

#[cfg(not(all(test, loom)))]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{
    AtomicBool, AtomicU32,
    Ordering::{Acquire, Relaxed, Release, SeqCst},
};
use std::sync::{Arc, PoisonError};
#[cfg(not(all(test, loom)))]
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[cfg(all(test, loom))]
use loom::sync::atomic::AtomicU64;
#[cfg(all(test, loom))]
use loom::sync::{Condvar, Mutex, MutexGuard};

use crate::net::driver::rekey_slot::{Decided, Rekey, Rekeyed};
use crate::net::driver::table::{Counters, Done, Lent, Started, Table, Taken, Ticket, Work};
use crate::net::driver::{Refusal, Request, Submit, Terminal};
use crate::storage::{serialize_after_sample, serialize_before_sample};

#[cfg(all(test, not(loom)))]
thread_local! {
    /// A case's script of the runtime's clock on the case's own thread. While it holds a reading, [`Shared::now_us`] answers that reading there in the timer's place, so a caller's instant and the reading a turn takes with a note are the case's to set. The readings the lock itself takes stay the timer's: a section's, a turn's time among them, and those a turn and an idle take with no section.
    pub(crate) static SCRIPTED_US: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// A case's script of the production timer on the case's own thread. While it holds a reading, [`Monotonic`] answers that reading there, so every reading the lock takes on that thread is the case's to set, a section's and a turn's time among them, and a body that a case runs on its own thread turns in simulated time. The timer's wait still counts on the host's clock, so a case that runs a body on its own thread under a script runs it at an idle sleep of zero, under which no turn asks a wait. A case whose polling thread is another leaves that thread on the host's clock, and scripts one take on its own thread to read a deadline there as passed.
    pub(crate) static SIMULATED_US: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

#[cfg(all(test, loom))]
mod hosted_model;
#[cfg(all(test, not(loom)))]
pub(crate) mod probe;

/// The word of AN EMPTY TURN TAKES NO LOCK. Under Loom it is Loom's atomic, so the model's schedules hold a switch at each read and each write of it. In the test build it is the probe's word, the standard atomic under a store that notes itself, so a case reads each store of the word its thread made, whichever line of this module made it.
#[cfg(all(test, loom))]
type Word = loom::sync::atomic::AtomicBool;
#[cfg(all(test, not(loom)))]
type Word = probe::Word;
#[cfg(not(test))]
type Word = AtomicBool;

/// A value alone on two cache lines, so that no adjacent-line prefetch of a neighbour brings its line along: the word and the timer of AN EMPTY TURN TAKES NO LOCK, and the box of the marks of PENDING NEEDS NO LOCK.
#[repr(align(128))]
struct Apart<V>(V);

impl<V> std::ops::Deref for Apart<V> {
    type Target = V;

    fn deref(&self) -> &V {
        &self.0
    }
}

/// The handle's clock and its timed wait, bound when the table's lock is built. The lock's sections call both methods with the table locked, and `wait` is the one point that releases it.
pub(crate) trait Timer: Send + Sync + 'static {
    /// Microseconds on the runtime's one monotonic clock.
    fn now_us(&self) -> u64;

    /// Waits on `wake` for a signal or for `until_us` on this clock, releasing `table` meanwhile and returning it relocked. It may return with neither, so its caller checks its condition again.
    fn wait<'a>(
        &self,
        table: MutexGuard<'a, Table>,
        wake: &Condvar,
        until_us: u64,
    ) -> MutexGuard<'a, Table>;
}

/// The production timer: the microseconds since its start, over the condition's own timed wait.
pub(crate) struct Monotonic(Instant);

impl Monotonic {
    /// A clock that reads zero now.
    pub(crate) fn start() -> Self {
        Self(Instant::now())
    }

    /// A clock that read zero `ago` before now, for a case that needs the production timer far from zero; `None` on a host whose own clock has not run that long.
    #[cfg(all(test, not(loom)))]
    pub(crate) fn started(ago: Duration) -> Option<Self> {
        Instant::now().checked_sub(ago).map(Self)
    }
}

impl Timer for Monotonic {
    fn now_us(&self) -> u64 {
        #[cfg(all(test, not(loom)))]
        if let Some(now_us) = SIMULATED_US.get() {
            return now_us;
        }
        u64::try_from(self.0.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    fn wait<'a>(
        &self,
        table: MutexGuard<'a, Table>,
        wake: &Condvar,
        until_us: u64,
    ) -> MutexGuard<'a, Table> {
        let timeout = Duration::from_micros(until_us.saturating_sub(self.now_us()));
        wake.wait_timeout(table, timeout)
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }
}

/// A request the table took: its ticket, and the time of the call's entry, for a put its lend's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "a request's terminal, and with it its entry, is reached through its ticket alone"]
pub struct Submitted {
    pub ticket: Ticket,
    pub attempted_us: u64,
}

/// A refused call, which queued no request and issued no ticket, with the time of the call's entry, for a put its lend's. A refused put returns its lent entry, and a `Busy` refusal is counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused {
    pub cause: Refusal,
    pub attempted_us: u64,
}

/// The refusal as one line for a log: the cause by its name and what it says of the call. A refused call queued no request, so a service hands the refusal up or submits again.
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let said = match self.cause {
            Refusal::Busy => "the completion table holds no free entry",
            Refusal::Invalid => {
                "the deadline is not after the call, the versions are out of order, a length is above its cap, the time to live is zero, or a put's lengths differ from the bytes written on its loan"
            }
            Refusal::Stopped => {
                "admission is closed: the runtime's stop began, or its polling thread has ended"
            }
            Refusal::Contained => {
                "the runtime is contained: admission is closed from its containment on, in the stop's place where a stop began ahead of it"
            }
        };
        write!(f, "the call is refused as {:?}: {said}", self.cause)
    }
}

impl std::error::Error for Refused {}

/// What the polling thread publishes at the end of a turn, for the request it holds under `started`, the key the request's start carried.
#[derive(Debug)]
pub(crate) enum Report {
    /// The turn at `admitted_us` admitted the request to the engine.
    Admitted { started: Started, admitted_us: u64 },
    /// The request's one terminal.
    Ended {
        started: Started,
        terminal: Terminal,
    },
    /// The engine's request behind a published terminal retired.
    Retired { started: Started },
}

impl Report {
    /// The key the report is made under.
    fn started(&self) -> Started {
        let (Self::Admitted { started, .. }
        | Self::Ended { started, .. }
        | Self::Retired { started }) = self;
        *started
    }
}

/// Releases `table`, the guard of the publish section, which makes its wakes behind this call. The test build then tells the wake probe of the release, with the table unlocked. Every build releases that guard by this one call, so the probe's record of the release stands where the release is made.
fn unlock(table: MutexGuard<'_, Table>) {
    drop(table);
    #[cfg(all(test, not(loom)))]
    probe::released();
}

/// What a started thread has said to its starter.
struct Said<W> {
    /// The thread's word, until the starter takes it.
    word: Option<W>,
    /// Whether the thread's closure has ended.
    ended: bool,
}

/// A started thread's one word to its starter, and the starter's wait for it: THE START'S WORD. The thread and its starter share one: the starter waits on it, and the thread's closure owns its [`Ending`] and tells through that.
pub(crate) struct Tell<W> {
    said: Mutex<Said<W>>,
    /// Signalled behind the word's write and behind the end's.
    wake: Condvar,
}

impl<W> Tell<W> {
    pub(crate) fn new() -> Self {
        let said = Said {
            word: None,
            ended: false,
        };
        Self {
            said: Mutex::new(said),
            wake: Condvar::new(),
        }
    }

    /// What the thread has said, locked. A poisoned lock is taken as it stands: no section of this lock panics.
    fn locked(&self) -> MutexGuard<'_, Said<W>> {
        self.said.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes `word` and wakes the waiting thread. The slot's earlier content leaves the section with the write and is dropped behind the unlock. The started thread tells its start through its [`Ending`]; a containment writes its notice here, from whichever thread contains, so a starter that waits and a stop that waits each return on it.
    pub(crate) fn send(&self, word: W) {
        let replaced = self.locked().word.replace(word);
        self.wake.notify_one();
        drop(replaced);
    }

    /// The thread's half of this word, for the thread's closure to own.
    pub(crate) fn ending(self: &Arc<Self>) -> Ending<W> {
        Ending(Arc::clone(self))
    }

    /// Blocks until the thread has told its word or its closure has ended, and returns the word; `None` for a closure that ended with no word, as one that unwound ahead of telling did. A word told ahead of the end is returned whether or not the closure has ended since.
    pub(crate) fn told(&self) -> Option<W> {
        let mut said = self.locked();
        while said.word.is_none() && !said.ended {
            said = (self.wake.wait(said)).unwrap_or_else(PoisonError::into_inner);
        }
        said.word.take()
    }
}

/// A started thread's half of its [`Tell`], which the thread's closure owns: the thread tells its word through it, and its drop marks the closure's end and wakes the starter. A closure drops what it owns behind the frames of its body, where it ends by a return or by an unwind, and where it is dropped uncalled.
pub(crate) struct Ending<W>(Arc<Tell<W>>);

impl<W> Ending<W> {
    /// Tells the starter `word` and wakes it. A thread tells once: its starter takes one word. A second telling ahead of the starter's read replaces the unread word.
    pub(crate) fn send(&self, word: W) {
        self.0.send(word);
    }
}

impl<W> Drop for Ending<W> {
    fn drop(&mut self) {
        self.0.locked().ended = true;
        self.0.wake.notify_one();
    }
}

/// The completion table under its lock, shared by every handle and the polling thread.
pub(crate) struct Shared<T> {
    table: Mutex<Table>,
    /// Signalled when the polling thread has work: a queued request, a cancel, a rekey that waits for its claim, or the close of admission. In the test build it is the probe's condition, the standard one under a `notify_one` that makes the signal and notes it, so a case reads each signal of this condition that its thread made, whichever line of this module made it.
    #[cfg(not(all(test, not(loom))))]
    polling: Condvar,
    #[cfg(all(test, not(loom)))]
    polling: probe::Polling,
    /// One condition for each entry, signalled when its request's terminal is written, taken or discarded.
    waiters: Box<[Condvar]>,
    /// Signalled when the answer to the table's one rekey can have changed: its decision, or the close of admission.
    rekeying: Condvar,
    /// Whether the polling thread is parked in [`idle`](Self::idle). Written and read with the table locked.
    polling_parked: AtomicBool,
    /// For each entry, the callers parked on its condition in [`wait`](Self::wait). Written and read with the table locked.
    parked: Box<[AtomicU32]>,
    /// For each entry, the mark of PENDING NEEDS NO LOCK. Written with the table locked, by the section that changed the entry's request; [`take`](Self::take) reads it with no lock. The box stands apart from the mutex: a take reads the box's place ahead of the mark, and beside the mutex every section of every caller would write the line it reads it from.
    marks: Apart<Box<[Mark]>>,
    /// Whether the table has work for the polling side, as the last released section left it. Written with the table locked; the polling thread reads it with no lock.
    waiting: Apart<Word>,
    timer: Apart<T>,
}

/// One entry's mark, on a cache line of its own, so a caller that polls its ticket reads a line that no section writes for another entry. Under Loom its words are Loom's atomics, so the model's schedules hold a switch at each read and each write of one.
#[repr(align(64))]
struct Mark {
    /// The generation of the entry's request while it stands queued or driven; zero, which no ticket of the table names, for an entry with no such request.
    generation: AtomicU64,
    /// That request's deadline, written ahead of its generation.
    deadline_us: AtomicU64,
}

// The start charges one cache line an entry for its mark; Loom's atomics are larger and are charged to no budget.
#[cfg(not(all(test, loom)))]
const _: () = assert!(size_of::<Mark>() == 64 && align_of::<Mark>() == 64);

/// The bytes the allocator is asked for one entry's waiter: the condition its waits block on, at the size this build gives the condition type this module uses, the count of the callers parked on it, and the entry's mark. A caller that charges the lock's memory counts it once for each entry of the table it wraps.
pub(crate) const WAITER_BYTES: usize =
    size_of::<Condvar>() + size_of::<AtomicU32>() + size_of::<Mark>();

impl<T: Timer> Shared<T> {
    pub(crate) fn new(table: Table, timer: T) -> Self {
        Self {
            waiters: (0..table.entries()).map(|_| Condvar::new()).collect(),
            rekeying: Condvar::new(),
            polling_parked: AtomicBool::new(false),
            parked: (0..table.entries()).map(|_| AtomicU32::new(0)).collect(),
            marks: Apart(
                (0..table.entries())
                    .map(|_| Mark {
                        generation: AtomicU64::new(0),
                        deadline_us: AtomicU64::new(0),
                    })
                    .collect(),
            ),
            waiting: Apart(Word::new(table.waiting())),
            table: Mutex::new(table),
            #[cfg(not(all(test, not(loom))))]
            polling: Condvar::new(),
            #[cfg(all(test, not(loom)))]
            polling: probe::Polling::new(),
            timer: Apart(timer),
        }
    }

    /// The time on the runtime's clock.
    pub(crate) fn now_us(&self) -> u64 {
        #[cfg(all(test, not(loom)))]
        if let Some(now_us) = SCRIPTED_US.get() {
            return now_us;
        }
        self.timer.now_us()
    }

    /// The table. A poisoned lock is taken as it stands: a section panics only on a broken invariant of the table, and a later caller is served from what that left.
    fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the polling thread is parked in its idle, read with the table locked: `locked` is the proof.
    fn polling_parked(&self, _locked: &MutexGuard<'_, Table>) -> bool {
        self.polling_parked.load(Relaxed)
    }

    /// Whether a caller is parked on entry `entry`'s condition, read with the table locked: `locked` is the proof.
    fn entry_parked(&self, _locked: &MutexGuard<'_, Table>, entry: u32) -> bool {
        self.parked[entry as usize].load(Relaxed) > 0
    }

    /// AN EMPTY TURN TAKES NO LOCK: writes the word from the table, inside the close's, the stop's, a containment's and the turn's own section, ahead of the section's release: `locked` is the proof. The store is sequentially consistent, as the read behind a turn's time is. The close, the stop and a containment call the storage clock's barrier behind it; the turn's own section calls none, since the polling thread alone reads the word and a thread reads its own stores.
    fn note_waiting(&self, locked: &MutexGuard<'_, Table>) {
        let has = locked.waiting();
        self.waiting.store(has, SeqCst);
    }

    /// AN EMPTY TURN TAKES NO LOCK: writes the word inside a section where that section changed the table's answer, from `had`, the answer at the section's start, ahead of the section's release. A section that changed nothing of it makes no store and no read of the word, so a call the table refused leaves the word's line to the turn, and so do a take and a wait but one that ends the last work the table held for the polling side. No barrier stands behind this store: on AArch64 it can stand in its processor's buffer behind the section's release, and the rule claims for it the one order of the stores and the reads alone.
    fn note_changed(&self, locked: &MutexGuard<'_, Table>, had: bool) {
        let has = locked.waiting();
        if has != had {
            self.waiting.store(has, SeqCst);
        }
    }

    /// PENDING NEEDS NO LOCK: writes entry `at`'s mark from the table, inside the section that moved the entry into or out of a request with no terminal and ahead of that section's release: `locked` is the proof. A request is marked by its deadline and then its generation, so a read of the generation finds that request's deadline behind it; any other state is marked zero.
    fn mark(&self, locked: &MutexGuard<'_, Table>, at: u32) {
        let mark = &self.marks[at as usize];
        match locked.pending(at) {
            Some((generation, deadline_us)) => {
                mark.deadline_us.store(deadline_us, Release);
                mark.generation.store(generation, Release);
            }
            None => mark.generation.store(0, Release),
        }
    }

    /// The deadline of `ticket`'s request where its entry's mark names that request at both reads of its generation, read with no lock; `None` where the mark names no request or another one, or the ticket an entry past the table, and the caller then asks the table.
    fn pending(&self, ticket: Ticket) -> Option<u64> {
        let mark = self.marks.get(ticket.entry as usize)?;
        let named = |generation: u64| generation != 0 && generation == ticket.generation;
        if !named(mark.generation.load(Acquire)) {
            return None;
        }
        let deadline_us = mark.deadline_us.load(Acquire);
        named(mark.generation.load(Acquire)).then_some(deadline_us)
    }

    /// Parks the calling thread on entry `entry`'s condition until a signal or `until_us` on the timer's clock, counted as a sleeper of that entry from ahead of the wait, with the table locked, until behind it, with the table relocked.
    fn park<'a>(
        &'a self,
        table: MutexGuard<'a, Table>,
        entry: u32,
        until_us: u64,
    ) -> MutexGuard<'a, Table> {
        let at = entry as usize;
        self.parked[at].fetch_add(1, Relaxed);
        let table = self.timer.wait(table, &self.waiters[at], until_us);
        self.parked[at].fetch_sub(1, Relaxed);
        table
    }

    /// Reserves one entry and lends its buffer, as [`Table::lend`] does.
    ///
    /// # Errors
    ///
    /// The table's refusal with the time of this call's entry.
    pub(crate) fn lend(&self) -> Result<Lent, Refused> {
        let attempted_us = self.timer.now_us();
        let lent = self.lock().lend(attempted_us);
        lent.map_err(|cause| Refused {
            cause,
            attempted_us,
        })
    }

    /// Returns a lent buffer unused.
    ///
    /// # Errors
    ///
    /// `lent` itself, whole, where the table hands it back as no loan of its own; nothing changed.
    pub(crate) fn unlend(&self, lent: Lent) -> Result<(), Lent> {
        self.lock().unlend(lent)
    }

    /// Refuses a put ahead of its queueing and returns its lent buffer, so the entry is free again: `Stopped` once admission is closed or `Contained` once the table is contained, the order [`Table::put`] keeps, else `Invalid`.
    ///
    /// # Errors
    ///
    /// `lent` itself, whole, where the table hands it back as no loan of its own; nothing changed.
    pub(crate) fn refuse(&self, lent: Lent) -> Result<Refused, Lent> {
        let attempted_us = lent.attempted_us();
        let mut table = self.lock();
        let cause = table.closed_by().unwrap_or(Refusal::Invalid);
        table.unlend(lent)?;
        Ok(Refused {
            cause,
            attempted_us,
        })
    }

    /// Queues `request` for `key` with the lent buffer, as [`Table::put`] does, and signals the polling thread.
    ///
    /// # Errors
    ///
    /// `lent` itself, whole, where the table hands it back as no loan of its own; nothing changed. Behind that, inside: the table's refusal with the time of the lend's entry.
    pub(crate) fn put(
        &self,
        lent: Lent,
        key: [u8; 32],
        request: Request,
        intended_us: u64,
        deadline_us: u64,
    ) -> Result<Result<Submitted, Refused>, Lent> {
        let (attempted_us, now_us) = (lent.attempted_us(), self.timer.now_us());
        let mut table = self.lock();
        let had = table.waiting();
        // A loan the table hands back changed nothing in it: the section owes no word, mark or wake.
        let queued = table.put(lent, key, request, intended_us, deadline_us, now_us)?;
        self.note_changed(&table, had);
        if let Ok(ticket) = &queued {
            self.mark(&table, ticket.entry);
        }
        let parked = self.polling_parked(&table);
        drop(table);
        Ok(self.queued(queued, attempted_us, parked))
    }

    /// Queues `request` for `key` with a free entry's own buffer, as [`Table::submit`] does, and signals the polling thread.
    ///
    /// # Errors
    ///
    /// The table's refusal with the time of this call's entry.
    pub(crate) fn submit(
        &self,
        key: [u8; 32],
        request: Request,
        intended_us: u64,
        deadline_us: u64,
    ) -> Result<Submitted, Refused> {
        let attempted_us = self.timer.now_us();
        let mut table = self.lock();
        let had = table.waiting();
        let queued = table.submit(key, request, intended_us, deadline_us, attempted_us);
        self.note_changed(&table, had);
        if let Ok(ticket) = &queued {
            self.mark(&table, ticket.entry);
        }
        let parked = self.polling_parked(&table);
        drop(table);
        self.queued(queued, attempted_us, parked)
    }

    /// NO LOST WAKE for a queued request: the polling thread is signalled behind the section that queued it, where that section read it parked.
    fn queued(
        &self,
        queued: Result<Ticket, Refusal>,
        attempted_us: u64,
        parked: bool,
    ) -> Result<Submitted, Refused> {
        let ticket = queued.map_err(|cause| Refused {
            cause,
            attempted_us,
        })?;
        if parked {
            self.polling.notify_one();
        }
        Ok(Submitted {
            ticket,
            attempted_us,
        })
    }

    /// Reads and removes the terminal of `ticket`'s request without waiting, as [`Table::take`] does at this call's clock read. PENDING NEEDS NO LOCK: a ticket whose entry's mark names its request is answered `Pending` ahead of the deadline read from the mark, with no lock taken; every other answer is the table's, under the lock.
    pub(crate) fn take(&self, ticket: Ticket) -> Taken {
        if let Some(deadline_us) = self.pending(ticket)
            && self.timer.now_us() < deadline_us
        {
            return Taken::Pending { deadline_us };
        }
        let mut table = self.lock();
        let (taken, parked) = self.timed_take(&mut table, ticket);
        drop(table);
        self.taken(ticket, taken, parked)
    }

    /// Blocks until `ticket`'s request has a terminal or reaches its deadline, then answers as [`take`](Self::take) does; it never answers `Pending`.
    pub(crate) fn wait(&self, ticket: Ticket) -> Taken {
        let mut table = self.lock();
        loop {
            match self.timed_take(&mut table, ticket) {
                (Taken::Pending { deadline_us }, _) => {
                    table = self.park(table, ticket.entry, deadline_us);
                }
                (taken, parked) => {
                    drop(table);
                    return self.taken(ticket, taken, parked);
                }
            }
        }
    }

    /// The table's answer to `ticket` at this call's clock read, inside the section that holds `table`, with what that section owes for the answer ahead of its release: the word, written where a request that ended at its deadline was the last work the table held for the polling side, and the entry's mark, written where a terminal left the table. Returns the answer with whether the section read a caller parked on the entry of a terminal that left, for [`taken`](Self::taken). A [`take`](Self::take) that asks the table and each look of a [`wait`](Self::wait) are this one step.
    fn timed_take(&self, table: &mut MutexGuard<'_, Table>, ticket: Ticket) -> (Taken, bool) {
        let had = table.waiting();
        let taken = table.take(ticket, self.timer.now_us());
        self.note_changed(table, had);
        let done = matches!(taken, Taken::Done(_));
        if done {
            self.mark(table, ticket.entry);
        }
        (taken, done && self.entry_parked(table, ticket.entry))
    }

    /// NO LOST WAKE for a removed terminal: every other waiter of the ticket wakes and reads `Gone`. `parked` is whether the section that removed it read a caller parked on the entry.
    fn taken(&self, ticket: Ticket, taken: Taken, parked: bool) -> Taken {
        if parked {
            self.waiters[ticket.entry as usize].notify_all();
        }
        taken
    }

    /// Returns a taken terminal with its buffer.
    ///
    /// # Errors
    ///
    /// `done` itself, whole, where the table hands it back as no terminal taken from it; nothing changed.
    pub(crate) fn release(&self, done: Done) -> Result<(), Done> {
        self.lock().release(done)
    }

    /// Cancels `ticket`'s request, as [`Table::cancel`] does, waking its waiters and the polling thread.
    pub(crate) fn cancel(&self, ticket: Ticket) -> bool {
        let mut table = self.lock();
        let had = table.waiting();
        let cancelled = table.cancel(ticket);
        self.note_changed(&table, had);
        if cancelled {
            self.mark(&table, ticket.entry);
        }
        let waiters = cancelled && self.entry_parked(&table, ticket.entry);
        let polling = cancelled && self.polling_parked(&table);
        drop(table);
        if waiters {
            self.waiters[ticket.entry as usize].notify_all();
        }
        if polling {
            self.polling.notify_one();
        }
        cancelled
    }

    /// An owned snapshot of the table's counters.
    pub(crate) fn counters(&self) -> Counters {
        self.lock().counters()
    }

    /// Asks for `rekey`, ordered behind every request queued so far, and blocks until it is answered or `deadline_us` has come, as [`Table::ask_rekey`] and [`Table::rekey_answer`] state. A deadline not ahead of the call reads `Expired`, with no turn given the rekey.
    pub(crate) fn rekey(&self, rekey: Rekey, deadline_us: u64) -> Rekeyed {
        let mut table = self.lock();
        let mut had = table.waiting();
        if let Err(refused) = table.ask_rekey(rekey, deadline_us) {
            return refused;
        }
        let mut told = false;
        loop {
            let answer = table.rekey_answer(self.timer.now_us(), deadline_us);
            // The ask gave the polling side work, and an answer that withdraws an unclaimed rekey takes it away.
            self.note_changed(&table, had);
            if let Some(answer) = answer {
                return answer;
            }
            // The wait below releases the lock, so the polling thread is signalled ahead of it, once.
            if !std::mem::replace(&mut told, true) && self.polling_parked(&table) {
                self.polling.notify_one();
            }
            table = self.timer.wait(table, &self.rekeying, deadline_us);
            had = table.waiting();
        }
    }

    /// Finishes the decision of the rekey a turn took, as [`Table::decide_rekey`] does, and wakes its caller.
    pub(crate) fn decide_rekey(&self, decided: Decided) {
        let mut table = self.lock();
        table.decide_rekey(decided);
        self.rekey_told(table);
    }

    /// NO LOST WAKE for a rekey's caller: releases `table`, whose section could change the caller's answer, and signals the caller's condition where the table says a caller is owed an answer, parked or not.
    fn rekey_told(&self, table: MutexGuard<'_, Table>) {
        let awaited = table.rekey_awaited();
        drop(table);
        if awaited {
            self.rekeying.notify_one();
        }
    }

    /// Whether the polling thread is marked parked, and how many callers are counted parked on `entry`, read with the table locked, for a case of the sleepers' marks.
    #[cfg(all(test, not(loom)))]
    pub(crate) fn sleepers(&self, entry: u32) -> (bool, u32) {
        let table = self.lock();
        let polling = self.polling_parked(&table);
        (polling, self.parked[entry as usize].load(Relaxed))
    }

    /// [`sleepers`](Self::sleepers) by one try of the table's mutex, for a case's bounded wait for a mark: `None` where a thread holds the mutex at this call, so no section of the lock, and no thread that holds the mutex for good, keeps the case's thread from the read of its own bound.
    #[cfg(all(test, not(loom)))]
    pub(crate) fn try_sleepers(&self, entry: u32) -> Option<(bool, u32)> {
        let table = match self.table.try_lock() {
            Ok(table) => table,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        let polling = self.polling_parked(&table);
        Some((polling, self.parked[entry as usize].load(Relaxed)))
    }

    /// How many signals of the polling condition this lock has made, where `wake` is that condition, and `None` where it is another, an entry's or the rekey caller's: for the wait of a case's polling thread, which tells a return behind a signal from one that came by itself.
    #[cfg(all(test, not(loom)))]
    pub(crate) fn polling_signals(&self, wake: &Condvar) -> Option<usize> {
        std::ptr::eq(wake, &*self.polling).then(|| self.polling.signals())
    }

    /// Whether a thread holds the table's mutex at this call, the calling thread among them, for a case's clock that reads by it: one try of the mutex, which is given back at once where the try took it.
    #[cfg(all(test, not(loom)))]
    pub(crate) fn held(&self) -> bool {
        matches!(
            self.table.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        )
    }

    /// The start of a polling turn: moves each cancel, each queued request and a rekey that waits for its claim into `work`, wakes the waiters of a request that reached its deadline unstarted, and returns the turn's time, read inside this section, with whether admission is closed. Once admission is closed it moves cancels alone: a queued request starts no more and ends at its deadline, at the stop or at a containment. A `work` with room for twice the table's entries takes a turn's work without allocating. AN EMPTY TURN TAKES NO LOCK: a turn that reads the word false ahead of its read of the clock and behind it takes no section, moves nothing, and returns that time with admission open.
    pub(crate) fn drain(&self, work: &mut Vec<Work>) -> (u64, bool) {
        // The first read chooses the path. The second stands behind the time's read, in the one order of the word's stores: false there, the last section ahead of it left no cancel, no queued request and no rekey that waits for its claim, and admission open. The serialization holds that second read behind the clock's sample on a processor that would run it ahead.
        if !self.waiting.load(Relaxed) {
            let now_us = self.timer.now_us();
            serialize_after_sample();
            if !self.waiting.load(SeqCst) {
                return (now_us, false);
            }
        }
        let mut table = self.lock();
        let now_us = self.timer.now_us();
        while let Some(next) = table.next(now_us) {
            match next {
                Work::Expired { entry } => {
                    self.mark(&table, entry);
                    if self.entry_parked(&table, entry) {
                        self.waiters[entry as usize].notify_all();
                    }
                }
                next => work.push(next),
            }
        }
        self.note_waiting(&table);
        (now_us, table.closed())
    }

    /// The end of a polling turn: one section that publishes every report of the turn, in order, with one clock read as the `end_us` of its terminals, and behind the section one wake for each entry that got its terminal while a caller was parked on it, so a call that waits for the lock behind a publish waits for the table's writes alone. Returns the count of the reports the table refused: an admission, a terminal or a retirement whose key names no start its entry holds, or an entry that does not owe that report, and a terminal over another buffer than the one its request was started with. A REFUSED REPORT COMES BACK WHOLE: every report the table took is consumed, and each refused one is left in `reports`, in order, a terminal with the buffer it carries, so the polling side can report it again under its right key or stop, and no entry loses its one buffer in this call. A polling thread that reports each start once, under the start's key and over the start's buffer, with the start's admission ahead of its terminal and its retirement behind it, reads zero here and finds `reports` empty; an admission reported behind its start's terminal is refused, as a report the entry does not owe. The call allocates nothing: a refused report, and the note of each wake the section owes, is written into a place of `reports` this call already emptied. The wakes are made where the section ends by its last report: a section that panics, as it does only on a broken invariant of the table, makes none of them, and a caller parked on an entry it wrote stays parked until its deadline or another signal. AN EMPTY TURN TAKES NO LOCK: a call with no report takes no section and reads no clock.
    pub(crate) fn publish(&self, reports: &mut Vec<Report>) -> usize {
        // No report writes nothing to the table and owes no wake.
        if reports.is_empty() {
            return 0;
        }
        let mut table = self.lock();
        let had = table.waiting();
        let end_us = self.timer.now_us();
        // The refused reports stand first in `reports`, in order, and the notes behind them: a retirement that names each entry the section wrote a terminal to and read as parked. A report gives at most one of the two, so both stand in places the section already emptied.
        let (mut refused, mut noted) = (0, 0);
        for at in 0..reports.len() {
            let started = reports[at].started();
            // The report leaves its place whole; the place holds a retirement of the same start until a refused report or a note is written there or the tail is cut.
            let back = match std::mem::replace(&mut reports[at], Report::Retired { started }) {
                Report::Admitted {
                    started,
                    admitted_us,
                } => match table.admitted(started, admitted_us) {
                    true => None,
                    false => Some(Report::Admitted {
                        started,
                        admitted_us,
                    }),
                },
                Report::Ended { started, terminal } => {
                    match table.publish(started, terminal, end_us) {
                        Ok(wrote) => {
                            if wrote {
                                self.mark(&table, started.entry);
                            }
                            if wrote && self.entry_parked(&table, started.entry) {
                                reports[refused + noted] = Report::Retired { started };
                                noted += 1;
                            }
                            None
                        }
                        Err(terminal) => Some(Report::Ended { started, terminal }),
                    }
                }
                Report::Retired { started } => match table.retired(started) {
                    true => None,
                    false => Some(Report::Retired { started }),
                },
            };
            if let Some(report) = back {
                // The refused report takes the first note's place, and that note moves behind the last.
                reports[refused + noted] = report;
                reports.swap(refused, refused + noted);
                refused += 1;
            }
        }
        self.note_changed(&table, had);
        // NO LOST WAKE behind the release: a caller the section read as parked is signalled here, and one that comes behind the section reads its terminal ahead of its wait.
        unlock(table);
        for note in &reports[refused..refused + noted] {
            let entry = note.started().entry;
            #[cfg(all(test, not(loom)))]
            probe::woke(entry);
            self.waiters[entry as usize].notify_all();
        }
        reports.truncate(refused);
        refused
    }

    /// Hands back a start the polling thread's driver did not take, as [`Table::unstarted`] does, and signals the polling condition: a request that is still pending waits in its entry again and is work for the next turn.
    ///
    /// # Errors
    ///
    /// `submit` itself, whole, where the table refuses it: nothing changed, and the start stays with the polling thread.
    pub(crate) fn unstarted(&self, started: Started, submit: Submit) -> Result<(), Submit> {
        let mut table = self.lock();
        let had = table.waiting();
        let returned = table.unstarted(started, submit);
        self.note_changed(&table, had);
        let parked = returned.is_ok() && self.polling_parked(&table);
        drop(table);
        if parked {
            self.polling.notify_one();
        }
        returned
    }

    /// The polling thread's sleep between turns: returns at once while work waits or admission is closed, and where `until_us` is not ahead of the timer's clock, with no timed wait; else at a signal or at `until_us` on that clock, whichever comes first, marked as parked while it waits. A polling thread whose idle sleep is zero asks for a time at its turn's own reading, so it turns again with no wait and no system call for one. AN EMPTY TURN TAKES NO LOCK: the call returns at its entry, with no section, where its time has come by then.
    pub(crate) fn idle(&self, until_us: u64) {
        // A time that has come asks for no wait, whatever the table holds.
        if until_us <= self.timer.now_us() {
            return;
        }
        let table = self.lock();
        // The time can come between the entry's read and the lock: read again here, it asks for no wait, and the thread parks only at a time this read found still ahead. No read stands between this one and the park.
        if table.waiting() || until_us <= self.timer.now_us() {
            return;
        }
        self.polling_parked.store(true, Relaxed);
        let table = self.timer.wait(table, &self.polling, until_us);
        self.polling_parked.store(false, Relaxed);
        drop(table);
    }

    /// Whether admission is closed, read in a section of its own. The polling thread asks it between two turns, where a recovery of its port falls due, and nowhere on a turn that owes none.
    pub(crate) fn closed(&self) -> bool {
        self.lock().closed()
    }

    /// Closes admission, as [`Table::close`] does, and wakes the polling thread where it is parked and a rekey's caller that is owed an answer. AN EMPTY TURN TAKES NO LOCK: the storage clock's barrier stands directly behind the close's store of the word, with the table still locked, so the store is complete on every processor ahead of the section's release, as far as [`serialize_before_sample`]'s own text records for the target, and a turn whose second read missed it sampled its time ahead of that release.
    pub(crate) fn close(&self) {
        let mut table = self.lock();
        table.close();
        self.note_waiting(&table);
        serialize_before_sample();
        let parked = self.polling_parked(&table);
        self.rekey_told(table);
        if parked {
            self.polling.notify_one();
        }
    }

    /// Ends every request that has no terminal `Stopped`, as [`Table::stop`] does at this call's clock read, and wakes every parked waiter, a rekey's caller that is owed an answer, and the polling thread where it is parked. AN EMPTY TURN TAKES NO LOCK: the storage clock's barrier stands directly behind the stop's store of the word, with the table still locked, as it does behind the close's.
    pub(crate) fn stop(&self) {
        let mut table = self.lock();
        table.stop(self.timer.now_us());
        self.ended(table);
    }

    /// Contains the table, as [`Table::contain`] does at this call's clock read: closes admission, so every later lend, put, submit and rekey is refused `Contained`, ends every request that has no terminal `Contained`, and wakes every parked waiter, a rekey's caller that is owed an answer, and the polling thread where it is parked. A CONTAINMENT'S SECTION IS THE STOP'S WITH ANOTHER OUTCOME: the section ends as the stop's does, and the call returns behind its wakes.
    pub(crate) fn contain(&self) {
        let mut table = self.lock();
        table.contain(self.timer.now_us());
        self.ended(table);
    }

    /// Whether the table is contained.
    pub(crate) fn contained(&self) -> bool {
        self.lock().closed_by() == Some(Refusal::Contained)
    }

    /// The end of the stop's section and of a containment's, with every request ended in `table`: the word's store with the barrier behind it, every entry's mark and the signal of every parked waiter, and behind the release the signal of a rekey's caller that is owed an answer and of the polling thread where it is parked.
    fn ended(&self, table: MutexGuard<'_, Table>) {
        self.note_waiting(&table);
        serialize_before_sample();
        for at in 0..table.entries() {
            self.mark(&table, at);
        }
        for (waiter, parked) in self.waiters.iter().zip(&self.parked) {
            if parked.load(Relaxed) > 0 {
                waiter.notify_all();
            }
        }
        let polling = self.polling_parked(&table);
        self.rekey_told(table);
        if polling {
            self.polling.notify_one();
        }
    }

    /// Discharges what the polling side owes each entry, as [`Table::discharge`] does, for the stop of a runtime whose polling thread is joined and whose driver is closed and gone with every request it took. The section writes no terminal and moves no entry into or out of a request with no terminal, so it owes no wake and no entry's mark. It writes the word where it dropped the last cancel of an open table; behind the table's stop, where the runtime calls it, the table is closed and holds no cancel, and the word stays as it stood.
    pub(crate) fn discharge(&self) {
        let mut table = self.lock();
        let had = table.waiting();
        table.discharge();
        self.note_changed(&table, had);
    }
}
