//! Loom model of the handle's lock: callers and a polling actor run the production [`Shared`] over Loom's mutex and conditions and the model's own [`Timer`], and each kernel is checked over every schedule, or over every schedule within its preemption bound.
//!
//! The timer. Loom's timed wait returns at a signal alone, so whether a deadline comes is the model's choice, one [`Mode`] for each history. Under `Expiring` a wait with a deadline returns at once, the lock held throughout, with the clock at that deadline. Under `Signalled` no deadline comes and a wait returns at a signal alone. A wait with no deadline, the polling side's idle, blocks for a signal under both modes. The clock and the marks a history leaves for its checks are plain words, so a read or a write of one is no scheduling point: Loom 0.7.2 switches threads at a lock's acquisition, at a condition's wait and notify, at a thread's yield, join and end, and at each read and each write of the words a thread reads with no lock, which are Loom's atomics here: the lock's one word of the polling side's work, and each entry's mark of its pending request. Those words are written inside a section alone, where no other section runs beside it, and a release, a publication of retirements alone and a refused submit write no entry's mark. So a history's mark stored behind a call that ends with its section is stored in the same step as that section's release, and the history's marks read behind a refused submit, which signals no condition, are read in the step of the release of the section that refused it.
//!
//! The polling actor is a thread on the production polling side. Each turn it drains the work into storage with room for twice the table's entries, answers each started request `Complete` followed by its retirement, and publishes; it idles with no deadline between turns and ends with the turn that finds admission closed.
//!
//! Every request is a get marked by its `intended_us`, with a deadline `WAIT_US` behind the clock read at its submit. A reader checks each terminal it takes: the mark is its own request's, the instants stand in order, a completion was published ahead of the deadline, and an expiry is stamped at `max(deadline_us, clock_us)`, where `clock_us` records the clock after `submit` succeeds. It then returns the terminal and reads the ticket again, which is gone.
//!
//! Kernels, over a table of one entry unless stated:
//!
//! - Callers: two callers of two requests each, a submit refused `Busy` counted and not repeated. With a polling actor under `Signalled` every request is read `Complete`; with none under `Expiring` every request is read `Expired`; with one under `Expiring` each request is read as one of the two, and the late results counted are exactly the completions published behind an expiry. At the end no entry is in use and the `Busy` count is the model's.
//! - Readers: one request and two waiters of its ticket. Its terminal is published by a polling actor beside the waiters, or by one polling turn ahead of them with the clock then moved to the deadline or past it, or written by a take of the model's thread at the deadline beside them. Exactly one reader takes the terminal and every other reads `Gone`.
//! - Stop: a table of two entries, two callers of one request each and a polling actor that starts requests and publishes nothing, under `Signalled`. The model's thread closes admission and stops. Every caller whose submit was taken reads `Stopped`, every other submit is refused `Stopped`, and so is one behind the stop. Two entries are the least that hold two waiters apart: the waiters of one ticket wake each other, since the one that takes the terminal signals its entry.
//! - Containment: the model's thread calls [`Shared::contain`] on the open table with the same callers and polling actor as the stop kernel. Callers whose submits the table took read `Contained`. The table refuses all other submits with `Contained`, including a submit after containment. The containment signal ends the polling actor; in the stop kernel, a close wakes that actor.
//! - Reuse: the first request is submitted ahead of the threads, a polling actor publishes each turn's retirements in a section behind its terminals, the model's thread waits for the first request and returns it, and a second caller submits up to twice, under `Signalled`. A submit is taken only behind both the return and the retirement, with the first ticket's entry at the next generation, and is refused `Busy` only ahead of one of them. The second request stays unread, and at the end the entry is in use exactly where that request was taken.
//! - Polled: one request submitted ahead of the threads, a polling actor, a second reader that takes the first ticket once and then reads the mark for the ticket the entry's next request will bear, which no call handed it, and the model's thread, which polls `take` for the first request, yielding at each `Pending`, moves the clock, ahead of the first deadline still, submits a second request, whose deadline is another, and polls it, under `Signalled`. Each `Pending` names its own request's deadline, also where the second reader's take stands across the first request's end and the second's submit, and so does the mark read for the ticket to come; exactly one reader takes the first terminal, each request is read `Complete` once, and the first ticket reads `Gone` behind its terminal's return.
//! - Word: no table. The model's thread is a starter that waits on the production [`Tell`] for the one word of a thread. The thread's closure tells its word and its end is never marked, as a polling thread's that runs on is not while its starter waits; or it signals the word's condition with nothing written, as a condition may wake its waiter with no signal, and then tells the same way; or it tells its word through the production ending and returns; or it returns with no word; or it unwinds with no word, caught where a spawned thread's own start catches it. The production ending's drop marks the end of each closure that ends. The starter returns in each: with the word where the closure told, whether or not its end is marked since, and with none where it ended without one.
//! - Turn: one section beside one turn, and a timer of the kernel's own, whose clock is Loom's atomic, read and written relaxed: a schedule switches at each read of it, and a read of it brings its thread nothing of the thread that wrote it. A polling-side thread turns the table once beside the model's thread, which runs one section that gives the table work and then moves the clock. The section is the close of admission, whose store of the word is made whatever the word was, or the submit of a get, whose store is the conditional one of each section that writes the word only where it changed the table's answer. A turn that took nothing of the section, an open answer beside the close and no start beside the submit, answers with the clock's reading from ahead of that move. The kernel judges the turn's one observation, its time, its answer and its work, by the section: beside the close the turn holds no work, and it took the close where it answered closed; beside the submit admission reads open, and the turn took the get where its work is the one start of that get, under the key the get was submitted with and the table's first dispatch. Beside the submit the kernel then asks the table itself, behind the join: one further turn on the model's thread, at the moved clock, holds that start exactly where the first turn reported none, so a turn that took the get out of the table and reported no start is told from a turn that took nothing. The time a turn answers with is the last reading its clock gave it, so a turn that took its section answers with the reading it made inside that section. A turn runs one of two roads. One whose first read of the word is false reads its time with no lock and then the word a second time: where that time's read answered the moved clock, the second read finds the section's store, and the turn takes its section and reads its time again inside it. One whose first read of the word is true takes its section at once and reads its time once, inside the table's mutex, and the word no second time. The kernel holds that pairing of a turn's answer with the reading it carries, in every schedule. It is no evidence of where a processor's sample of its counter stands against that processor's later loads.
//!
//! Negative controls, each one faulty step written over the wrapper's fields, or the word's, in place of the production call. Seven end in Loom's deadlock report: a publish that signals no waiter (callers), a stop that wakes the waiters of one entry (stop), a containment that signals the polling thread alone (containment), a wait that gives its timer no deadline (callers with no polling actor), a wait that parks without counting itself a sleeper of its entry, which a publish then signals no more (callers), an idle that parks without marking the polling thread parked, which a submit and the close then signal no more (callers), and an ending that marks the closure's end and signals no one, which leaves a starter that parked ahead of the end parked (word, the closure that returns with no word). Two end in the turn kernel's own assertion, a turn that took nothing and carries the moved clock's reading: a turn that makes no second look at the word where its first look, ahead of its time, read it false (turn, beside the close), and a submit that stores the word relaxed (turn, beside the submit).
//!
//! Bounds: Loom 0.7.2, at most three threads beside the model's own. The callers kernel with a polling actor, the stop kernel, the containment kernel and the polled kernel check every schedule of at most three preemptions, and every other kernel checks every schedule. The model leaves out `lend`, `put`, `unlend`, `cancel`, `unstarted`, `discharge`, `rekey` and `decide_rekey`, the `Admitted` report, the production timer, a wake without a signal, which Loom's conditions never make and for which the word kernel's thread stands in by a signal with nothing written, and a lock poisoned by a panic. An expiring wait holds the lock from its first look to its deadline, so no schedule runs another thread's section between the two, and it never parks. The clock moves in such a wait and by the readers kernel's own stores, so a polling turn can expire a queued request whose caller a schedule held ahead of its wait; the polled kernel moves it once as well, ahead of every deadline. What no schedule holds is a waiter parked while a polling turn, a stop or a containment runs at or after its deadline, so the wake such a turn, stop or containment owes a parked waiter is left out. The word kernel runs one thread beside the starter and no spawn or join of the standard library: its unwind is raised and caught inside that thread, with no panic hook run, and the runtime's frame that closes admission is no part of it. That thread makes its ending inside its closure's body, so the closure's ownership of the ending, a closure that is dropped uncalled and the place of the ending's drop behind the body's frames are outside the model. The thread waits on no condition, and the closure whose end is never marked makes no ending in place of keeping one across a wait of its own: so a history that Loom ends in its deadlock report ends with the thread's closure gone, and the unwind of that report drops no ending. The turn kernel checks every schedule of its two threads. Its clock moves in a step behind the section's return, and Loom gives a sequentially consistent read the last sequentially consistent store that its schedule ran, so a turn whose first read of the word was false and whose time's read answered the moved clock reads the section's store at its second read of the word; a turn whose first read was true has no second read, and its one reading is its section's. A turn that answers open from one look at the word, ahead of its time, with no second look behind that time, answers so with the moved clock's reading in one schedule, which `negative_control_a_turn_that_reads_the_word_once_answers_open_at_the_moved_clock` shows beside the close; where that control's one look reads true it calls the production turn, which reads the word again. Beside a submit that stores the word relaxed, the turn's second read returns the word's first value, which the kernel's first step wrote, past that store, and the turn starts nothing with the moved clock's reading, which `negative_control_a_submit_that_stores_the_word_relaxed_is_missed_at_the_moved_clock` shows. A turn whose second read is relaxed misses a store in the same way, and no control stands for it. Each production exploration of the kernel requires a schedule in which the turn's first sample answered the moved clock and the turn then took its section, so the search is known to hold the order that the second read stands for. Loom keeps the word's first value as a store of another ordering, which such a read may take past a later store, so the kernel's first step writes that value again as a section does. The kernel's clock is an atomic of the schedule, and a relaxed read of it may answer the reading from ahead of the move also where the schedule ran the read behind the move: a turn that carries the earlier reading says nothing of when it sampled. The kernel runs each thread's steps in the order of its lines. So it is no evidence for the order of a processor's sample of its counter against that processor's later loads, nor for the order of a machine's reads and stores against its clock: both are the platform's and no part of the model, and the kernel passes with the lock's serialization behind the time's read and without it. No kernel runs one turn directly behind another beside a section, as a polling thread whose idle sleep is zero does: between its turns the polling actor calls `idle`, which reads the table under its mutex, returns where the table holds work and parks where it holds none, and the turn kernel's further turn stands behind the join of its first, with no thread beside it. So how many turns that take no lock pass ahead of the one that reads a store is outside the model as well.
//!
//! Run with `RUSTFLAGS="--cfg loom" CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_LTO=false cargo test -p kestrike --lib --release hosted_model`.

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{
    AtomicBool, AtomicU64, AtomicUsize,
    Ordering::{Relaxed, SeqCst},
};
use std::sync::{Arc, Mutex as Plain};

use loom::sync::{Condvar, MutexGuard};
use loom::thread;

use super::{Report, Shared, Submitted, Tell, Timer};
use crate::net::driver::table::{Done, Table, Taken, Ticket, Work};
use crate::net::driver::{Limits, Outcome, Refusal, Request, Terminal};

const PREEMPTION_BOUND: usize = 3;

/// The callers of the callers kernel and the requests of each.
const CALLERS: u64 = 2;
const REQUESTS: u64 = 2;

/// How far behind the clock read at its submit a request's deadline stands.
const WAIT_US: u64 = 10;

/// The key of every request of the model: not all zero, so the turn kernel tells a start that kept its request's key from one that lost it.
const KEY: [u8; 32] = [3; 32];

const LIMITS: Limits = Limits {
    metadata_cap: 1,
    body_cap: 1,
};

/// Whether a deadline comes in a history.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Every wait with a deadline returns at once with the clock at that deadline.
    Expiring,
    /// No deadline comes: a wait returns at a signal alone.
    Signalled,
}

/// The model's timer, with the marks a history leaves for its checks. Every field is a plain word.
struct Clock {
    mode: Mode,
    now_us: AtomicU64,
    /// The waits with a deadline that stand in a condition: the callers', since the polling side idles with none.
    blocked: AtomicUsize,
    /// The reuse kernel's first request: its terminal's return has returned.
    returned: AtomicBool,
    /// The reuse kernel's first request: the section that reported its retirement has returned.
    retired: AtomicBool,
}

impl Timer for Clock {
    fn now_us(&self) -> u64 {
        self.now_us.load(Relaxed)
    }

    fn wait<'a>(
        &self,
        table: MutexGuard<'a, Table>,
        wake: &Condvar,
        until_us: u64,
    ) -> MutexGuard<'a, Table> {
        if until_us == u64::MAX {
            return wake.wait(table).unwrap();
        }
        if self.mode == Mode::Expiring {
            self.now_us.fetch_max(until_us, Relaxed);
            return table;
        }
        self.blocked.fetch_add(1, Relaxed);
        let table = wake.wait(table).unwrap();
        self.blocked.fetch_sub(1, Relaxed);
        table
    }
}

/// Each required witness must appear in at least one explored schedule.
#[derive(Default)]
struct Witnesses(Plain<Vec<&'static str>>);

impl Witnesses {
    fn note(&self, witness: &'static str, shown: bool) {
        let mut noted = self.0.lock().unwrap();
        if shown && !noted.contains(&witness) {
            noted.push(witness);
        }
    }

    fn require(&self, witnesses: &[&str]) {
        let noted = self.0.lock().unwrap();
        for witness in witnesses {
            assert!(noted.contains(witness), "no schedule showed {witness}");
        }
    }
}

fn explore_bounded(kernel: impl Fn(&Witnesses) + Sync + Send + 'static) -> Arc<Witnesses> {
    let witnesses = Arc::new(Witnesses::default());
    let noted = Arc::clone(&witnesses);
    let mut builder = loom::model::Builder::new();
    builder.preemption_bound = Some(PREEMPTION_BOUND);
    builder.check(move || kernel(&noted));
    witnesses
}

fn explore(kernel: impl Fn(&Witnesses) + Sync + Send + 'static) -> Arc<Witnesses> {
    let witnesses = Arc::new(Witnesses::default());
    let noted = Arc::clone(&witnesses);
    loom::model(move || kernel(&noted));
    witnesses
}

fn shared(entries: u32, mode: Mode) -> Arc<Shared<Clock>> {
    let clock = Clock {
        mode,
        now_us: AtomicU64::new(0),
        blocked: AtomicUsize::new(0),
        returned: AtomicBool::new(false),
        retired: AtomicBool::new(false),
    };
    Arc::new(Shared::new(Table::new(entries, LIMITS), clock))
}

/// The model uses `intended_us` as a request's mark, so a terminal names the request it ends.
#[derive(Clone, Copy)]
struct Asked {
    mark: u64,
    deadline_us: u64,
    /// `clock_us` records the clock after `submit` succeeds. The model expects an expiry at the later of `deadline_us` and `clock_us`.
    clock_us: u64,
    submitted: Submitted,
}

/// `ask` measures the `WAIT_US` deadline interval from the caller's clock read before `submit`.
fn ask(shared: &Shared<Clock>, mark: u64) -> Result<Asked, Refusal> {
    let deadline_us = shared.now_us() + WAIT_US;
    match shared.submit(KEY, Request::Get, mark, deadline_us) {
        Ok(submitted) => Ok(Asked {
            mark,
            deadline_us,
            clock_us: shared.now_us(),
            submitted,
        }),
        Err(refused) => Err(refused.cause),
    }
}

fn own(asked: &Asked, done: &Done) -> Outcome {
    let (terminal, end_us) = (done.terminal(), done.end_us());
    assert_eq!(
        terminal.intended_us, asked.mark,
        "a caller read another request's terminal"
    );
    assert!(
        terminal.attempted_us <= terminal.decided_us && terminal.decided_us <= end_us,
        "a terminal's instants stand out of order"
    );
    let due_us = asked.deadline_us.max(asked.clock_us);
    match terminal.outcome {
        Outcome::Complete => assert!(
            end_us < asked.deadline_us,
            "a completion published at or after its deadline"
        ),
        Outcome::Expired => assert_eq!(
            (terminal.decided_us, end_us),
            (due_us, due_us),
            "an expiry stamped away from its deadline"
        ),
        Outcome::Stopped | Outcome::Contained => {}
        outcome => panic!("no actor of the model ends a request {outcome:?}"),
    }
    terminal.outcome
}

/// A ticket's terminal leaves the table once: behind its release, a second take reads `Gone`.
fn settle(shared: &Shared<Clock>, asked: &Asked, taken: Taken) -> Outcome {
    let Taken::Done(done) = taken else {
        panic!("the reader of a request found no terminal: {taken:?}");
    };
    let outcome = own(asked, &done);
    shared.release(done).unwrap();
    let again = shared.take(asked.submitted.ticket);
    assert!(
        matches!(again, Taken::Gone),
        "a completion left the table twice"
    );
    outcome
}

fn found(shared: &Shared<Clock>, asked: &Asked, taken: Taken) -> Option<Outcome> {
    match taken {
        Taken::Gone => None,
        taken => Some(settle(shared, asked, taken)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Polling {
    /// Pairs each terminal with its retirement in one `publish` call.
    Production,
    /// Publishes a turn's terminals in one `publish` call and its retirements in the next.
    RetiresApart,
    /// Keeps each started request in `held` for the actor's lifetime.
    Silent,
    /// The control publishes each terminal with waiter signaling disabled.
    WithoutWake,
    /// The control idles without marking the polling thread parked.
    IdlesUnmarked,
}

struct Actor {
    polling: Polling,
    work: Vec<Work>,
    reports: Vec<Report>,
    retirements: Vec<Report>,
    held: Vec<Work>,
    /// The marks of the requests the actor answered.
    answered: Vec<u64>,
}

impl Actor {
    fn new(shared: &Shared<Clock>, polling: Polling) -> Self {
        let room = 2 * shared.waiters.len();
        Self {
            polling,
            work: Vec::with_capacity(room),
            reports: Vec::with_capacity(room),
            retirements: Vec::with_capacity(room),
            held: Vec::new(),
            answered: Vec::new(),
        }
    }

    /// Returns whether the turn found admission closed.
    fn turn(&mut self, shared: &Shared<Clock>) -> bool {
        let (now_us, closed) = shared.drain(&mut self.work);
        if self.polling == Polling::Silent {
            self.held.append(&mut self.work);
            return closed;
        }
        for next in self.work.drain(..) {
            let Work::Start { started, submit } = next else {
                panic!(
                    "the model cancels no request and asks no rekey, yet a turn's work held {next:?}"
                );
            };
            self.answered.push(submit.intended_us);
            let terminal = Terminal::of(submit, Outcome::Complete, now_us);
            self.reports.push(Report::Ended { started, terminal });
            let after = match self.polling {
                Polling::RetiresApart => &mut self.retirements,
                _ => &mut self.reports,
            };
            after.push(Report::Retired { started });
        }
        // The table takes each report of a polling actor that answers each start once.
        let refused = match self.polling {
            Polling::WithoutWake => publish_without_wake(shared, &mut self.reports),
            _ => shared.publish(&mut self.reports),
        };
        assert_eq!(refused, 0, "the table refused a terminal of the turn");
        if !self.retirements.is_empty() {
            let refused = shared.publish(&mut self.retirements);
            assert_eq!(refused, 0, "the table refused a retirement of the turn");
            shared.timer.retired.store(true, Relaxed);
        }
        closed
    }

    fn run(mut self, shared: &Shared<Clock>) -> Vec<u64> {
        while !self.turn(shared) {
            match self.polling {
                Polling::IdlesUnmarked => idle_unmarked(shared),
                _ => shared.idle(u64::MAX),
            }
        }
        self.answered
    }
}

/// The [`Shared::publish`] control applies reports with waiter signaling disabled. It differs from the production call in the signal, and in one thing no history of the model reaches: it drops a report the table refused, where production hands it back. It returns the count of the reports the table refused, so the turn's check that the table took each report holds this path too, and the control's deadlock is a missed wake and no request left without its terminal.
fn publish_without_wake(shared: &Shared<Clock>, reports: &mut Vec<Report>) -> usize {
    if reports.is_empty() {
        return 0;
    }
    let mut table = shared.lock();
    let had = table.waiting();
    let end_us = shared.timer.now_us();
    let mut refused = 0;
    for report in reports.drain(..) {
        match report {
            Report::Admitted {
                started,
                admitted_us,
            } => refused += usize::from(!table.admitted(started, admitted_us)),
            Report::Ended { started, terminal } => match table.publish(started, terminal, end_us) {
                Ok(wrote) => {
                    if wrote {
                        shared.mark(&table, started.entry);
                    }
                }
                Err(_) => refused += 1,
            },
            Report::Retired { started } => refused += usize::from(!table.retired(started)),
        }
    }
    shared.note_changed(&table, had);
    refused
}

/// The [`Shared::wait`] control uses `u64::MAX` as the deadline for each timer wait.
fn wait_without_deadline(shared: &Shared<Clock>, ticket: Ticket) -> Taken {
    let mut table = shared.lock();
    loop {
        match shared.timed_take(&mut table, ticket) {
            (Taken::Pending { .. }, _) => {
                table = shared.park(table, ticket.entry, u64::MAX);
            }
            (taken, parked) => {
                drop(table);
                return shared.taken(ticket, taken, parked);
            }
        }
    }
}

/// The [`Shared::wait`] control parks on its entry's condition without counting itself a sleeper of the entry.
fn wait_uncounted(shared: &Shared<Clock>, ticket: Ticket) -> Taken {
    let mut table = shared.lock();
    loop {
        match shared.timed_take(&mut table, ticket) {
            (Taken::Pending { deadline_us }, _) => {
                let waiter = &shared.waiters[ticket.entry as usize];
                table = shared.timer.wait(table, waiter, deadline_us);
            }
            (taken, parked) => {
                drop(table);
                return shared.taken(ticket, taken, parked);
            }
        }
    }
}

/// The [`Shared::idle`] control parks on the polling condition without marking the polling thread parked.
fn idle_unmarked(shared: &Shared<Clock>) {
    let table = shared.lock();
    if !table.waiting() {
        drop(shared.timer.wait(table, &shared.polling, u64::MAX));
    }
}

/// The [`Shared::stop`] control wakes the waiters of entry 0 alone.
fn stop_waking_one_entry(shared: &Shared<Clock>) {
    let mut table = shared.lock();
    table.stop(shared.timer.now_us());
    shared.note_waiting(&table);
    for at in 0..table.entries() {
        shared.mark(&table, at);
    }
    drop(table);
    shared.waiters[0].notify_all();
    shared.polling.notify_one();
}

/// The [`Shared::contain`] control signals only the polling thread, so parked waiters remain blocked.
fn contain_without_wake(shared: &Shared<Clock>) {
    let mut table = shared.lock();
    table.contain(shared.timer.now_us());
    shared.note_waiting(&table);
    for at in 0..table.entries() {
        shared.mark(&table, at);
    }
    drop(table);
    shared.polling.notify_one();
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    Production,
    WithoutDeadline,
    /// The control parks without counting itself a sleeper.
    Uncounted,
}

fn callers(mode: Mode, polling: Option<Polling>, wait: Wait, witnesses: &Witnesses) {
    let shared = shared(1, mode);
    let actor = polling.map(|polling| {
        let shared = Arc::clone(&shared);
        thread::spawn(move || Actor::new(&shared, polling).run(&shared))
    });
    let callers: Vec<_> = (0..CALLERS)
        .map(|caller| {
            let shared = Arc::clone(&shared);
            thread::spawn(move || {
                let mut read = Vec::new();
                for request in 0..REQUESTS {
                    let asked = match ask(&shared, 1 + caller * REQUESTS + request) {
                        Ok(asked) => asked,
                        Err(cause) => {
                            assert_eq!(cause, Refusal::Busy, "an open table refused a get");
                            continue;
                        }
                    };
                    let ticket = asked.submitted.ticket;
                    let taken = match wait {
                        Wait::Production => shared.wait(ticket),
                        Wait::WithoutDeadline => wait_without_deadline(&shared, ticket),
                        Wait::Uncounted => wait_uncounted(&shared, ticket),
                    };
                    read.push((asked, settle(&shared, &asked, taken)));
                }
                read
            })
        })
        .collect();
    let read: Vec<(Asked, Outcome)> = callers
        .into_iter()
        .flat_map(|caller| caller.join().unwrap())
        .collect();
    shared.close();
    let answered = actor.map_or_else(Vec::new, |actor| actor.join().unwrap());
    let ended = |outcome| read.iter().filter(move |(_, ending)| *ending == outcome);
    // The polling actor supplies completions; expiry requires `Mode::Expiring`.
    assert!(
        ended(Outcome::Complete).count() == 0 || polling.is_some(),
        "a request completed with no polling side"
    );
    assert!(
        ended(Outcome::Expired).count() == 0 || mode == Mode::Expiring,
        "a request expired though no deadline came"
    );
    assert_eq!(
        ended(Outcome::Complete).count() + ended(Outcome::Expired).count(),
        read.len(),
        "a request ended as no actor of this history ends one"
    );
    let late = ended(Outcome::Expired).filter(|(asked, _)| answered.contains(&asked.mark));
    let late = late.count() as u64;
    let mut slept = ended(Outcome::Expired).filter(|(asked, _)| asked.clock_us < asked.deadline_us);
    let refused = CALLERS * REQUESTS - read.len() as u64;
    let counters = shared.counters();
    assert_eq!(
        counters.late_results, late,
        "the late results counted are not the completions published after an expiry"
    );
    assert_eq!(
        (counters.entries_in_use, counters.busy),
        (0, refused),
        "an entry stayed in use, or the refusals counted are not the callers'"
    );
    witnesses.note("a submit refused at a full table", refused > 0);
    witnesses.note("every request taken", refused == 0);
    witnesses.note("a completion read", ended(Outcome::Complete).count() > 0);
    witnesses.note("an expiry at its deadline", slept.next().is_some());
    witnesses.note("a late result", late > 0);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// A polling actor races the waiters to publish the completion.
    Published,
    /// One polling turn publishes the completion, then the clock moves `behind_us` past the deadline, all before the waiters start.
    PublishedAhead { behind_us: u64 },
    /// The model's thread moves the clock to the deadline and races the waiters with a take.
    TakenAtTheDeadline,
}

fn readers(ending: Ending, witnesses: &Witnesses) {
    let mode = match ending {
        Ending::PublishedAhead { .. } => Mode::Expiring,
        Ending::Published | Ending::TakenAtTheDeadline => Mode::Signalled,
    };
    let shared = shared(1, mode);
    let asked = ask(&shared, 1).expect("a free entry takes a get");
    let ticket = asked.submitted.ticket;
    let mut actor = None;
    match ending {
        Ending::Published => {
            let shared = Arc::clone(&shared);
            actor = Some(thread::spawn(move || {
                Actor::new(&shared, Polling::Production).run(&shared)
            }));
        }
        Ending::PublishedAhead { behind_us } => {
            Actor::new(&shared, Polling::Production).turn(&shared);
            let now_us = asked.deadline_us + behind_us;
            shared.timer.now_us.store(now_us, Relaxed);
        }
        Ending::TakenAtTheDeadline => {}
    }
    let waiters: Vec<_> = (0..2)
        .map(|_| {
            let shared = Arc::clone(&shared);
            thread::spawn(move || found(&shared, &asked, shared.wait(ticket)))
        })
        .collect();
    let mut outcomes = Vec::new();
    if ending == Ending::TakenAtTheDeadline {
        let early = shared.take(ticket);
        assert!(
            matches!(early, Taken::Pending { .. }),
            "a take before the deadline read {early:?}"
        );
        shared.timer.now_us.store(asked.deadline_us, Relaxed);
        let taken = shared.take(ticket);
        let blocked = shared.timer.blocked.load(Relaxed);
        witnesses.note(
            "a take at the deadline with both waiters blocked",
            matches!(taken, Taken::Done(_)) && blocked == 2,
        );
        outcomes.extend(found(&shared, &asked, taken));
    }
    for waiter in waiters {
        outcomes.extend(waiter.join().unwrap());
    }
    let expected = match ending {
        Ending::TakenAtTheDeadline => Outcome::Expired,
        Ending::Published | Ending::PublishedAhead { .. } => Outcome::Complete,
    };
    assert_eq!(
        outcomes,
        [expected],
        "the readers of one ticket took other than its one terminal"
    );
    shared.close();
    if let Some(actor) = actor {
        actor.join().unwrap();
    }
    let in_use = shared.counters().entries_in_use;
    assert_eq!(in_use, 0, "the entry stayed in use");
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Production,
    WakingOneEntry,
    /// `Contains` exercises [`Shared::contain`] on an open table.
    Contains,
    ContainsWithoutWake,
}

fn stopping(stop: Stop, witnesses: &Witnesses) {
    let contains = matches!(stop, Stop::Contains | Stop::ContainsWithoutWake);
    let (ending, cause) = match contains {
        true => (Outcome::Contained, Refusal::Contained),
        false => (Outcome::Stopped, Refusal::Stopped),
    };
    let shared = shared(2, Mode::Signalled);
    let actor = {
        let shared = Arc::clone(&shared);
        thread::spawn(move || Actor::new(&shared, Polling::Silent).run(&shared))
    };
    let callers: Vec<_> = (1..=2)
        .map(|mark| {
            let shared = Arc::clone(&shared);
            thread::spawn(move || match ask(&shared, mark) {
                Ok(asked) => {
                    let taken = shared.wait(asked.submitted.ticket);
                    Some(settle(&shared, &asked, taken))
                }
                Err(refused) => {
                    assert_eq!(refused, cause, "a table of two refused a get");
                    None
                }
            })
        })
        .collect();
    // `shared.close()` and the containment branch's yield each give both callers a chance to park before `stopping` reads `blocked`.
    match contains {
        true => thread::yield_now(),
        false => shared.close(),
    }
    // With `Mode::Signalled` and `Polling::Silent`, each waiter counted by `blocked` remains blocked until the stop or the containment signals its entry.
    let blocked = shared.timer.blocked.load(Relaxed);
    match stop {
        Stop::Production => shared.stop(),
        Stop::WakingOneEntry => stop_waking_one_entry(&shared),
        Stop::Contains => shared.contain(),
        Stop::ContainsWithoutWake => contain_without_wake(&shared),
    }
    let answers: Vec<Option<Outcome>> = callers
        .into_iter()
        .map(|caller| caller.join().unwrap())
        .collect();
    assert!(
        answers.iter().flatten().all(|outcome| *outcome == ending),
        "a waiter read another outcome than `{ending:?}`: {answers:?}"
    );
    actor.join().unwrap();
    let later = ask(&shared, 3).err();
    assert_eq!(later, Some(cause), "a closed table took a get");
    let (both, refused) = match contains {
        true => (
            "a containment with both waiters blocked",
            "a submit refused after the containment",
        ),
        false => (
            "a stop with both waiters blocked",
            "a submit refused after the close",
        ),
    };
    witnesses.note(both, blocked == 2);
    witnesses.note(refused, answers.contains(&None));
}

fn reuse(witnesses: &Witnesses) {
    let shared = shared(1, Mode::Signalled);
    let first = ask(&shared, 1).expect("a free entry takes a get");
    let actor = {
        let shared = Arc::clone(&shared);
        thread::spawn(move || Actor::new(&shared, Polling::RetiresApart).run(&shared))
    };
    let second = {
        let shared = Arc::clone(&shared);
        thread::spawn(move || {
            let marks = || {
                let clock = &shared.timer;
                (clock.returned.load(Relaxed), clock.retired.load(Relaxed))
            };
            let mut seen = [false; 3];
            for _ in 0..2 {
                let before = marks();
                let asked = match ask(&shared, 2) {
                    Ok(asked) => asked,
                    Err(cause) => {
                        assert_eq!(cause, Refusal::Busy, "an open table refused a get");
                        let after = marks();
                        assert_ne!(
                            after,
                            (true, true),
                            "a returned and retired entry refused a get"
                        );
                        seen[1] |= before.0 && !after.1;
                        seen[2] |= before.1 && !after.0;
                        continue;
                    }
                };
                assert_eq!(
                    marks(),
                    (true, true),
                    "an entry took a request before its last one was returned and retired"
                );
                let next = Ticket {
                    entry: first.submitted.ticket.entry,
                    generation: first.submitted.ticket.generation + 1,
                };
                assert_eq!(
                    asked.submitted.ticket, next,
                    "the entry's next request skipped a generation"
                );
                seen[0] = true;
                break;
            }
            seen
        })
    };
    let Taken::Done(done) = shared.wait(first.submitted.ticket) else {
        panic!("the waiter of the first request found no terminal");
    };
    assert_eq!(own(&first, &done), Outcome::Complete);
    shared.release(done).unwrap();
    shared.timer.returned.store(true, Relaxed);
    let seen = second.join().unwrap();
    shared.close();
    actor.join().unwrap();
    // If the second submission succeeds, its unread result keeps the entry in use.
    let in_use = shared.counters().entries_in_use;
    assert_eq!(
        in_use,
        u32::from(seen[0]),
        "the entries in use are not the second request's"
    );
    witnesses.note("a second request in the entry", seen[0]);
    witnesses.note("a refusal between the return and the retirement", seen[1]);
    witnesses.note("a refusal between the retirement and the return", seen[2]);
}

fn polled(witnesses: &Witnesses) {
    let shared = shared(1, Mode::Signalled);
    let first = ask(&shared, 1).expect("a free entry takes a get");
    let actor = {
        let shared = Arc::clone(&shared);
        thread::spawn(move || Actor::new(&shared, Polling::Production).run(&shared))
    };
    // The second reader of the first ticket: one take, which stands beside every step below, and then one read of the mark for the ticket the entry's next request will bear.
    let reader = {
        let shared = Arc::clone(&shared);
        thread::spawn(move || {
            let read = match shared.take(first.submitted.ticket) {
                Taken::Pending { deadline_us } => {
                    assert_eq!(
                        deadline_us, first.deadline_us,
                        "a pending take read another request's deadline"
                    );
                    Some(false)
                }
                Taken::Gone => None,
                taken => {
                    let outcome = settle(&shared, &first, taken);
                    assert_eq!(
                        outcome,
                        Outcome::Complete,
                        "a polled request ended otherwise"
                    );
                    Some(true)
                }
            };
            let next = Ticket {
                generation: first.submitted.ticket.generation + 1,
                ..first.submitted.ticket
            };
            (read, shared.pending(next))
        })
    };
    let mut polls = 0u32;
    let own = loop {
        match shared.take(first.submitted.ticket) {
            Taken::Pending { deadline_us } => {
                assert_eq!(
                    deadline_us, first.deadline_us,
                    "a pending take read another request's deadline"
                );
                polls += 1;
                thread::yield_now();
            }
            Taken::Gone => break None,
            taken => break Some(settle(&shared, &first, taken)),
        }
    };
    // The clock moves, ahead of the first deadline still, so the entry's next request has another deadline.
    shared.timer.now_us.store(WAIT_US / 2, Relaxed);
    let second = loop {
        match ask(&shared, 2) {
            Ok(asked) => break asked,
            Err(cause) => {
                assert_eq!(cause, Refusal::Busy, "an open table refused a get");
                thread::yield_now();
            }
        }
    };
    assert_ne!(second.deadline_us, first.deadline_us);
    let outcome = loop {
        match shared.take(second.submitted.ticket) {
            Taken::Pending { deadline_us } => {
                assert_eq!(
                    deadline_us, second.deadline_us,
                    "a pending take read another request's deadline"
                );
                thread::yield_now();
            }
            taken => break settle(&shared, &second, taken),
        }
    };
    assert_eq!(
        outcome,
        Outcome::Complete,
        "a polled request ended otherwise"
    );
    let (read, foreseen) = reader.join().unwrap();
    assert_eq!(
        own,
        (read != Some(true)).then_some(Outcome::Complete),
        "the readers of the first ticket took other than its one terminal"
    );
    assert!(
        foreseen.is_none_or(|deadline_us| deadline_us == second.deadline_us),
        "the mark read for the ticket to come named another request's deadline: {foreseen:?}"
    );
    shared.close();
    actor.join().unwrap();
    let in_use = shared.counters().entries_in_use;
    assert_eq!(in_use, 0, "the entry stayed in use");
    witnesses.note("a take that read pending", polls > 0);
    witnesses.note(
        "a first take that read the completion",
        polls == 0 && own.is_some(),
    );
    witnesses.note("a second reader that read pending", read == Some(false));
    witnesses.note("a second reader behind the first request", read.is_none());
    witnesses.note("a mark read for the ticket to come", foreseen.is_some());
}

/// The turn kernel's timer. Its clock is Loom's atomic, and its record of the readings that clock gave, in the order the schedule ran its reads, a plain list.
struct Ticking {
    now_us: loom::sync::atomic::AtomicU64,
    samples: Plain<Vec<u64>>,
}

impl Timer for Ticking {
    fn now_us(&self) -> u64 {
        let now_us = self.now_us.load(Relaxed);
        self.samples.lock().unwrap().push(now_us);
        now_us
    }

    fn wait<'a>(
        &self,
        _table: MutexGuard<'a, Table>,
        _wake: &Condvar,
        _until_us: u64,
    ) -> MutexGuard<'a, Table> {
        unreachable!("the turn kernel parks no thread")
    }
}

/// The section the model's thread runs beside the turn of the turn kernel.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    /// The close of admission, which stores the word whatever it was.
    Close,
    /// The submit of a get, which stores the word where the request changed the table's answer.
    Submit,
    /// The control submits a get and stores the word relaxed.
    SubmitStoringRelaxed,
}

/// How the turn kernel's thread turns the table.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    Production,
    /// The control leaves out the second look at the word on the road whose first look read it false.
    ReadingOnce,
}

/// The [`Shared::drain`] control looks at the word ahead of its time's read. Where that look reads false it answers open from it, with a time read behind it and no second look at the word: that second look is the step the control leaves out. Where it reads true it calls the production turn, which reads the word again at its own entry and takes its section.
fn drain_reading_once(shared: &Shared<Ticking>, work: &mut Vec<Work>) -> (u64, bool) {
    if !shared.waiting.load(SeqCst) {
        return (shared.timer.now_us(), false);
    }
    shared.drain(work)
}

/// The [`Shared::submit`] control stores the word relaxed. Returns the ticket of the get it queued.
fn submit_storing_relaxed(shared: &Shared<Ticking>) -> Ticket {
    let attempted_us = shared.timer.now_us();
    let mut table = shared.lock();
    let queued = table.submit(KEY, Request::Get, 1, WAIT_US, attempted_us);
    let ticket = queued.expect("a free entry takes a get");
    shared.waiting.store(true, Relaxed);
    shared.mark(&table, ticket.entry);
    ticket
}

fn turning(section: Section, turn: Turn, witnesses: &Witnesses) {
    let clock = Ticking {
        now_us: loom::sync::atomic::AtomicU64::new(0),
        samples: Plain::new(Vec::new()),
    };
    let shared = Arc::new(Shared::new(Table::new(1, LIMITS), clock));
    // Loom keeps a word's first value as a store of another ordering, and lets a sequentially consistent read take it past a later such store. The language lets none: the construction stands ahead of every store. So the kernel writes the first value again, as a section writes the word. It names the word by Loom's type: over another atomic no schedule holds an older value of the word, and the kernel does not build.
    let word: &loom::sync::atomic::AtomicBool = &shared.waiting;
    word.store(false, SeqCst);
    let turning = {
        let shared = Arc::clone(&shared);
        thread::spawn(move || {
            let mut work = Vec::with_capacity(2);
            let (now_us, closed) = match turn {
                Turn::Production => shared.drain(&mut work),
                Turn::ReadingOnce => drain_reading_once(&shared, &mut work),
            };
            // The turn's one observation, which the model's thread judges by the section it ran.
            (now_us, closed, work)
        })
    };
    let submitted = match section {
        Section::Close => {
            shared.close();
            None
        }
        Section::Submit => {
            let queued = shared.submit(KEY, Request::Get, 1, WAIT_US);
            Some(queued.expect("a free entry takes a get").ticket)
        }
        Section::SubmitStoringRelaxed => Some(submit_storing_relaxed(&shared)),
    };
    shared.timer.now_us.store(1, Relaxed);
    let (now_us, closed, work) = turning.join().unwrap();
    // The readings the clock gave up to the turn's end, ahead of the further turn below, which reads it again.
    let mut samples = shared.timer.samples.lock().unwrap().clone();
    // Whether `work` is the one start of `ticket`'s get, and nothing otherwise. The driver routes a start by its key and holds each report to the start's dispatch, so the start bears the key the get was submitted under and the table's first dispatch.
    let starts = |work: &[Work], ticket: Ticket| match work {
        [] => false,
        [Work::Start { started, submit }] => {
            assert_eq!(
                (started.entry, started.generation, started.dispatch),
                (ticket.entry, ticket.generation, 1),
                "a turn beside a submit starts the submitted get, under the table's first dispatch"
            );
            assert_eq!(
                (submit.key, submit.request),
                (KEY, Request::Get),
                "a turn beside a submit starts the get under the key it was submitted with"
            );
            true
        }
        other => panic!("a turn beside a submit takes one start at most: {other:?}"),
    };
    // What the turn took of the section, by the section. Beside the close the turn holds no work, and it took the close where it answered closed. Beside the submit admission reads open, and the turn took the get where its work is the one start of that get, and nothing where it holds no work. A closed answer beside a submit, and work beside a close, are no turn of this table.
    let took = match submitted {
        None => {
            assert!(
                work.is_empty(),
                "a turn beside the close takes no work: {work:?}"
            );
            closed
        }
        Some(ticket) => {
            assert!(!closed, "a turn beside a submit finds admission open");
            let took = starts(&work, ticket);
            // The table's own word on the get, behind the join: one further turn, at the moved clock, holds the start exactly where the first turn reported none. A turn that took the get out of the table and reported no start leaves this turn nothing.
            let mut left = Vec::with_capacity(2);
            assert_eq!(
                shared.drain(&mut left),
                (1, false),
                "a turn behind the join reads the moved clock and an open admission"
            );
            assert_eq!(
                starts(&left, ticket),
                !took,
                "the table still offers the get exactly where the turn reported no start of it"
            );
            took
        }
    };
    assert!(
        took || now_us == 0,
        "a turn that took nothing of the section carries the moved clock's reading"
    );
    if submitted.is_some() {
        // A submit reads the clock once, at its entry and so ahead of the clock's move: one reading of zero is the model's thread's own and none of the turn's.
        let own = samples.iter().position(|sample| *sample == 0);
        samples.remove(own.expect("the submit read the clock ahead of its move"));
    }
    // The time a turn answers with is the last reading its clock gave it: the one reading of a turn that took no section, and the reading inside the section of a turn that took one, which is the time the polling side hands its driver.
    assert_eq!(
        samples.last(),
        Some(&now_us),
        "a turn answers with the last reading of its clock: {samples:?}"
    );
    let behind = took && samples.len() == 2;
    witnesses.note("a turn that took nothing", !took);
    witnesses.note(
        "the section's store read at the turn's first read",
        took && samples.len() == 1,
    );
    witnesses.note("the section's store read behind the turn's time", behind);
    witnesses.note(
        "the section's store read behind a sample of the moved clock",
        behind && samples[0] == 1,
    );
}

/// The word the thread of the word kernel tells.
const WORD: u64 = 7;

/// How the closure of the word kernel's thread ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Closure {
    /// It tells its word and its end is never marked: the thread makes no ending, so the end of no schedule stands in for the word's wake.
    TellsAndRunsOn,
    /// It signals the word's condition with nothing written, and then tells as [`Self::TellsAndRunsOn`] does.
    WakesAheadOfItsWord,
    /// It tells its word and returns.
    TellsAndReturns,
    /// It returns with no word.
    Returns,
    /// It unwinds with no word.
    Unwinds,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    Production,
    /// The control marks the closure's end and signals no one.
    WithoutWake,
}

fn starting(closure: Closure, frame: Frame) {
    let tell = Arc::new(Tell::new());
    let thread = {
        let tell = Arc::clone(&tell);
        thread::spawn(move || {
            let body = || match closure {
                Closure::TellsAndRunsOn => tell.send(WORD),
                Closure::WakesAheadOfItsWord => {
                    tell.wake.notify_one();
                    tell.send(WORD);
                }
                Closure::TellsAndReturns => tell.ending().send(WORD),
                Closure::Returns if frame == Frame::WithoutWake => {
                    tell.said.lock().unwrap().ended = true;
                }
                Closure::Returns => drop(tell.ending()),
                Closure::Unwinds => {
                    let _ending = tell.ending();
                    // An unwind that runs no panic hook, so a schedule prints nothing.
                    std::panic::resume_unwind(Box::new(()))
                }
            };
            let unwound = std::panic::catch_unwind(AssertUnwindSafe(body)).is_err();
            assert_eq!(unwound, closure == Closure::Unwinds);
        })
    };
    let told = tell.told();
    let tells = !matches!(closure, Closure::Returns | Closure::Unwinds);
    assert_eq!(
        told,
        tells.then_some(WORD),
        "a starter read another word than its thread told, {closure:?}"
    );
    thread.join().unwrap();
}

#[test]
fn a_completion_leaves_the_table_at_most_once_for_its_own_caller() {
    let polling = Some(Polling::Production);
    explore_bounded(move |witnesses| {
        callers(Mode::Signalled, polling, Wait::Production, witnesses)
    })
    .require(&["a submit refused at a full table", "every request taken"]);
}

#[test]
fn one_reader_of_a_ticket_takes_its_terminal_and_every_other_reads_gone() {
    explore(|witnesses| readers(Ending::Published, witnesses));
    explore(|witnesses| readers(Ending::TakenAtTheDeadline, witnesses))
        .require(&["a take at the deadline with both waiters blocked"]);
}

#[test]
fn a_stop_answers_every_waiter_and_refuses_every_later_submit() {
    explore_bounded(|witnesses| stopping(Stop::Production, witnesses)).require(&[
        "a stop with both waiters blocked",
        "a submit refused after the close",
    ]);
}

#[test]
fn a_containment_answers_every_waiter_and_refuses_every_later_submit() {
    explore_bounded(|witnesses| stopping(Stop::Contains, witnesses)).require(&[
        "a containment with both waiters blocked",
        "a submit refused after the containment",
    ]);
}

#[test]
fn with_no_polling_side_a_submit_returns_and_a_wait_expires_at_its_deadline() {
    explore(|witnesses| callers(Mode::Expiring, None, Wait::Production, witnesses)).require(&[
        "a submit refused at a full table",
        "every request taken",
        "an expiry at its deadline",
    ]);
}

#[test]
fn a_terminal_published_before_the_deadline_is_what_a_later_wait_reads() {
    for behind_us in [0, 1] {
        explore(move |witnesses| readers(Ending::PublishedAhead { behind_us }, witnesses));
    }
}

#[test]
fn a_late_result_is_dropped_and_counted() {
    let polling = Some(Polling::Production);
    explore_bounded(move |witnesses| callers(Mode::Expiring, polling, Wait::Production, witnesses))
        .require(&[
            "a late result",
            "a completion read",
            "an expiry at its deadline",
        ]);
}

#[test]
fn an_entry_is_used_again_only_once_returned_and_retired() {
    explore(reuse).require(&[
        "a second request in the entry",
        "a refusal between the return and the retirement",
        "a refusal between the retirement and the return",
    ]);
}

/// The witnesses each production exploration of the turn kernel requires: a turn that took nothing; a turn whose first read of the word found the section's store, which reads its time once, inside its section, and the word no second time; a turn whose second read of the word found that store, behind its time's read with no lock; and, among the last, one whose first sample had answered the moved clock.
const TURNS: [&str; 4] = [
    "a turn that took nothing",
    "the section's store read at the turn's first read",
    "the section's store read behind the turn's time",
    "the section's store read behind a sample of the moved clock",
];

#[test]
fn an_open_turn_read_its_time_ahead_of_the_close() {
    explore(|witnesses| turning(Section::Close, Turn::Production, witnesses)).require(&TURNS);
}

#[test]
fn a_turn_that_starts_nothing_read_its_time_ahead_of_the_submit() {
    explore(|witnesses| turning(Section::Submit, Turn::Production, witnesses)).require(&TURNS);
}

#[test]
fn a_starter_returns_where_its_thread_tells_and_where_its_closure_ends_with_no_word() {
    for closure in [
        Closure::TellsAndRunsOn,
        Closure::WakesAheadOfItsWord,
        Closure::TellsAndReturns,
        Closure::Returns,
        Closure::Unwinds,
    ] {
        eprintln!("the word kernel's closure: {closure:?}");
        loom::model(move || starting(closure, Frame::Production));
    }
}

#[test]
#[should_panic(expected = "deadlock; threads")]
fn negative_control_a_publish_that_signals_no_waiter_leaves_a_waiter_blocked() {
    let polling = Some(Polling::WithoutWake);
    explore_bounded(move |witnesses| {
        callers(Mode::Signalled, polling, Wait::Production, witnesses)
    });
}

#[test]
#[should_panic(expected = "deadlock; threads")]
fn negative_control_a_stop_that_wakes_one_entry_leaves_the_other_waiter_blocked() {
    explore_bounded(|witnesses| stopping(Stop::WakingOneEntry, witnesses));
}

#[test]
#[should_panic(expected = "deadlock; threads")]
fn negative_control_a_containment_that_skips_the_wake_leaves_a_waiter_blocked() {
    explore_bounded(|witnesses| stopping(Stop::ContainsWithoutWake, witnesses));
}

#[test]
#[should_panic(expected = "deadlock; threads")]
fn negative_control_a_wait_with_no_deadline_never_returns_with_no_polling_side() {
    explore(|witnesses| callers(Mode::Expiring, None, Wait::WithoutDeadline, witnesses));
}

#[test]
#[should_panic(expected = "deadlock; threads")]
fn negative_control_a_wait_that_parks_uncounted_is_signalled_by_no_publish() {
    let polling = Some(Polling::Production);
    explore_bounded(move |witnesses| callers(Mode::Signalled, polling, Wait::Uncounted, witnesses));
}

#[test]
#[should_panic(expected = "deadlock; threads")]
fn negative_control_an_idle_that_parks_unmarked_is_signalled_by_no_submit() {
    let polling = Some(Polling::IdlesUnmarked);
    explore_bounded(move |witnesses| {
        callers(Mode::Signalled, polling, Wait::Production, witnesses)
    });
}

#[test]
fn a_polled_take_reads_pending_with_its_own_deadline_until_it_reads_its_one_terminal() {
    explore_bounded(polled).require(&[
        "a take that read pending",
        "a first take that read the completion",
        "a second reader that read pending",
        "a second reader behind the first request",
        "a mark read for the ticket to come",
    ]);
}

#[test]
#[should_panic(expected = "deadlock; threads")]
fn negative_control_an_ending_frame_that_signals_no_one_leaves_its_starter_blocked() {
    loom::model(|| starting(Closure::Returns, Frame::WithoutWake));
}

#[test]
#[should_panic(
    expected = "a turn that took nothing of the section carries the moved clock's reading"
)]
fn negative_control_a_turn_that_reads_the_word_once_answers_open_at_the_moved_clock() {
    explore(|witnesses| turning(Section::Close, Turn::ReadingOnce, witnesses));
}

#[test]
#[should_panic(
    expected = "a turn that took nothing of the section carries the moved clock's reading"
)]
fn negative_control_a_submit_that_stores_the_word_relaxed_is_missed_at_the_moved_clock() {
    explore(|witnesses| turning(Section::SubmitStoringRelaxed, Turn::Production, witnesses));
}
